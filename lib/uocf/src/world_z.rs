//! The z range of the world: map cells, statics and positions.
//!
//! Every client file stores z as an `i8` (-128..=127). Dynamapper's map and statics packages (`mapN.uddp`,
//! `staticsN.uddp`) and the in-memory map and statics types hold it as an `i16` within a wider, 10-bit range, so a
//! custom map can reach further: [`WORLD_Z_MIN`]..=[`WORLD_Z_MAX`]. The readers of the client files widen their
//! `i8`; their writers reject a z outside it ([`client_file_z`]) instead of wrapping it.

crate::eyre_imports!();

/// Bits of a world z, in two's complement.
pub const WORLD_Z_BITS: u32 = 10;
/// The lowest z of a map cell, a static or a position.
pub const WORLD_Z_MIN: i16 = -(1 << (WORLD_Z_BITS - 1));
/// The highest z of a map cell, a static or a position.
pub const WORLD_Z_MAX: i16 = (1 << (WORLD_Z_BITS - 1)) - 1;
/// The lowest z a client file stores (`i8`).
pub const CLIENT_FILE_Z_MIN: i16 = i8::MIN as i16;
/// The highest z a client file stores (`i8`).
pub const CLIENT_FILE_Z_MAX: i16 = i8::MAX as i16;

/// Whether `z` lies in the world range.
pub const fn is_world_z(z: i32) -> bool {
    z >= WORLD_Z_MIN as i32 && z <= WORLD_Z_MAX as i32
}

/// `z` as a world z, or an error naming it when it lies outside the world range.
pub fn world_z(z: i32) -> eyre::Result<i16> {
    if is_world_z(z) {
        Ok(z as i16)
    } else {
        Err(eyre!("z {z} lies outside the world's range {WORLD_Z_MIN}..={WORLD_Z_MAX}"))
    }
}

/// `z` clamped to the world range.
pub fn clamp_world_z(z: i32) -> i16 {
    z.clamp(i32::from(WORLD_Z_MIN), i32::from(WORLD_Z_MAX)) as i16
}

/// `z` as the `i8` of a client file, or an error naming it when it lies outside that range: only Dynamapper's
/// packages store a wider z.
pub fn client_file_z(z: i16) -> eyre::Result<i8> {
    i8::try_from(z).map_err(|_| {
        eyre!(
            "z {z} does not fit a client file's {CLIENT_FILE_Z_MIN}..={CLIENT_FILE_Z_MAX} (only Dynamapper's map and \
             statics packages store a wider z)"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_world_range_is_ten_bits() {
        assert_eq!((WORLD_Z_MIN, WORLD_Z_MAX), (-512, 511));
        assert!(is_world_z(-512) && is_world_z(511) && !is_world_z(-513) && !is_world_z(512));
        assert_eq!(world_z(-129).unwrap(), -129);
        assert!(world_z(512).unwrap_err().to_string().contains("512"));
        assert_eq!((clamp_world_z(-1000), clamp_world_z(1000), clamp_world_z(7)), (WORLD_Z_MIN, WORLD_Z_MAX, 7));
    }

    #[test]
    fn client_files_take_only_an_i8() {
        assert_eq!(client_file_z(-128).unwrap(), i8::MIN);
        assert_eq!(client_file_z(127).unwrap(), i8::MAX);
        for z in [-129, 128, WORLD_Z_MIN, WORLD_Z_MAX] {
            assert!(client_file_z(z).unwrap_err().to_string().contains(&format!("z {z} does not fit")), "{z}");
        }
    }
}
