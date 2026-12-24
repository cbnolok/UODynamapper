//! The light id sprites, `runtime_specs/lights/LightIdSprites.kdl`: the light texture and scale KR-like, Enhanced and
//! UOD-Painterly draw a placed light of a light.mul id with (`client_light_sprites`), as an item's tileart names them
//! for its light sprite (`TileMetaItemLight`). A light's own texture and scale, when it has them, take their place.
//! A dark light id (`dark=true`, light.mul's 31 to 36) draws its light.mul shape instead, which takes light away.
//! Classic draws the light.mul light itself. The file is hand-written and read strictly (`uot_kdl::strict`): every
//! error names its line. It is read at startup; a user copy under the cache dir takes the bundled file's place
//! (`settings::runtime_specs`).

use std::collections::BTreeMap;

use bevy::prelude::Resource;
use color_eyre::eyre;
use uot_kdl::ast::{Literal, Node, Value};
use uot_kdl::span::LineSpan;
use uot_kdl::strict::{self, NodeSchema};

use crate::settings::runtime_specs::SpecFiles;
use crate::world::placed::LIGHT_SPRITE_SCALE_RANGE;

/// The folder of the file under `runtime_specs`, and its name.
pub const LIGHT_ID_SPRITES_SPECS_FOLDER: &str = "lights";
pub const LIGHT_ID_SPRITES_FILE_NAME: &str = "LightIdSprites.kdl";
/// What the log calls the file.
const LIGHT_ID_SPRITES_WHAT: &str = "the light id sprites";

const LIGHT_NODE: &str = "light";
const TEXTURE_PROPERTY: &str = "texture";
const SCALE_PROPERTY: &str = "scale";
const DARK_PROPERTY: &str = "dark";
pub const LIGHT_ID_SPRITES_SCHEMA: &[NodeSchema] =
    &[NodeSchema::leaf(LIGHT_NODE, &[TEXTURE_PROPERTY, SCALE_PROPERTY, DARK_PROPERTY])];

/// The sprite of a light id: the `TerrainTexture.uop` entry of its light texture and the scale it is drawn at, texture
/// pixels to sprite pixels as the tileart's light scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightIdSprite {
    /// `None` for a dark light (`dark=true`): its sprite is its light.mul shape's darkening pixels, which take light
    /// away and deepen the night under them, as the Classic client's dark lights do
    /// (`light_sprite_draw::LightTextures`).
    pub texture: Option<u16>,
    pub scale: f32,
}

/// The sprites of the light ids the file lists.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct LightIdSprites {
    by_id: BTreeMap<u16, LightIdSprite>,
}

impl LightIdSprites {
    /// Reads the file at startup: the bundled file is required, a missing or invalid one stops the app; a user copy
    /// that does not read leaves it in force, with a warning.
    pub fn load() -> Self {
        let loaded = SpecFiles::of(LIGHT_ID_SPRITES_SPECS_FOLDER, LIGHT_ID_SPRITES_FILE_NAME)
            .load(Self::decode)
            .unwrap_or_else(|error| crate::settings::exit_on_startup_config_error(&error));
        loaded.report(LIGHT_ID_SPRITES_WHAT);
        loaded.value
    }

    pub fn decode(source_name: &str, text: &str) -> eyre::Result<Self> {
        let document = uot_kdl::parse_ast_line_span(source_name, text)
            .map_err(|error| strict::in_file(source_name, strict::describe_error(text, &error)))?;
        let mut by_id = BTreeMap::new();
        let mut lines = BTreeMap::new();
        for node in &document.nodes {
            let (light_id, sprite) = strict::node_schema(node, None, LIGHT_ID_SPRITES_SCHEMA)
                .and_then(|schema| decode_row(node, schema))
                .map_err(|error| strict::in_file(source_name, error))?;
            let line = node.node_name.span().0.line + 1;
            if let Some(earlier) = lines.insert(light_id, line) {
                let error = strict::error_at(node.node_name.span(),
                    format!("light {light_id} is listed already, on line {earlier}"));
                return Err(strict::in_file(source_name, error));
            }
            by_id.insert(light_id, sprite);
        }
        Ok(Self { by_id })
    }

    /// The sprite of the light id; `None` when the file does not list it.
    pub fn get(&self, light_id: u16) -> Option<LightIdSprite> {
        self.by_id.get(&light_id).copied()
    }

    /// The light ids the file lists and their sprites, by id.
    pub fn iter(&self) -> impl Iterator<Item = (u16, LightIdSprite)> + '_ {
        self.by_id.iter().map(|(id, sprite)| (*id, *sprite))
    }
}

fn decode_row(node: &Node<LineSpan>, schema: &NodeSchema) -> eyre::Result<(u16, LightIdSprite)> {
    strict::check_properties(node, schema.properties)?;
    strict::reject_children(node)?;
    let light_id = match node.arguments.as_slice() {
        [id] => small_number(id, "the light id")?,
        arguments => {
            let span = arguments.get(1).map_or(node.node_name.span(), |extra| extra.literal.span());
            return Err(strict::error_at(span, format!("`{LIGHT_NODE}` takes a light id; found {} arguments",
                arguments.len())));
        }
    };
    let dark = match strict::property(node, DARK_PROPERTY).map(|value| (value, &*value.literal)) {
        None => false,
        Some((_, Literal::Bool(dark))) => *dark,
        Some((value, _)) => {
            return Err(strict::error_at(value.literal.span(), format!("{DARK_PROPERTY}: expected true or false")));
        }
    };
    let texture = match strict::property(node, TEXTURE_PROPERTY) {
        Some(value) if dark => {
            return Err(strict::error_at(value.literal.span(),
                format!("{TEXTURE_PROPERTY}: a dark light draws its light.mul shape, not a light texture")));
        }
        None if dark => None,
        _ => Some(small_number(strict::required_property(node, TEXTURE_PROPERTY)?, TEXTURE_PROPERTY)?),
    };
    let value = strict::required_property(node, SCALE_PROPERTY)?;
    let scale = strict::value_f32(value, SCALE_PROPERTY)?;
    if !LIGHT_SPRITE_SCALE_RANGE.contains(&scale) {
        return Err(strict::error_at(value.literal.span(), format!("{SCALE_PROPERTY}: {scale} is outside {}..={}",
            LIGHT_SPRITE_SCALE_RANGE.start(), LIGHT_SPRITE_SCALE_RANGE.end())));
    }
    Ok((light_id, LightIdSprite { texture, scale }))
}

/// A light id or a texture entry: a whole number up to `u16::MAX`.
fn small_number(value: &Value<LineSpan>, field: &str) -> eyre::Result<u16> {
    let number = strict::value_u32(value, field)?;
    u16::try_from(number).map_err(|_| strict::error_at(value.literal.span(),
        format!("{field}: {number} is past {}", u16::MAX)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::lighting::static_lights::light_darkens;
    use crate::world::placed::tests::{shipped_light_ids, SHIPPED_LIGHT_TEXTURES};
    use std::collections::BTreeSet;

    const FILE: &str = "LightIdSprites.kdl";
    /// light.mul's dark lights: ServUO's `LightType` `DarkSouthEast` to `DarkCircle300`.
    const DARK_LIGHT_IDS: std::ops::RangeInclusive<u16> = 31..=36;
    const BUNDLED: &str = include_str!("../../../assets/runtime_specs/lights/LightIdSprites.kdl");

    fn decode(text: &str) -> LightIdSprites {
        LightIdSprites::decode(FILE, text).unwrap_or_else(|error| panic!("{error:#}"))
    }

    /// The error starts with the file and the line, and says what is wrong.
    fn assert_error(text: &str, line: usize, needle: &str) {
        let error = format!("{:#}", LightIdSprites::decode(FILE, text).expect_err("the file should not read"));
        assert!(error.starts_with(&format!("{FILE}: line {line}, column ")), "{error}");
        assert!(error.contains(needle), "{error}");
    }

    #[test]
    fn a_listed_light_takes_its_texture_and_scale_and_the_others_none() {
        let sprites = decode("light 0 texture=1 scale=2 // a lantern\nlight 40 texture=4 scale=1.5 dark=false\n");
        assert_eq!(sprites.get(0), Some(LightIdSprite { texture: Some(1), scale: 2.0 }));
        assert_eq!(sprites.get(40), Some(LightIdSprite { texture: Some(4), scale: 1.5 }));
        assert_eq!(sprites.get(1), None);
        assert_eq!(sprites.iter().map(|(id, _)| id).collect::<Vec<_>>(), [0, 40]);
    }

    /// A dark light takes no texture: its sprite is its light.mul shape.
    #[test]
    fn a_dark_light_takes_its_light_mul_shape() {
        let sprites = decode("light 32 dark=true scale=1\n");
        assert_eq!(sprites.get(32), Some(LightIdSprite { texture: None, scale: 1.0 }));
    }

    /// The bundled file gives every light.mul light of the shipped client a sprite of one of its EC light textures,
    /// but the dark lights, which draw their light.mul shape.
    #[test]
    fn the_bundled_file_gives_every_shipped_light_a_shipped_texture() {
        let sprites = decode(BUNDLED);
        let listed = sprites.iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(listed, shipped_light_ids());
        let textures = BTreeSet::from(SHIPPED_LIGHT_TEXTURES);
        for (id, sprite) in sprites.iter() {
            match sprite.texture {
                Some(texture) => assert!(textures.contains(&texture), "light {id}: texture {texture} is not shipped"),
                None => assert!(DARK_LIGHT_IDS.contains(&id), "light {id} is dark"),
            }
        }
        assert!(DARK_LIGHT_IDS.into_iter().all(|id| sprites.get(id).is_some_and(|sprite| sprite.texture.is_none())));
    }

    /// The same against the packages: every light.mul shape of world_lights.uddp has a row, and every row's texture is
    /// one of tex_aux_ec.uddp's light textures.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn the_bundled_file_covers_the_packages_lights() {
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let lights = udd_assets::world_lights::WorldLightsPackage::load(root.join("world_lights.uddp")).unwrap();
        let tex_aux = udd_assets::tex_aux_ec::TexAuxEcPackage::load(root.join("tex_aux_ec.uddp")).unwrap();
        let sprites = decode(BUNDLED);
        let shapes = lights.slots().iter().filter(|slot| slot.is_present()).map(|slot| slot.light_id)
            .collect::<BTreeSet<_>>();
        assert!(!shapes.is_empty());
        for id in &shapes {
            assert!(u16::try_from(*id).ok().and_then(|id| sprites.get(id)).is_some(), "light {id} has no row");
        }
        let textures = tex_aux.light_texture_entries().collect::<BTreeSet<_>>();
        for (id, sprite) in sprites.iter() {
            let darkens = light_darkens(&lights.read_light_intensities(u32::from(id)).unwrap());
            assert_eq!(sprite.texture.is_none(), darkens, "light {id}: dark in the file and in light.mul alike");
            if let Some(texture) = sprite.texture {
                assert!(textures.contains(&u32::from(texture)), "light {id}: no light texture {texture}");
            }
        }
    }

    #[test]
    fn errors_name_the_line() {
        assert_error("light 1 texture=1 scale=2\nitem 2 texture=1 scale=2\n", 2,
            "unknown node `item` at the top level: expected `light`");
        assert_error("light 1 texture=1 size=2\n", 1, "unknown property `size` of `light`");
        assert_error("light 1 scale=2\n", 1, "`light`: missing texture=");
        assert_error("light 1 texture=1\n", 1, "`light`: missing scale=");
        assert_error("light 1 texture=1 scale=\"big\"\n", 1, "scale: expected a number");
        assert_error("light 1 texture=1 scale=0.2\n", 1, "scale: 0.2 is outside 0.25..=8");
        assert_error("light 1 texture=1 scale=9\n", 1, "scale: 9 is outside 0.25..=8");
        assert_error("light 70000 texture=1 scale=2\n", 1, "the light id: 70000 is past 65535");
        assert_error("light 1 texture=70000 scale=2\n", 1, "texture: 70000 is past 65535");
        assert_error("light texture=1 scale=2\n", 1, "found 0 arguments");
        assert_error("light 1 2 texture=1 scale=2\n", 1, "found 2 arguments");
        assert_error("light 1 texture=1 scale=2 { light 2 texture=1 scale=2; }\n", 1, "`light` takes no children");
        assert_error("light 5 texture=1 scale=2\nlight 5 texture=2 scale=1\n", 2,
            "light 5 is listed already, on line 1");
        assert_error("light 32 dark=true texture=1 scale=1\n", 1,
            "texture: a dark light draws its light.mul shape, not a light texture");
        assert_error("light 32 dark=1 scale=1\n", 1, "dark: expected true or false");
        assert_error("light 32 dark=false scale=1\n", 1, "`light`: missing texture=");
        assert_error("light 32 dark=true\n", 1, "`light`: missing scale=");
    }
}
