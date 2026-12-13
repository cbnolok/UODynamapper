//! Every schedule of the main and the render world runs its systems one after another, on the thread that runs it.
//!
//! Bevy's default executor hands each system to the compute pool, one thread here (`app.rs`). Nearly all of the about
//! 870 systems of a frame take a few microseconds, less than handing them over and waking up for them, and the main and
//! the render world, which run side by side (pipelined rendering), waited for the same pool thread. One after another,
//! a frame takes about a third less CPU time and Classic is no longer held back by the CPU. The pool stays for the work a
//! system splits itself, and the long jobs are on the background pool (`background.rs`).

use bevy::ecs::schedule::{Schedules, SingleThreadedExecutor};
use bevy::prelude::*;
use bevy::render::RenderApp;

/// The render world runs on a thread of its own, where the default executor still sends Bevy's surface creation to the
/// main thread on the systems that require it there.
const RENDER_THREAD_RUNS_ALL_SYSTEMS: bool = !cfg!(any(target_os = "macos", target_os = "ios"));

/// Add it last: it covers the schedules that exist once the plugins are built.
pub struct SerialSchedulesPlugin;

impl Plugin for SerialSchedulesPlugin {
    fn build(&self, _app: &mut App) {}

    fn finish(&self, app: &mut App) {
        run_serially(app.world_mut());
        if RENDER_THREAD_RUNS_ALL_SYSTEMS && let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            run_serially(render_app.world_mut());
        }
    }
}

fn run_serially(world: &mut World) {
    for (_, schedule) in world.resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(SingleThreadedExecutor::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::{self, ThreadId};

    const SYSTEMS: usize = 16;

    #[derive(Resource, Default)]
    struct RanOn(Vec<ThreadId>);

    /// The default executor would hand these systems to the pool.
    #[test]
    fn systems_run_on_the_thread_that_runs_the_schedule() {
        let mut app = App::new();
        app.add_plugins(TaskPoolPlugin::default()).init_resource::<RanOn>();
        for _ in 0..SYSTEMS {
            app.add_systems(Update, (|| thread::current().id()).pipe(
                |In(id): In<ThreadId>, mut ran_on: ResMut<RanOn>| ran_on.0.push(id)));
        }
        app.add_plugins(SerialSchedulesPlugin);
        app.finish();
        app.cleanup();
        app.update();
        assert_eq!(app.world().resource::<RanOn>().0, vec![thread::current().id(); SYSTEMS]);
    }
}
