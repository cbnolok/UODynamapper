//! The updates of the simulations. They take whole milliseconds, as the client's do, and run at the frame rate: an
//! update is as long as the frame it is for, unless that is too long for the simulation.

use std::iter;
use std::time::Duration;

/// The longest update. A Gamebryo or Chaos simulation in longer ones has other numbers of particles; with these it is
/// off by 1 % (median of the package's looping effects) from one in updates of 16 ms.
pub const MAX_STEP_MS: u32 = 33;
/// What of a long frame is caught up. The rest is dropped, so that a stall is not followed by a burst of updates.
pub const MAX_CATCH_UP: Duration = Duration::from_millis(100);

/// `time_ms` as updates of [`MAX_STEP_MS`] and a shorter last one.
pub fn steps(time_ms: u32) -> impl Iterator<Item = u32> + use<> {
    let rest = time_ms % MAX_STEP_MS;
    iter::repeat_n(MAX_STEP_MS, (time_ms / MAX_STEP_MS) as usize).chain((rest > 0).then_some(rest))
}

/// Turns the times of frames into updates. The parts of a millisecond that a frame leaves are added to the next one's:
/// rounded away they would make the effects run 1 % too fast at 144 frames a second.
#[derive(Clone, Copy, Debug, Default)]
pub struct EffectClock {
    carried: Duration,
}

impl EffectClock {
    /// The updates for a frame `elapsed` after the last one.
    pub fn tick(&mut self, elapsed: Duration) -> impl Iterator<Item = u32> + use<> {
        let due = self.carried + elapsed.min(MAX_CATCH_UP);
        let due_ms = due.as_millis() as u32;
        self.carried = due - Duration::from_millis(u64::from(due_ms));
        steps(due_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_add_up_and_none_is_too_long() {
        assert_eq!(steps(0).count(), 0);
        for time_ms in [1, MAX_STEP_MS - 1, MAX_STEP_MS, MAX_STEP_MS + 1, 7_000] {
            assert_eq!(steps(time_ms).sum::<u32>(), time_ms);
            assert!(steps(time_ms).all(|step| (1..=MAX_STEP_MS).contains(&step)), "{time_ms} ms");
        }
    }

    #[test]
    fn seven_ms_frames_add_up() {
        const FRAMES_PER_SECOND: u32 = 144;
        const SECONDS: u32 = 10;
        let frame = Duration::from_secs(1) / FRAMES_PER_SECOND;
        let frames = FRAMES_PER_SECOND * SECONDS;
        let mut clock = EffectClock::default();
        let played_ms: u32 = (0..frames).flat_map(|_| clock.tick(frame)).sum();
        // A frame is a whole number of nanoseconds, so ten seconds of them end a little short of ten seconds.
        assert_eq!(u128::from(played_ms), (frame * frames).as_millis());
        assert!(played_ms >= SECONDS * 1000 - 1);
    }

    #[test]
    fn a_stall_catches_up_a_tenth_of_a_second() {
        let mut clock = EffectClock::default();
        assert_eq!(u128::from(clock.tick(Duration::from_secs(2)).sum::<u32>()), MAX_CATCH_UP.as_millis());
        assert_eq!(clock.tick(Duration::from_millis(16)).collect::<Vec<_>>(), [16], "nothing of the stall is left");
    }
}
