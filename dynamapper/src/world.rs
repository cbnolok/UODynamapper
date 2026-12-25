//! The logical world: UO coordinates, the map, statics and multi stores, the player, its movement and teleport, and the
//! world analyses the renderer draws by: the caves and the floor-view cut (z-view).
//! The render tree draws from it (`render::scene::world` is the rendered world, not this one).

pub mod block_change_log;
pub mod caves;
pub mod coords;
// Nothing plays effects or spells yet: these two allowances go with the first that does.
#[allow(dead_code)]
pub mod effect_request;
#[allow(dead_code)]
pub mod spells;
pub mod maps;
pub mod multis;
pub mod placed;
pub mod player;
pub mod scene_file;
pub mod scene_folder;
pub mod mobile_motion;
pub mod player_movement;
pub mod statics;
pub mod walk_z;
pub(crate) mod teleport;
pub mod z_view;

use std::time::Duration;

/// How long the world data kept by map and position (map blocks, statics) stays while nothing reads it and it is out
/// of view, on every map: the map a teleport left idles out whole. What was read from the packages is read again when
/// needed.
pub const IDLE_WORLD_DATA_TIMEOUT: Duration = Duration::from_secs(60);

/// How often the idle world data is looked for (`IDLE_WORLD_DATA_TIMEOUT`).
pub const IDLE_WORLD_DATA_CHECK_INTERVAL: Duration = Duration::from_secs(5);
