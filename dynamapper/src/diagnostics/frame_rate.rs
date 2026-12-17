//! Frame rate as completed frames per wall-clock second.
//!
//! Bevy's `FrameTimeDiagnosticsPlugin::FPS` smooths the per-frame reciprocal `1 / dt`. That average
//! reads high whenever frame times vary, because short frames weigh more than long ones: frames of
//! 5 ms and 28 ms alternating are 60.6 frames per second, while their mean reciprocal reads 118.
//! Pipelined rendering makes this common. `time_system` takes `dt` from a timestamp sent by the
//! render thread and falls back to `Instant::now` when none has arrived, so single samples mix two
//! clocks. Counting frames over a window has neither problem, and pipelined rendering stays on.
use crate::prelude::*;
use bevy::prelude::*;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How often the published rate refreshes. The window always closes on a frame boundary, so it is
/// also accurate below two frames per second.
const FRAME_RATE_WINDOW: Duration = Duration::from_millis(500);
const MILLISECONDS_PER_SECOND: f64 = 1000.0;
/// The frame lengths a frame counts as a hitch from: two, four and six frames at 60 frames per second.
pub const LONG_FRAME_THRESHOLDS: [Duration; 3] =
    [Duration::from_millis(33), Duration::from_millis(66), Duration::from_millis(100)];
/// The last frames whose lengths a client can still read: over eight seconds at 1000 frames per second, two minutes
/// at 60.
const FRAME_TIME_HISTORY: usize = 8192;

#[derive(Resource, Default)]
pub struct MeasuredFrameRate {
    window_start: Option<Instant>,
    frames_in_window: u32,
    frames_per_second: Option<f64>,
    total_frames: u64,
    last_frame: Option<Instant>,
    /// The frames longer than each of `LONG_FRAME_THRESHOLDS`, counted since the start.
    long_frames: [u64; LONG_FRAME_THRESHOLDS.len()],
    longest_in_window: Duration,
    longest_frame: Option<Duration>,
    /// The lengths in microseconds of the last `FRAME_TIME_HISTORY` frames, the newest last.
    frame_times_us: VecDeque<u32>,
}

impl MeasuredFrameRate {
    /// Frames per second over the last closed window. `None` until the first window closes.
    pub fn frames_per_second(&self) -> Option<f64> {
        self.frames_per_second
    }

    /// Mean frame time over the last closed window, in milliseconds.
    pub fn frame_ms(&self) -> Option<f64> {
        self.frames_per_second.map(|fps| MILLISECONDS_PER_SECOND / fps)
    }

    /// Every frame counted so far, for checking the rate against an outside clock.
    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    /// The frames longer than each of `LONG_FRAME_THRESHOLDS` since the start: a client reads the hitches of a span
    /// as the difference of two readings, wherever the windows fall.
    pub fn long_frames(&self) -> [u64; LONG_FRAME_THRESHOLDS.len()] {
        self.long_frames
    }

    /// The longest frame of the last closed window, in milliseconds.
    pub fn longest_frame_ms(&self) -> Option<f64> {
        self.longest_frame.map(|frame| frame.as_secs_f64() * MILLISECONDS_PER_SECOND)
    }

    /// The lengths in microseconds of the frames counted after the `after`-th, the oldest first and at most `limit`,
    /// and the number of the first of them: past `after + 1` when the ones before are no longer kept.
    pub fn frame_times_us(&self, after: u64, limit: usize) -> (u64, Vec<u32>) {
        let oldest = self.total_frames + 1 - self.frame_times_us.len() as u64;
        let first = after.saturating_add(1).max(oldest);
        let skipped = usize::try_from(first - oldest).unwrap_or(usize::MAX);
        (first, self.frame_times_us.iter().skip(skipped).take(limit).copied().collect())
    }

    fn record_frame(&mut self, now: Instant) {
        self.total_frames += 1;
        if let Some(last_frame) = self.last_frame.replace(now) {
            let frame = now.saturating_duration_since(last_frame);
            if self.frame_times_us.len() == FRAME_TIME_HISTORY {
                self.frame_times_us.pop_front();
            }
            self.frame_times_us.push_back(u32::try_from(frame.as_micros()).unwrap_or(u32::MAX));
            self.longest_in_window = self.longest_in_window.max(frame);
            for (count, threshold) in self.long_frames.iter_mut().zip(LONG_FRAME_THRESHOLDS) {
                *count += u64::from(frame > threshold);
            }
        }
        let Some(window_start) = self.window_start else {
            self.window_start = Some(now);
            return;
        };
        self.frames_in_window += 1;
        let elapsed = now.saturating_duration_since(window_start);
        if elapsed >= FRAME_RATE_WINDOW {
            self.frames_per_second = Some(f64::from(self.frames_in_window) / elapsed.as_secs_f64());
            self.longest_frame = Some(std::mem::take(&mut self.longest_in_window));
            self.window_start = Some(now);
            self.frames_in_window = 0;
        }
    }
}

pub struct FrameRatePlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(FrameRatePlugin);

impl Plugin for FrameRatePlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.init_resource::<MeasuredFrameRate>().add_systems(Last, sys_measure_frame_rate);
    }
}

fn sys_measure_frame_rate(mut frame_rate: ResMut<MeasuredFrameRate>) {
    frame_rate.record_frame(Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_frames(frame_rate: &mut MeasuredFrameRate, start: Instant, frame_times_ms: &[u64]) -> Instant {
        let mut now = start;
        for frame_ms in frame_times_ms {
            now += Duration::from_millis(*frame_ms);
            frame_rate.record_frame(now);
        }
        now
    }

    #[test]
    fn jittered_frames_report_the_real_rate_and_not_the_mean_reciprocal() {
        const JITTER_PAIR_MS: [u64; 2] = [5, 28];
        const PAIR_COUNT: usize = 40;
        let expected = 2.0 * MILLISECONDS_PER_SECOND / (JITTER_PAIR_MS[0] + JITTER_PAIR_MS[1]) as f64;
        let mean_reciprocal = JITTER_PAIR_MS.iter()
            .map(|ms| MILLISECONDS_PER_SECOND / *ms as f64).sum::<f64>() / JITTER_PAIR_MS.len() as f64;
        let frames: Vec<u64> = JITTER_PAIR_MS.iter().copied().cycle().take(2 * PAIR_COUNT).collect();

        let mut frame_rate = MeasuredFrameRate::default();
        let start = Instant::now();
        frame_rate.record_frame(start);
        run_frames(&mut frame_rate, start, &frames);

        // A window closes on a frame boundary, so it can differ from the long-run rate by one frame.
        let one_frame_in_a_window = expected * JITTER_PAIR_MS[1] as f64 / FRAME_RATE_WINDOW.as_millis() as f64;
        let measured = frame_rate.frames_per_second().expect("a window closed");
        assert!((measured - expected).abs() < one_frame_in_a_window, "measured {measured}, expected {expected}");
        assert!(mean_reciprocal > expected * 1.9, "the old reading was {mean_reciprocal}");
    }

    #[test]
    fn a_rate_below_the_window_length_is_still_exact() {
        const FRAME_MS: u64 = 1500;
        let mut frame_rate = MeasuredFrameRate::default();
        let start = Instant::now();
        frame_rate.record_frame(start);
        run_frames(&mut frame_rate, start, &[FRAME_MS, FRAME_MS]);

        let measured = frame_rate.frames_per_second().expect("a window closed");
        assert!((measured - MILLISECONDS_PER_SECOND / FRAME_MS as f64).abs() < 1e-9);
        assert!((frame_rate.frame_ms().unwrap() - FRAME_MS as f64).abs() < 1e-6);
        assert_eq!(frame_rate.total_frames(), 3);
    }

    #[test]
    fn long_frames_count_per_threshold_and_the_window_keeps_its_longest() {
        const FRAMES_MS: [u64; 6] = [10, 40, 10, 70, 120, 400];
        let mut frame_rate = MeasuredFrameRate::default();
        let start = Instant::now();
        frame_rate.record_frame(start);
        run_frames(&mut frame_rate, start, &FRAMES_MS);
        assert_eq!(frame_rate.long_frames(), [4, 3, 2]);
        // The 400 ms frame closed the first window, which also held the 120 ms one.
        assert_eq!(frame_rate.longest_frame_ms(), Some(400.0));
    }

    /// A client that asks for the frames after the last one it has reads each of them once, and sees from the first
    /// number when some were dropped in between.
    #[test]
    fn frame_times_are_read_once_each_and_tell_which_are_gone() {
        const FRAMES_MS: [u64; 4] = [10, 40, 7, 120];
        let mut frame_rate = MeasuredFrameRate::default();
        assert_eq!(frame_rate.frame_times_us(0, 9), (1, vec![]));
        let start = Instant::now();
        // The first frame has no length: nothing came before it.
        frame_rate.record_frame(start);
        let now = run_frames(&mut frame_rate, start, &FRAMES_MS);
        assert_eq!(frame_rate.frame_times_us(0, 2), (2, vec![10_000, 40_000]));
        assert_eq!(frame_rate.frame_times_us(3, 9), (4, vec![7_000, 120_000]));
        assert_eq!(frame_rate.frame_times_us(5, 9), (6, vec![]));
        assert!(frame_rate.frame_times_us(u64::MAX, 9).1.is_empty());

        run_frames(&mut frame_rate, now, &[1; FRAME_TIME_HISTORY + 1]);
        let (first, lengths) = frame_rate.frame_times_us(5, usize::MAX);
        assert_eq!((first, lengths.len()), (7, FRAME_TIME_HISTORY), "frame 6 is no longer kept");
        assert!(lengths.iter().all(|length| *length == 1_000));
    }

    #[test]
    fn nothing_is_published_before_the_first_window_closes() {
        let mut frame_rate = MeasuredFrameRate::default();
        let start = Instant::now();
        frame_rate.record_frame(start);
        run_frames(&mut frame_rate, start, &[1, 1, 1]);
        assert_eq!(frame_rate.frames_per_second(), None);
        assert_eq!(frame_rate.frame_ms(), None);
    }
}
