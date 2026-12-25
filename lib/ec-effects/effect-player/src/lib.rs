//! What the entries of `effects_ec.uddp` play, prepared for a renderer. No engine, no GPU and no GUI here: the crate
//! reads the package through udd-assets and leaves the look of an effect to particle-sim.
//!
//! - [`resolve`]: which particle systems an entry plays, and where on its anchor.
//! - [`textures`]: the package's textures as the layers of a few texture arrays.
//!
//! Feature `test-package` adds a small synthetic package for the tests of the crates that use this one.

pub mod resolve;
#[cfg(any(test, feature = "test-package"))]
pub mod test_package;
pub mod textures;
