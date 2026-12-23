//! The crate's integration tests. Each module was a separate test binary; they share one so the crate is linked
//! once. Run one module with `cargo test -p udd-conv --test integration <module>::`; the ignored tests of
//! `effects_ec_package_client` need a real Enhanced Client, those of `ec_art_trim_client` a Classic one too, and those of
//! `tex_aux_ec_client` and `decoder_robustness` both under `UO_CLIENT_ROOTS`, those of `kr_delta_client` and
//! `kr_world_windows_client` the Kingdom Reborn and Enhanced ones there, and those of `multis_client` a Classic and an
//! Enhanced one.

mod bc7;
mod cc_statics;
mod decoder_robustness;
mod ec_art_trim_client;
mod effects_ec_package_client;
mod kr_delta_client;
mod kr_world_windows_client;
mod map_package_z;
mod map_statics_retrieval;
mod mobile_anim_codec;
mod mobile_anim_custom_mul;
mod multis_client;
mod tex_art_cc;
mod tex_art_ec;
mod tex_aux_ec_client;
mod tex_land_ec;
mod tilemeta;
