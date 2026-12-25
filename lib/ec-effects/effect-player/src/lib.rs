//! What the entries of `effects_ec.uddp` play, prepared for a renderer. No engine, no GPU and no GUI here: the crate
//! reads the package through udd-assets and leaves the look of an effect to particle-sim.
//!
//! - [`resolve`]: which particle systems an entry plays, and where on its anchor.
//! - [`variant`]: their simulations, shared by the copies of a placed effect or for one play.
//! - [`clock`]: the updates of the simulations.
//! - [`flatten`]: a frame of the simulations as triangles for the GPU.
//! - [`textures`]: the package's textures as the layers of a few texture arrays.
//!
//! Feature `test-package` adds what the tests of the crates that use this one share: a small synthetic package
//! (`test_package`), and the pictures that the simulator's rasterizer makes of the effects (`test_pictures`).

pub mod clock;
pub mod flatten;
pub mod resolve;
#[cfg(any(test, feature = "test-package"))]
pub mod test_package;
#[cfg(any(test, feature = "test-package"))]
pub mod test_pictures;
pub mod textures;
pub mod variant;
