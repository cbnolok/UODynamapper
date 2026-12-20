use crate::ui::dialogs;
use crate::input::input_actions::{ActionCloseActiveDialog, ActionToggleGumpDialog};
use crate::ui::dialogs::image_background::{image_background_control, ImageBackground};
use crate::ui::dialogs::paperdoll_ec::{paperdoll_drawing, EnhancedPaperdoll, PaperdollCanvas, PaperdollItem};
use crate::ui::dialogs::paperdoll_menu::{
    menu_ui, write_choice, ChosenRule, MenuAction, PaperdollDrawn, PaperdollMenu, PickLayer,
};
use crate::content::paperdoll::{
    measured_garment, taken_off, PaperdollOrder, PaperdollOverrides, TakenOff, PAPERDOLL_OVERRIDES_FILE_NAME,
};
use crate::settings::runtime_specs::SpecFiles;
use crate::render::view::camera::UiCameraResource;
use crate::settings::GumpClient;
use crate::content::{gumps::GumpMapRes, HuesPackageRes, PaperdollEcPackageRes, TileMetaPackageRes};
use udd_assets::tilemeta::{TileMetaClassicPaperdoll, TileMetaItemDefinitions, TileMetaItemTile};
use crate::ingame_sysmessage_logger;
use crate::{
    app::paths,
    prelude::*,
};
use bevy::prelude::*;
use bevy_egui::{egui, EguiContexts, EguiPrimaryContextPass, EguiTextureHandle};
use std::collections::HashSet;
use uocf::classic::paperdoll_gump::{item_anim, item_gump, paperdoll_body};
use uocf::classic::paperdoll_profiles::{decode_paperdoll_profiles, PaperdollProfile};
use uocf::enhanced::mobile_body::DEFAULT_GENDER;
use uocf::enhanced::paperdoll::{
    body_frame, item_layer, WearableRules, Wearer, LAYER_COUNT, SLOT_NAMES, WEARABLE_RULES_FILE_NAME,
};
use uocf::enhanced::paperdoll_gump::legacy_gump_number;
use uocf::enhanced::tileart::TaeFlag;

#[derive(Resource)]
pub struct GumpDialogState {
    pub open: bool,
    pub id: String,
    open_gumps: Vec<OpenGump>,
    pub paperdoll_open: bool,
    pub paperdoll_profile_id: String,
    pub paperdoll_body_id: String,
    pub paperdoll_body_hue: String,
    paperdoll_equipment: Vec<PaperdollEquipmentRow>,
    /// The worn items whose missing Enhanced paperdoll frame has been logged: each is logged once.
    enhanced_paperdoll_misses_logged: HashSet<u32>,
    /// The paperdoll overrides changed: every open paperdoll is drawn again.
    paperdolls_stale: bool,
    /// What tells the next gump window apart from the others, of the same title too.
    next_window_number: u64,
}

struct OpenGump {
    title: String,
    /// The egui window's own id: windows of the same title would be one window.
    window_id: egui::Id,
    /// The image's size in the window, in points.
    size: egui::Vec2,
    image: Handle<Image>,
    texture_id: egui::TextureId,
    content: OpenGumpContent,
    /// How `image` was drawn; a setting change that draws it otherwise redraws it.
    drawn_as: DrawnAs,
    /// Why the "Gumps and paperdoll" choice has no image for this window, shown in place of the image.
    error: Option<String>,
    /// What a paperdoll window draws, for its right-click menu; `None` for a gump.
    paperdoll: Option<PaperdollDrawn>,
    /// The menu of the last right-click on the paperdoll.
    menu: Option<PaperdollMenu>,
}

/// What an open gump window draws, kept so a "Gumps and paperdoll" change can redraw it from the other package.
enum OpenGumpContent {
    Gump(u32),
    /// A paperdoll as asked for: each drawing finds its layers or frames.
    Paperdoll(PaperdollRequest),
}

/// A paperdoll as the dialog asks for it.
struct PaperdollRequest {
    profile: PaperdollProfile,
    /// The body gump of the gump paperdoll; the 3D paperdoll draws the profile's body.
    body_gump: Option<u32>,
    body_hue: u16,
    items: Vec<PaperdollItem>,
}

/// How an open window's image is drawn: from the gumps of the package the "Gumps and paperdoll" preference reads, or,
/// for a paperdoll with Enhanced gumps and paperdoll, from the 3D frames of paperdoll_ec.uddp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawnAs {
    Gumps(GumpClient),
    EnhancedFrames,
}

impl DrawnAs {
    /// How `content` is drawn with `client`'s gumps and paperdoll: an Enhanced paperdoll takes the 3D
    /// frames when the setting asks for them and paperdoll_ec.uddp is loaded, else the gumps.
    fn for_content(
        content: &OpenGumpContent,
        client: GumpClient,
        enhanced_paperdoll: EnhancedPaperdoll,
        frames_loaded: bool,
    ) -> Self {
        let frames = matches!(content, OpenGumpContent::Paperdoll(_))
            && client == GumpClient::Enhanced
            && enhanced_paperdoll == EnhancedPaperdoll::Frames
            && frames_loaded;
        if frames { Self::EnhancedFrames } else { Self::Gumps(client) }
    }
}

enum GumpOpenRequest {
    GumpById,
    Paperdoll,
}

#[derive(Clone)]
struct PaperdollEquipmentRow {
    item_id: String,
    hue: String,
}

impl Default for PaperdollEquipmentRow {
    fn default() -> Self {
        Self {
            item_id: String::new(),
            hue: "0".to_string(),
        }
    }
}

impl GumpDialogState {
    /// The egui id of the next gump window, another for each.
    fn next_window_id(&mut self) -> egui::Id {
        self.next_window_number += 1;
        egui::Id::new((GUMP_WINDOW_ID_SALT, self.next_window_number))
    }
}

impl Default for GumpDialogState {
    fn default() -> Self {
        Self {
            open: false,
            id: String::new(),
            open_gumps: Vec::new(),
            paperdoll_open: false,
            paperdoll_profile_id: "human_male".to_string(),
            paperdoll_body_id: String::new(),
            paperdoll_body_hue: "0".to_string(),
            paperdoll_equipment: vec![PaperdollEquipmentRow::default(); 6],
            enhanced_paperdoll_misses_logged: HashSet::new(),
            paperdolls_stale: false,
            next_window_number: 0,
        }
    }
}

#[derive(Resource, Clone)]
struct PaperdollProfilesRes {
    profiles: Vec<PaperdollProfile>,
}

/// The paperdoll draw order of `WearableRules.kdl`, shared with the uocf editor: both paperdolls draw the worn layers
/// in it, then take off what a robe covers, by the decisions paperdoll_ec.uddp stores under the user's
/// `PaperdollOverrides.kdl`.
#[derive(Resource, Default, Clone)]
struct PaperdollOrderRes(PaperdollOrder);

/// Where the paperdoll overrides come from and where the paperdoll windows write the user's choices.
#[derive(Resource, Default)]
struct PaperdollOverridesFilesRes {
    /// The bundled `PaperdollOverrides.kdl`, which the first choice starts the user's copy from, and the user's copy
    /// (`cache/runtime_specs/paperdoll/`), read in its place when it exists.
    files: SpecFiles,
    /// Why the user's copy did not read at startup, shown in the paperdoll menu until a choice writes it.
    user_error: Option<String>,
}

/// The folder of the paperdoll specs among the runtime specs, bundled (`assets/runtime_specs/`) and the user's copies
/// (`cache/runtime_specs/`, `settings::runtime_specs`).
const PAPERDOLL_SPECS_FOLDER: &str = "paperdoll";
const PAPERDOLL_PROFILES_FILE_NAME: &str = "PaperdollProfiles.kdl";
/// The folder of the cache dir the paperdoll windows wrote the user's `PaperdollOverrides.kdl` in before the runtime
/// specs had user copies; such a copy moves to its place at startup.
const OLD_USER_OVERRIDES_DIR: &str = "settings";

#[cfg(test)]
mod robe_edges;

#[cfg(test)]
mod tests {
    use super::*;

    /// Gump windows are apart, of the same title too: each has its own egui id.
    #[test]
    fn every_gump_window_has_its_own_id() {
        let mut state = GumpDialogState::default();
        assert_ne!(state.next_window_id(), state.next_window_id());
    }

    /// Enter opens the gump from Open Gump's ID field, not from anywhere else in the dialog.
    #[test]
    fn enter_opens_the_gump_from_the_id_field_alone() {
        let ctx = egui::Context::default();
        let profiles = bundled_profiles();
        let mut state = GumpDialogState { open: true, paperdoll_open: true, ..default() };
        let mut frame = |focus_id_field: bool| {
            if focus_id_field {
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(GUMP_ID_FIELD)));
            }
            let enter = egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let (mut background, mut paperdoll) = (ImageBackground::default(), EnhancedPaperdoll::default());
            ctx.begin_pass(egui::RawInput { events: vec![enter], ..default() });
            let request =
                render_open_gump_dialog(&mut ctx.clone(), &mut state, &profiles, &mut background, &mut paperdoll);
            let _ = ctx.end_pass();
            request
        };
        assert!(frame(false).is_none(), "Enter with no field focused opened the gump");
        assert!(matches!(frame(true), Some(GumpOpenRequest::GumpById)));
    }

    /// The server body of each bundled profile.
    const PROFILE_BODIES: [(&str, u32); 6] = [
        ("human_male", 400),
        ("human_female", 401),
        ("elf_male", 605),
        ("elf_female", 606),
        ("gargoyle_male", 666),
        ("gargoyle_female", 667),
    ];

    fn bundled_profiles() -> PaperdollProfilesRes {
        PaperdollProfilesRes::load_from_str(
            "PaperdollProfiles.kdl",
            include_str!("../../../assets/runtime_specs/paperdoll/PaperdollProfiles.kdl"),
        )
        .unwrap_or_else(|error| panic!("profiles parse: {error}"))
    }

    fn bundled_rules() -> WearableRules {
        WearableRules::decode(include_str!("../../../assets/runtime_specs/paperdoll/WearableRules.kdl"))
            .unwrap_or_else(|error| panic!("wearable rules parse: {error:?}"))
    }

    /// The bundled rules and overrides.
    fn bundled_order() -> PaperdollOrder {
        let overrides = PaperdollOverrides::decode(
            PAPERDOLL_OVERRIDES_FILE_NAME,
            include_str!("../../../assets/runtime_specs/paperdoll/PaperdollOverrides.kdl"),
        )
        .unwrap();
        PaperdollOrder { rules: bundled_rules(), overrides }
    }

    /// Each paperdoll spec reads the user's copy under `cache/runtime_specs/paperdoll/` in place of the bundled file,
    /// with the decoder used at startup; a copy that does not read leaves the bundled file in force, and the overrides
    /// the paperdoll windows wrote in `cache/settings/` move to their place.
    #[test]
    fn the_paperdoll_specs_read_the_users_copies() {
        const ONE_PROFILE: &str = "profile \"only\" equipment_offset=50000 body=400\n";
        const UNCLOSED_RULES: &str = "draworder \"paperdoll\" {\n";
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let cache = std::env::temp_dir().join(format!("dynamapper-paperdoll-specs-{}", std::process::id()));
        if cache.exists() {
            std::fs::remove_dir_all(&cache).unwrap();
        }
        let files = |file_name| SpecFiles::under(&assets, &cache, PAPERDOLL_SPECS_FOLDER, file_name);
        let profiles = files(PAPERDOLL_PROFILES_FILE_NAME);
        let rules = files(WEARABLE_RULES_FILE_NAME);
        let overrides = files(PAPERDOLL_OVERRIDES_FILE_NAME);
        assert_eq!(profiles.user, cache.join("runtime_specs/paperdoll/PaperdollProfiles.kdl"));
        assert_eq!(profiles.load(PaperdollProfilesRes::load_from_str).unwrap().path, profiles.bundled);
        assert_eq!(rules.load(decode_wearable_rules).unwrap().path, rules.bundled);
        assert_eq!(overrides.load(PaperdollOverrides::decode).unwrap().path, overrides.bundled);

        std::fs::create_dir_all(profiles.user.parent().unwrap()).unwrap();
        std::fs::write(&profiles.user, ONE_PROFILE).unwrap();
        let loaded = profiles.load(PaperdollProfilesRes::load_from_str).unwrap();
        assert_eq!((loaded.path, loaded.value.profiles.len()), (profiles.user.clone(), 1));
        std::fs::copy(&rules.bundled, &rules.user).unwrap();
        assert_eq!(rules.load(decode_wearable_rules).unwrap().path, rules.user);

        let old = cache.join(OLD_USER_OVERRIDES_DIR).join(PAPERDOLL_OVERRIDES_FILE_NAME);
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::copy(&overrides.bundled, &old).unwrap();
        overrides.adopt_old_copy(&old);
        assert!(!old.exists());
        assert_eq!(overrides.load(PaperdollOverrides::decode).unwrap().path, overrides.user);

        std::fs::write(&rules.user, UNCLOSED_RULES).unwrap();
        let invalid = rules.load(decode_wearable_rules).unwrap();
        assert_eq!(invalid.path, rules.bundled);
        let error = format!("{:#}", invalid.user_error.unwrap());
        assert!(error.starts_with(&rules.user.display().to_string()), "{error}");
        std::fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn bundled_paperdoll_specs_parse() {
        let profiles = bundled_profiles();
        for (id, body) in PROFILE_BODIES {
            let profile = profiles.profile(id).unwrap_or_else(|| panic!("no profile {id}"));
            assert_eq!(profile.body, body, "{id}");
        }
        const CAPE_PRIORITY: i32 = 500;
        let cape = uocf::enhanced::paperdoll::slot_layer("cape").unwrap();
        assert_eq!(bundled_rules().base_priority(cape), CAPE_PRIORITY);
    }

    const BODY_GUMP: u32 = 12;
    const SHIRT: u32 = 5399;
    const PLATE_CHEST: u32 = 5141;
    /// A necklace whose rule draws it over a chest piece.
    const NECKLACE: u32 = 4232;
    const LONG_HAIR: u32 = 8252;
    /// One of the beards whose tiledata layer is hair (11) and whose `tileart.uop` layer is facial hair (16).
    const BEARD: u32 = 17069;
    const ROBE: u32 = 7939;
    const TORSO_LAYER: u8 = 5;
    const NECK_LAYER: u8 = 10;
    const HAIR_LAYER: u8 = 11;
    const CHEST_LAYER: u8 = 13;
    const FACIAL_HAIR_LAYER: u32 = 16;
    const DRESS_LAYER: u8 = 22;

    /// The tiledata record of a worn item: its layer, its paperdoll gump (`anim_id`) and whether it hues only greys.
    fn worn_tile(tile_id: u32, layer: u8, anim_id: u16, partial_hue: bool) -> TileMetaItemTile {
        TileMetaItemTile {
            tile_id,
            quality: layer,
            anim_id,
            flags: if partial_hue { TaeFlag::PartialHue.bits() } else { 0 },
            ..bytemuck::Zeroable::zeroed()
        }
    }

    fn worn_tiles() -> Vec<TileMetaItemTile> {
        vec![
            worn_tile(SHIRT, TORSO_LAYER, 1, false),
            worn_tile(PLATE_CHEST, CHEST_LAYER, 2, true),
            worn_tile(NECKLACE, NECK_LAYER, 3, false),
            worn_tile(LONG_HAIR, HAIR_LAYER, 4, false),
            worn_tile(BEARD, HAIR_LAYER, 5, false),
            worn_tile(ROBE, DRESS_LAYER, 6, false),
        ]
    }

    /// The worn items' `tileart.uop` records: the second Appearance property the Enhanced gump paperdoll numbers them
    /// by, equal to the tiledata anim as in the shipped data, and the beard's layer, the facial hair layer.
    fn worn_definitions() -> TileMetaItemDefinitions {
        use uocf::enhanced::tileart::{PropertyKey, TaeProp, TileArtEntry};
        let mut records: Vec<TileArtEntry> = worn_tiles()
            .iter()
            .map(|tile| TileArtEntry {
                tile_id: tile.tile_id,
                prop_vector1: if tile.tile_id == BEARD {
                    vec![TaeProp { id: PropertyKey::Layer as u8, val: FACIAL_HAIR_LAYER }]
                } else {
                    Vec::new()
                },
                prop_vector2: vec![TaeProp { id: PropertyKey::Appearance as u8, val: u32::from(tile.anim_id) }],
                ..TileArtEntry::default()
            })
            .collect();
        records.sort_by_key(|record| record.tile_id);
        TileMetaItemDefinitions::from_tileart(records.iter().map(|record| (record.tile_id, record))).unwrap()
    }

    fn any_gump(_: u32) -> bool {
        true
    }

    /// The Classic rule with no `mobtypes.txt`, `Equipconv.def` or `gump.def` rows, and every gump present: the
    /// tiledata anim + 50,000, + 10,000 for a woman.
    fn every_classic_gump() -> ClassicGumpSources<'static> {
        ClassicGumpSources { tables: Box::leak(Box::default()), has_gump: &any_gump }
    }

    fn request(items: &[u32]) -> PaperdollRequest {
        PaperdollRequest {
            profile: bundled_profiles().profile("human_male").unwrap().clone(),
            body_gump: Some(BODY_GUMP),
            body_hue: 0,
            items: items.iter().map(|&item_id| PaperdollItem { item_id, hue: 0 }).collect(),
        }
    }

    fn layer_gumps(
        request: &PaperdollRequest,
        client: GumpClient,
    ) -> color_eyre::eyre::Result<Vec<(u32, bool)>> {
        let tiles = worn_tiles();
        let tile = |item_id: u32| tiles.iter().find(|tile| tile.tile_id == item_id).copied();
        let none = StoredDressDecisions::none();
        let layers =
            gump_paperdoll_layers(request, client, tile, &worn_definitions(), every_classic_gump(), &bundled_order(), &none)?;
        Ok(layers.iter().map(|layer| (layer.gump_id, layer.partial_hue)).collect())
    }

    /// The gump paperdoll draws the body, then the worn items in the shared draw order: tiledata layer 13 is the chest
    /// (a chest piece hides the shirt, and the necklace goes over it), and only Enhanced gumps wear the beard on
    /// its `tileart.uop` layer, next to the hair.
    #[test]
    fn gump_paperdoll_draws_the_worn_layers_in_the_shared_order() {
        let offset = bundled_profiles().profile("human_male").unwrap().equipment_offset;
        let gump = |anim_id: u32| offset + anim_id;
        let classic = layer_gumps(&request(&[SHIRT, PLATE_CHEST, NECKLACE, LONG_HAIR]), GumpClient::Classic).unwrap();
        assert_eq!(classic, vec![(BODY_GUMP, true), (gump(2), true), (gump(3), false), (gump(4), false)]);

        let bearded = request(&[SHIRT, PLATE_CHEST, NECKLACE, LONG_HAIR, BEARD]);
        let enhanced = layer_gumps(&bearded, GumpClient::Enhanced).unwrap();
        assert_eq!(
            enhanced,
            vec![(BODY_GUMP, true), (gump(2), true), (gump(3), false), (gump(4), false), (gump(5), false)]
        );
        let error = layer_gumps(&bearded, GumpClient::Classic).unwrap_err().to_string();
        assert_eq!(error, format!("Equipment items {LONG_HAIR} and {BEARD} are both worn on layer 11 (hair)."));

        let mut bodiless = request(&[SHIRT]);
        bodiless.body_gump = None;
        let error = layer_gumps(&bodiless, GumpClient::Classic).unwrap_err().to_string();
        assert_eq!(error, "The gump paperdoll needs a body gump ID.");
    }

    /// A robe takes off what its stored decision says: the plate chest, then the shirt the plate chest hid, which the
    /// client's rules draw again once the plate chest is off; the necklace, drawn over the robe, stays. A garment the
    /// decision keeps stays; with no decision, the client's rules alone: the plate chest hides the shirt.
    #[test]
    fn gump_paperdoll_takes_off_what_a_robe_covers() {
        use udd_assets::paperdoll_ec::{layer_mask, PaperdollEcDressDecision, PaperdollEcDressDecisions, PaperdollEcKeptGarment};
        const BODY_FRAME: u16 = 400;
        const PLATE_CHEST_BEYOND: u32 = 5210;
        let offset = bundled_profiles().profile("human_male").unwrap().equipment_offset;
        let gump = |anim_id: u32| offset + anim_id;
        let tiles = worn_tiles();
        let tile = |item_id: u32| tiles.iter().find(|tile| tile.tile_id == item_id).copied();
        let dressed = request(&[SHIRT, PLATE_CHEST, NECKLACE, ROBE]);
        let gumps = |stored: &StoredDressDecisions| -> Vec<u32> {
            gump_paperdoll_layers(
                &dressed, GumpClient::Classic, tile, &worn_definitions(), every_classic_gump(), &bundled_order(), stored,
            )
            .unwrap()
                .iter()
                .map(|layer| layer.gump_id)
                .collect()
        };
        let decisions = |kept: Vec<PaperdollEcKeptGarment>| PaperdollEcDressDecisions {
            slots: layer_mask([usize::from(TORSO_LAYER), usize::from(CHEST_LAYER)]),
            decisions: vec![PaperdollEcDressDecision { item_id: ROBE, body: BODY_FRAME, kept }],
        };
        let stored =
            |decisions| StoredDressDecisions { decisions: Some(decisions), body_frame: Some(u32::from(BODY_FRAME)), frames: None };
        let takes_all = decisions(Vec::new());
        assert_eq!(gumps(&stored(&takes_all)), [BODY_GUMP, gump(6), gump(3)]);
        let keeps_plate = decisions(vec![PaperdollEcKeptGarment { item_id: PLATE_CHEST, beyond_edge: PLATE_CHEST_BEYOND }]);
        assert_eq!(gumps(&stored(&keeps_plate)), [BODY_GUMP, gump(2), gump(6), gump(3)]);
        assert_eq!(gumps(&StoredDressDecisions::none()), [BODY_GUMP, gump(2), gump(6), gump(3)]);
    }

    /// Enhanced gumps are numbered as the Enhanced client numbers them: by tileart's second Appearance property, not
    /// the tiledata anim, and an item with no record by its own id.
    #[test]
    fn enhanced_gumps_take_the_enhanced_clients_number() {
        use uocf::enhanced::tileart::{PropertyKey, TaeProp, TileArtEntry};
        const SHIRT_APPEARANCE: u32 = 434;
        let shirt = TileArtEntry {
            tile_id: SHIRT,
            prop_vector2: vec![TaeProp { id: PropertyKey::Appearance as u8, val: SHIRT_APPEARANCE }],
            ..TileArtEntry::default()
        };
        let definitions = TileMetaItemDefinitions::from_tileart([(SHIRT, &shirt)]).unwrap();
        let offset = bundled_profiles().profile("human_male").unwrap().equipment_offset;
        let tiles = worn_tiles();
        let tile = |item_id: u32| tiles.iter().find(|tile| tile.tile_id == item_id).copied();
        let none = StoredDressDecisions::none();
        let layers = gump_paperdoll_layers(
            &request(&[SHIRT, NECKLACE]), GumpClient::Enhanced, tile, &definitions, every_classic_gump(), &bundled_order(),
            &none,
        )
        .unwrap();
        let gumps: Vec<u32> = layers.iter().map(|layer| layer.gump_id).collect();
        assert_eq!(gumps, [BODY_GUMP, offset + SHIRT_APPEARANCE, offset + NECKLACE]);
    }

    /// With Enhanced gumps, a female profile's item falls back to its male gump when its own is missing; a gump
    /// missing after that leaves out only its layer, while the body is never left out.
    #[test]
    fn a_missing_female_gump_falls_back_to_the_male_one() {
        let profiles = bundled_profiles();
        let male = profiles.profile("human_male").unwrap();
        let female = profiles.profile("human_female").unwrap();
        assert_eq!(male.fallback_equipment_offset, None);
        assert_eq!(female.fallback_equipment_offset, Some(male.equipment_offset));

        let mut dressed = request(&[SHIRT, NECKLACE]);
        dressed.profile = female.clone();
        let tiles = worn_tiles();
        let tile = |item_id: u32| tiles.iter().find(|tile| tile.tile_id == item_id).copied();
        let none = StoredDressDecisions::none();
        let layers = gump_paperdoll_layers(
            &dressed, GumpClient::Enhanced, tile, &worn_definitions(), every_classic_gump(), &bundled_order(), &none,
        )
        .unwrap();
        let (shirt, necklace) = (&layers[1], &layers[2]);
        assert_eq!((shirt.gump_id, shirt.fallback_gump_id), (female.equipment_offset + 1, Some(male.equipment_offset + 1)));
        assert_eq!(layers[0].fallback_gump_id, None, "the body gump has no fallback");

        // The shirt has only its male gump, the necklace has both, and the body gump is missing.
        let present = [male.equipment_offset + 1, female.equipment_offset + 3, male.equipment_offset + 3];
        let has_gump = |gump_id: u32| present.contains(&gump_id);
        assert_eq!(layer_gump(shirt, has_gump), Some(male.equipment_offset + 1));
        assert_eq!(layer_gump(necklace, has_gump), Some(female.equipment_offset + 3));
        assert_eq!(layer_gump(&layers[0], has_gump), None);
        assert_eq!(layers[0].item, None, "the body is never left out");
        assert_eq!(describe_item(shirt.item.unwrap()), format!("item {SHIRT} (0x{SHIRT:04X}) on torso"));
    }

    /// Classic gumps follow the Classic client's rule on the profile's body: a woman's shirt takes the male gump when
    /// her own is missing, and her necklace the gump of its `Equipconv.def` row; neither has a fallback left.
    #[test]
    fn classic_gumps_follow_the_classic_client_rule() {
        use udd_assets::tilemeta::classic_paperdoll::TileMetaEquipConvRow;
        use uocf::classic::paperdoll_gump::{GUMP_FEMALE_OFFSET, GUMP_ITEM_BASE, HUMAN_FEMALE_BODY};
        const SHIRT_ANIM: u32 = 1;
        const NECKLACE_ANIM: u32 = 3;
        const NECKLACE_GUMP: u32 = 61_250;
        let tables = TileMetaClassicPaperdoll::from_client_rows(
            [],
            [TileMetaEquipConvRow {
                body: HUMAN_FEMALE_BODY,
                equipment: NECKLACE_ANIM,
                gump: NECKLACE_GUMP as i32,
                ..TileMetaEquipConvRow::default()
            }],
            [],
        )
        .unwrap();
        let present = [SHIRT_ANIM + GUMP_ITEM_BASE, NECKLACE_GUMP];
        let has_gump = |gump_id: u32| present.contains(&gump_id);
        let classic = ClassicGumpSources { tables: &tables, has_gump: &has_gump };
        let mut dressed = request(&[SHIRT, NECKLACE]);
        dressed.profile = bundled_profiles().profile("human_female").unwrap().clone();
        let tiles = worn_tiles();
        let tile = |item_id: u32| tiles.iter().find(|tile| tile.tile_id == item_id).copied();
        let none = StoredDressDecisions::none();
        let layers =
            gump_paperdoll_layers(&dressed, GumpClient::Classic, tile, &worn_definitions(), classic, &bundled_order(), &none)
                .unwrap();
        let gumps: Vec<_> = layers[1..].iter().map(|layer| (layer.gump_id, layer.fallback_gump_id)).collect();
        assert_eq!(gumps, [(SHIRT_ANIM + GUMP_ITEM_BASE, None), (NECKLACE_GUMP, None)]);
        // With her own gump present, she takes it.
        let classic = ClassicGumpSources { tables: &tables, has_gump: &any_gump };
        let layers =
            gump_paperdoll_layers(&dressed, GumpClient::Classic, tile, &worn_definitions(), classic, &bundled_order(), &none)
                .unwrap();
        assert_eq!(layers[1].gump_id, SHIRT_ANIM + GUMP_ITEM_BASE + GUMP_FEMALE_OFFSET);
    }

    fn profiles_error(content: &str) -> String {
        PaperdollProfilesRes::load_from_str("PaperdollProfiles.kdl", content).err().expect("profiles error").to_string()
    }

    #[test]
    fn paperdoll_profiles_reject_unknown_properties_and_missing_values() {
        assert_eq!(
            profiles_error("profile \"human_male\" equipment_offset=50000 canvas_w=260\n"),
            "PaperdollProfiles.kdl: line 1, column 45: unknown property `canvas_w` of `profile`: expected one of \
             `label`, `equipment_offset`, `fallback_equipment_offset`, `body`, `canvas_width`, `canvas_height`, \
             `body_x`, `body_y`, `equipment_x`, `equipment_y`"
        );
        assert_eq!(
            profiles_error("profiles \"human_male\" equipment_offset=50000\n"),
            "PaperdollProfiles.kdl: line 1, column 1: unknown node `profiles` at the top level: expected `profile`"
        );
        let missing = profiles_error("profile \"human_male\" label=\"Human Male\"\n");
        assert!(missing.starts_with("PaperdollProfiles.kdl: invalid KDL: line 1, column 1:"), "{missing}");
        assert!(missing.contains("equipment_offset"), "{missing}");
        let bodiless = profiles_error("profile \"human_male\" equipment_offset=50000\n");
        assert!(bodiless.contains("body"), "{bodiless}");
    }

    /// The 3D paperdoll shows with Enhanced gumps and paperdoll while the setting asks for it and paperdoll_ec.uddp is
    /// loaded; else the gump paperdoll of the chosen client's gumps. Classic always draws the gump paperdoll, and a
    /// single gump is always drawn from the chosen client's gumps. The shader preset has no say.
    #[test]
    fn the_gumps_and_paperdoll_preference_picks_the_3d_paperdoll() {
        let paperdoll = OpenGumpContent::Paperdoll(request(&[]));
        let gump = OpenGumpContent::Gump(0);
        for enhanced_paperdoll in [EnhancedPaperdoll::Frames, EnhancedPaperdoll::Gumps] {
            for frames_loaded in [false, true] {
                let classic = DrawnAs::for_content(&paperdoll, GumpClient::Classic, enhanced_paperdoll, frames_loaded);
                assert_eq!(classic, DrawnAs::Gumps(GumpClient::Classic), "{enhanced_paperdoll:?}, {frames_loaded}");
                for client in GumpClient::ALL {
                    let drawn_as = DrawnAs::for_content(&gump, client, enhanced_paperdoll, frames_loaded);
                    assert_eq!(drawn_as, DrawnAs::Gumps(client), "{client:?}, {enhanced_paperdoll:?}, {frames_loaded}");
                }
            }
        }
        let content = paperdoll;
        let frames = DrawnAs::for_content(&content, GumpClient::Enhanced, EnhancedPaperdoll::Frames, true);
        assert_eq!(frames, DrawnAs::EnhancedFrames);
        let gumps = DrawnAs::Gumps(GumpClient::Enhanced);
        assert_eq!(DrawnAs::for_content(&content, GumpClient::Enhanced, EnhancedPaperdoll::Gumps, true), gumps);
        assert_eq!(DrawnAs::for_content(&content, GumpClient::Enhanced, EnhancedPaperdoll::Frames, false), gumps);
    }

    /// The paperdoll goes up to egui as composed: half-transparent white over the empty canvas is premultiplied, as
    /// bevy_egui blends it, and a transparent texel adds nothing, whatever its colour.
    #[test]
    fn paperdoll_composite_is_premultiplied() {
        const HALF_WHITE: [u8; 4] = [255, 255, 255, 128];
        const PREMULTIPLIED_HALF_WHITE: [u8; 4] = [128, 128, 128, 128];
        const TRANSPARENT_PINK: [u8; 4] = [255, 0, 255, 0];
        let mut canvas = vec![0u8; 8];
        let layer = [HALF_WHITE, TRANSPARENT_PINK].concat();
        alpha_blend_at(&mut canvas, 2, 0, 0, 2, 1, &layer);
        assert_eq!(canvas, [PREMULTIPLIED_HALF_WHITE, [0; 4]].concat());
    }

    const TRANSPARENT_BLACK: [u8; 4] = [0, 0, 0, 0];
    const OPAQUE_BLACK: [u8; 4] = [0, 0, 0, 255];

    fn test_gump(width: u32, height: u32, texels: &[[u8; 4]]) -> udd_assets::gumps::GumpImage {
        udd_assets::gumps::GumpImage::whole(width, height, 1, texels.concat())
    }

    fn test_layer(gump: udd_assets::gumps::GumpImage, hue: Option<LayerHue>) -> DecodedPaperdollLayer {
        DecodedPaperdollLayer { x: 0, y: 0, item: None, gump, hue }
    }

    /// `gump` stored as an atlas page stores it: only the texels of `logical_rect`, as the packer trims it.
    fn trimmed(gump: &udd_assets::gumps::GumpImage, logical_rect: udd_assets::gumps::GumpRect) -> udd_assets::gumps::GumpImage {
        let factor = u32::from(gump.upscale_factor);
        let stored_rect = udd_assets::gumps::GumpRect {
            x: logical_rect.x * factor,
            y: logical_rect.y * factor,
            width: logical_rect.width * factor,
            height: logical_rect.height * factor,
        };
        let stride = gump.physical_width as usize * RGBA_BYTES;
        let stored_rgba = gump
            .stored_rgba
            .chunks_exact(stride)
            .skip(stored_rect.y as usize)
            .take(stored_rect.height as usize)
            .flat_map(|row| &row[stored_rect.x as usize * RGBA_BYTES..(stored_rect.x + stored_rect.width) as usize * RGBA_BYTES])
            .copied()
            .collect();
        udd_assets::gumps::GumpImage { stored_rect, stored_rgba, ..gump.clone() }
    }

    /// Both clients blend the layers by alpha: the packing-time bake left an Enhanced layer's drawn texels opaque and the
    /// rest transparent, so a transparent texel leaves the body showing and an opaque one, black too, covers it.
    #[test]
    fn baked_layers_blend_by_alpha_in_both_clients() {
        const BODY: [u8; 4] = [90, 60, 40, 255];
        const ITEM: [u8; 4] = [30, 120, 200, 255];
        let layers = || {
            vec![
                test_layer(test_gump(4, 1, &[TRANSPARENT_BLACK, BODY, BODY, BODY]), None),
                test_layer(test_gump(4, 1, &[OPAQUE_BLACK, TRANSPARENT_BLACK, ITEM, OPAQUE_BLACK]), None),
            ]
        };
        for client in [GumpClient::Enhanced, GumpClient::Classic] {
            let composed = compose_decoded_layers(client, 4, 1, layers());
            assert_eq!(composed.stored_rgba, [OPAQUE_BLACK, BODY, ITEM, OPAQUE_BLACK].concat(), "{client:?}");
        }
    }

    /// A trimmed layer goes back at its offset in its canvas: composing trimmed layers draws what their whole canvases
    /// draw, and the canvas keeps the size the whole layers give it. Here a 2x upscaled item, trimmed to logical 1,1..3,2
    /// of its 4x3 canvas, over a 1x body trimmed to its middle texel.
    #[test]
    fn trimmed_layers_compose_at_their_offsets() {
        const BODY: [u8; 4] = [90, 60, 40, 255];
        const ITEM: [u8; 4] = [30, 120, 200, 255];
        const SOFT_ITEM: [u8; 4] = [200, 120, 30, 128];
        use udd_assets::gumps::GumpRect;
        let body = test_gump(3, 3, &[
            TRANSPARENT_BLACK, TRANSPARENT_BLACK, TRANSPARENT_BLACK,
            TRANSPARENT_BLACK, BODY, TRANSPARENT_BLACK,
            TRANSPARENT_BLACK, TRANSPARENT_BLACK, TRANSPARENT_BLACK,
        ]);
        const ITEM_FACTOR: u16 = 2;
        let (item_width, item_height) = (4 * u32::from(ITEM_FACTOR), 3 * u32::from(ITEM_FACTOR));
        let mut item_texels = vec![TRANSPARENT_BLACK; (item_width * item_height) as usize];
        for (x, y, texel) in [(2, 2, ITEM), (5, 3, SOFT_ITEM), (3, 2, ITEM)] {
            item_texels[y * item_width as usize + x] = texel;
        }
        let item = udd_assets::gumps::GumpImage::whole(item_width, item_height, ITEM_FACTOR, item_texels.concat());
        let whole = || vec![test_layer(body.clone(), None), test_layer(item.clone(), None)];
        let parts = || {
            vec![
                test_layer(trimmed(&body, GumpRect { x: 1, y: 1, width: 1, height: 1 }), None),
                test_layer(trimmed(&item, GumpRect { x: 1, y: 1, width: 2, height: 1 }), None),
            ]
        };

        for client in [GumpClient::Enhanced, GumpClient::Classic] {
            let expected = compose_decoded_layers(client, 2, 2, whole());
            let composed = compose_decoded_layers(client, 2, 2, parts());
            assert_eq!((composed.logical_width, composed.logical_height), (4, 3), "{client:?}");
            assert_eq!(composed.upscale_factor, ITEM_FACTOR);
            assert_eq!(composed, expected, "{client:?}");
            let texel = |x: usize, y: usize| &composed.stored_rgba[(y * item_width as usize + x) * RGBA_BYTES..][..RGBA_BYTES];
            assert_eq!(texel(2, 2), ITEM, "{client:?}");
            assert_eq!(texel(2, 3), BODY, "the body under the item's clear texel, {client:?}");
        }
    }

    /// The paperdoll menu picks on the composed image: each worn item's texels where the compose draws them, a
    /// trimmed and upscaled one at its offset and scale too; the body is no item.
    #[test]
    fn the_gump_paperdoll_picks_the_item_drawn_on_top() {
        use crate::ui::dialogs::paperdoll_menu::PaperdollDrawn;
        use udd_assets::gumps::GumpRect;
        const BODY: [u8; 4] = [90, 60, 40, 255];
        const SHIRT_TEXEL: [u8; 4] = [30, 120, 200, 255];
        const ROBE_TEXEL: [u8; 4] = [200, 120, 30, 255];
        const SHIRT: (usize, u32) = (5, 0x1517);
        const ROBE: (usize, u32) = (22, 0x1F03);
        const ROBE_FACTOR: u16 = 2;
        let body = test_gump(3, 1, &[BODY; 3]);
        let shirt = test_gump(3, 1, &[TRANSPARENT_BLACK, SHIRT_TEXEL, SHIRT_TEXEL]);
        // The robe's logical texel 2, 2x upscaled, trimmed to it.
        let robe_width = 3 * u32::from(ROBE_FACTOR);
        let mut robe_texels = vec![TRANSPARENT_BLACK; (robe_width * u32::from(ROBE_FACTOR)) as usize];
        for row in 0..usize::from(ROBE_FACTOR) {
            robe_texels[row * robe_width as usize + 4..][..2].copy_from_slice(&[ROBE_TEXEL; 2]);
        }
        let robe_height = u32::from(ROBE_FACTOR);
        let robe = udd_assets::gumps::GumpImage::whole(robe_width, robe_height, ROBE_FACTOR, robe_texels.concat());
        let robe = trimmed(&robe, GumpRect { x: 2, y: 0, width: 1, height: 1 });
        let layers = vec![
            test_layer(body, None),
            DecodedPaperdollLayer { item: Some(SHIRT), ..test_layer(shirt, None) },
            DecodedPaperdollLayer { item: Some(ROBE), ..test_layer(robe, None) },
        ];
        let (gump, picks) = compose_decoded_layers_picked(GumpClient::Classic, 3, 1, layers);
        assert_eq!((gump.physical_width, gump.physical_height), (6, 2));
        let (width, height) = (gump.physical_width, gump.physical_height);
        let drawn = PaperdollDrawn { width, height, layers: picks, ..Default::default() };
        let at = |x: f32| drawn.item_at(x / 3.0, 0.5);
        assert_eq!([at(0.5), at(1.5), at(2.5)], [None, Some(SHIRT), Some(ROBE)]);
    }

    /// Enhanced draws no 256x256 gump, which then neither covers nor grows the canvas; Classic draws it.
    #[test]
    fn enhanced_compose_skips_256x256_gumps() {
        const RED: [u8; 4] = [200, 0, 0, 255];
        const WHITE: [u8; 4] = [255, 255, 255, 255];
        const SIZE: u32 = ENHANCED_SKIPPED_GUMP_SIZE;
        let small = || test_gump(2, 1, &[TRANSPARENT_BLACK, RED]);
        let square = || {
            let mut texels = vec![WHITE; (SIZE * SIZE) as usize];
            texels[0] = TRANSPARENT_BLACK;
            test_gump(SIZE, SIZE, &texels)
        };
        let layers = || vec![test_layer(small(), None), test_layer(square(), None)];

        let enhanced = compose_decoded_layers(GumpClient::Enhanced, 2, 1, layers());
        assert_eq!((enhanced.logical_width, enhanced.logical_height), (2, 1));
        assert_eq!(enhanced.stored_rgba, [TRANSPARENT_BLACK, RED].concat());

        let classic = compose_decoded_layers(GumpClient::Classic, 2, 1, layers());
        assert_eq!((classic.logical_width, classic.logical_height), (SIZE, SIZE));
        assert_eq!(classic.stored_rgba[4..8], WHITE);

        let wide = test_gump(SIZE, 1, &vec![WHITE; SIZE as usize]);
        let drawn = compose_decoded_layers(GumpClient::Enhanced, 2, 1, vec![test_layer(wide, None)]);
        assert_eq!((drawn.logical_width, drawn.logical_height), (SIZE, 1));
    }

    /// Both clients hue by the red byte, and a partial hue only exact greys; a transparent texel stays as it is, the
    /// bake having left every texel the Enhanced client draws opaque.
    #[test]
    fn hue_follows_the_red_byte_on_exact_greys() {
        const GREY_TRANSPARENT: [u8; 4] = [100, 100, 100, 0];
        const GREY: [u8; 4] = [100, 100, 100, 255];
        const NOT_GREY: [u8; 4] = [100, 101, 100, 255];
        let table: HueTable = std::array::from_fn(|red| [red as u8, 1, u8::MAX - red as u8, u8::MAX]);
        let hued = [100, 1, 155, 255];
        let layer = [TRANSPARENT_BLACK, GREY_TRANSPARENT, GREY, NOT_GREY].concat();
        for client in [GumpClient::Enhanced, GumpClient::Classic] {
            for (partial, expected) in [(true, NOT_GREY), (false, hued)] {
                let mut pixels = layer.clone();
                apply_hue(&mut pixels, &LayerHue { table, partial }, client);
                assert_eq!(
                    pixels,
                    [TRANSPARENT_BLACK, GREY_TRANSPARENT, hued, expected].concat(),
                    "{client:?}, partial {partial}"
                );
            }
        }
    }

    /// The Enhanced client blends a hue entry whose alpha is below 255 over the canvas; Classic writes its colour.
    #[test]
    fn enhanced_hue_entry_alpha_blends_over_the_canvas() {
        const BODY: [u8; 4] = [0, 0, 200, 255];
        const GREY: [u8; 4] = [100, 100, 100, 255];
        const HALF: u8 = 128;
        let table: HueTable = std::array::from_fn(|_| [200, 0, 0, HALF]);
        let layers = || {
            vec![
                test_layer(test_gump(1, 1, &[BODY]), None),
                test_layer(test_gump(1, 1, &[GREY]), Some(LayerHue { table, partial: true })),
            ]
        };
        let enhanced = compose_decoded_layers(GumpClient::Enhanced, 1, 1, layers());
        assert_eq!(enhanced.stored_rgba, [100, 0, 99, 255]);
        let classic = compose_decoded_layers(GumpClient::Classic, 1, 1, layers());
        assert_eq!(classic.stored_rgba, [200, 0, 0, 255]);
    }

    /// Each mip level averages 2x2 texels of the one above, down to 1x1; an odd edge's last column is left out.
    #[test]
    fn gump_images_carry_their_mip_levels() {
        const WHITE: [u8; 4] = [255, 255, 255, 255];
        const RED: [u8; 4] = [255, 0, 0, 255];
        let level0 = [WHITE, TRANSPARENT_BLACK, RED, WHITE, TRANSPARENT_BLACK, RED].concat();
        let (data, levels) = with_mip_levels(3, 2, &level0);
        assert_eq!(levels, 2);
        assert_eq!(data, [level0, vec![128, 128, 128, 128]].concat());

        let (data, levels) = with_mip_levels(4, 4, &WHITE.repeat(16));
        assert_eq!(levels, 3);
        assert_eq!(data, WHITE.repeat(16 + 4 + 1));
        let image = image_from_gump(&test_gump(4, 4, &[WHITE; 16]));
        assert_eq!(image.texture_descriptor.mip_level_count, 3);
    }
}

impl PaperdollProfilesRes {
    /// The user's copy of the profiles when it exists and reads (`settings::runtime_specs`), else the bundled profiles,
    /// which are required: a missing or invalid file stops the app.
    fn load() -> Self {
        let loaded = SpecFiles::of(PAPERDOLL_SPECS_FOLDER, PAPERDOLL_PROFILES_FILE_NAME)
            .load(Self::load_from_str)
            .unwrap_or_else(|error| crate::settings::exit_on_startup_config_error(&error));
        loaded.report("the paperdoll profiles");
        loaded.value
    }

    /// The profiles of `content`, decoded as the uocf editor decodes them (`uocf::classic::paperdoll_profiles`).
    fn load_from_str(source_name: &str, content: &str) -> color_eyre::eyre::Result<Self> {
        Ok(Self { profiles: decode_paperdoll_profiles(source_name, content)? })
    }

    fn profile(&self, id: &str) -> Option<&PaperdollProfile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    fn default_profile(&self) -> &PaperdollProfile {
        &self.profiles[0]
    }
}

pub struct GumpDialogPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(GumpDialogPlugin);

impl Plugin for GumpDialogPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.insert_resource(PaperdollProfilesRes::load())
            .init_resource::<PaperdollOrderRes>()
            .init_resource::<PaperdollOverridesFilesRes>()
            .init_resource::<GumpDialogState>()
            .add_observer(sys_gump_toggle)
            .add_observer(sys_gump_close)
            .add_systems(Startup, sys_load_paperdoll_order)
            .add_systems(
                EguiPrimaryContextPass,
                sys_render_gump_dialog.run_if(in_state(AppState::InGame)),
            );
    }
}

/// The wearable rules and paperdoll overrides: the user's copy of each when it exists and reads
/// (`settings::runtime_specs`), else the bundled file, which is required: a missing or invalid one stops the app. The
/// paperdoll windows write the user's copy of the overrides (`paperdoll_menu`); a copy that does not read leaves the
/// bundled file in force, with a warning, and the windows write nothing to it until it is fixed. A copy of the
/// overrides the windows wrote in `cache/settings/` before moves to its place first.
fn sys_load_paperdoll_order(
    mut order_res: ResMut<PaperdollOrderRes>,
    mut files_res: ResMut<PaperdollOverridesFilesRes>,
) {
    let rules_files = SpecFiles::of(PAPERDOLL_SPECS_FOLDER, WEARABLE_RULES_FILE_NAME);
    let overrides_files = SpecFiles::of(PAPERDOLL_SPECS_FOLDER, PAPERDOLL_OVERRIDES_FILE_NAME);
    overrides_files.adopt_old_copy(&old_user_overrides_path());
    let order = rules_files
        .load(decode_wearable_rules)
        .and_then(|rules| Ok((rules, overrides_files.load(PaperdollOverrides::decode)?)));
    match order {
        Ok((rules, overrides)) => {
            rules.report("the paperdoll wearable rules");
            let user_error = overrides.report("the paperdoll overrides");
            order_res.0 = PaperdollOrder { rules: rules.value, overrides: overrides.value };
            *files_res = PaperdollOverridesFilesRes { files: overrides_files, user_error };
        }
        Err(error) => crate::settings::exit_on_startup_config_error(&error),
    }
}

/// Where the paperdoll windows wrote the user's `PaperdollOverrides.kdl` before the runtime specs had user copies.
fn old_user_overrides_path() -> std::path::PathBuf {
    paths::valid_cache_dir().join(OLD_USER_OVERRIDES_DIR).join(PAPERDOLL_OVERRIDES_FILE_NAME)
}

/// `WearableRules::decode`, its errors naming the file read.
fn decode_wearable_rules(source_name: &str, text: &str) -> color_eyre::eyre::Result<WearableRules> {
    use color_eyre::eyre::WrapErr;
    WearableRules::decode(text).wrap_err_with(|| source_name.to_string())
}

fn sys_gump_toggle(
    _trigger: On<ActionToggleGumpDialog>,
    settings: Res<crate::settings::Settings>,
    mut state: ResMut<GumpDialogState>,
) {
    log_system_add_one_shot::<GumpDialogPlugin>("Observer", "ActionToggleGumpDialog", fname!());
    if !settings.runtime_assets.load_gumps {
        ingame_sysmessage_logger::error(
            "Gump art is disabled. Set runtime_assets.load_gumps=true and restart to use gumps."
                .to_string(),
        );
        state.open = false;
        return;
    }

    state.open = !state.open;
}

fn sys_gump_close(
    _trigger: On<ActionCloseActiveDialog>,
    mut state: ResMut<GumpDialogState>,
) {
    log_system_add_one_shot::<GumpDialogPlugin>("Observer", "ActionCloseActiveDialog", fname!());
    state.open = false;
}

fn sys_render_gump_dialog(
    mut state: ResMut<GumpDialogState>,
    mut egui_contexts: EguiContexts,
    egui_ui_camera: Res<UiCameraResource>,
    gump_map: Option<Res<GumpMapRes>>,
    tilemeta: Option<Res<TileMetaPackageRes>>,
    hues_package: Option<Res<HuesPackageRes>>,
    paperdoll_ec: Option<Res<PaperdollEcPackageRes>>,
    paperdoll_profiles: Res<PaperdollProfilesRes>,
    mut paperdoll_order: ResMut<PaperdollOrderRes>,
    mut overrides_files: ResMut<PaperdollOverridesFilesRes>,
    mut settings: ResMut<Settings>,
    mut images: ResMut<Assets<Image>>,
) {
    if !state.open && state.open_gumps.is_empty() {
        return;
    }

    // The "Gumps and paperdoll" preference, never the shader preset; a change redraws the open windows below.
    let client = settings.graphics.gumps_and_paperdoll;
    let sources = GumpSources {
        gump_map: gump_map.as_deref(),
        tilemeta: tilemeta.as_deref(),
        hues_package: hues_package.as_deref(),
        paperdoll_ec: paperdoll_ec.as_deref(),
        order: &paperdoll_order.0,
    };
    redraw_open_gumps(&mut state, client, settings.app.window.enhanced_paperdoll, &sources, &mut images);
    // How the paperdoll menu names an item: its tiledata name, else its id alone.
    let item_name = |item_id: u32| {
        let tile = tilemeta.as_deref()?.0.item_tile(item_id)?;
        Some(tile.name_ascii().trim().to_string()).filter(|name| !name.is_empty())
    };

    let mut closed_images = Vec::new();
    let mut chosen_rule: Option<ChosenRule> = None;
    let mut gump_background = settings.app.window.gump_background;
    let mut enhanced_paperdoll = settings.app.window.enhanced_paperdoll;
    let open_request = {
        let Some(ctx) =
            dialogs::get_egui_context_ready_mut(&mut egui_contexts, &egui_ui_camera) else {
            return;
        };

        let open_request = if state.open {
            render_open_gump_dialog(ctx, &mut state, &paperdoll_profiles, &mut gump_background, &mut enhanced_paperdoll)
        } else {
            None
        };

        let open_gump_count = state.open_gumps.len();
        for open_gump in state.open_gumps.iter_mut() {
            let mut open = true;
            let mut right_clicked = false;
            egui::Window::new(open_gump.title.as_str())
                .id(open_gump.window_id)
                .default_pos([
                    120.0 + (open_gump_count as f32 * 12.0),
                    120.0 + (open_gump_count as f32 * 12.0),
                ])
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    if let Some(error) = &open_gump.error {
                        ui.label(error.as_str());
                        return;
                    }
                    let image = gump_background.under(egui::Image::new((open_gump.texture_id, open_gump.size)));
                    let Some(drawn) = &open_gump.paperdoll else {
                        let response = ui.add(image);
                        if response.secondary_clicked() {
                            right_clicked = true;
                        }
                        return;
                    };
                    // A paperdoll: a right-click opens its menu for the item under the pointer, inside this window.
                    let response = ui.add(image.sense(egui::Sense::click()));
                    if response.secondary_clicked() {
                        let rect = response.rect;
                        open_gump.menu = response.interact_pointer_pos().map(|pointer| {
                            let u = (pointer.x - rect.min.x) / rect.width();
                            let v = (pointer.y - rect.min.y) / rect.height();
                            drawn.menu_at(u, v, item_name)
                        });
                    }
                    response.context_menu(|ui| {
                        let Some(menu) = &open_gump.menu else {
                            return;
                        };
                        let notice = overrides_files.user_error.as_deref();
                        match menu_ui(ui, menu, &sources.order.overrides, notice) {
                            Some(MenuAction::Choose(chosen)) => chosen_rule = Some(chosen),
                            Some(MenuAction::CloseWindow) => right_clicked = true,
                            None => {}
                        }
                    });
                });

            if !open || right_clicked {
                closed_images.push(open_gump.image.id());
            }
        }

        open_request
    };
    // Written only when picked: other systems watch the settings for changes.
    if gump_background != settings.app.window.gump_background {
        settings.app.window.gump_background = gump_background;
    }
    if enhanced_paperdoll != settings.app.window.enhanced_paperdoll {
        settings.app.window.enhanced_paperdoll = enhanced_paperdoll;
    }

    state.open_gumps.retain(|open_gump| {
        let close = closed_images.contains(&open_gump.image.id());
        if close {
            images.remove(open_gump.image.id());
        }
        !close
    });

    for image_id in closed_images {
        egui_contexts.remove_image(image_id);
    }

    match open_request {
        Some(GumpOpenRequest::GumpById) => open_gump_by_id(
            &mut state,
            client,
            &sources,
            &mut images,
            &mut egui_contexts,
        ),
        Some(GumpOpenRequest::Paperdoll) => open_paperdoll(
            &mut state,
            client,
            enhanced_paperdoll,
            &sources,
            &paperdoll_profiles,
            &mut images,
            &mut egui_contexts,
        ),
        None => {}
    }

    // A choice in a paperdoll menu: into the user's copy of the overrides, then every paperdoll is drawn again.
    if let Some(chosen) = chosen_rule {
        let files = overrides_files.files.clone();
        let user = &files.user;
        match write_choice(&files, &chosen.edit()) {
            Ok(overrides) => {
                paperdoll_order.0.overrides = overrides;
                overrides_files.user_error = None;
                state.paperdolls_stale = true;
                console_logger::one(
                    LogSev::Info,
                    LogAbout::Settings,
                    &format!("Paperdoll overrides: {}, written to {}.", chosen.describe(), user.display()),
                );
                ingame_sysmessage_logger::normal(format!("{}.", chosen.describe()));
            }
            Err(error) => {
                let message = format!("The paperdoll choice was not written: {error:#}");
                log::error!("{message}");
                ingame_sysmessage_logger::error(message);
            }
        }
    }
}

/// What drawing a gump or paperdoll window reads.
struct GumpSources<'a> {
    gump_map: Option<&'a GumpMapRes>,
    tilemeta: Option<&'a TileMetaPackageRes>,
    hues_package: Option<&'a HuesPackageRes>,
    paperdoll_ec: Option<&'a PaperdollEcPackageRes>,
    order: &'a PaperdollOrder,
}

impl<'a> GumpSources<'a> {
    fn gump_map(&self) -> color_eyre::eyre::Result<&'a GumpMapRes> {
        self.gump_map.ok_or_else(|| color_eyre::eyre::eyre!("No gump source is loaded."))
    }

    fn tilemeta(&self) -> color_eyre::eyre::Result<&'a TileMetaPackageRes> {
        self.tilemeta.ok_or_else(|| color_eyre::eyre::eyre!("Tile metadata is not loaded."))
    }
}

/// After a "Gumps and paperdoll" or Enhanced paperdoll change, every open window that is drawn otherwise is redrawn from
/// what the new choice reads, into its own image (the egui texture id stays valid). No image is cached by gump id, so none can keep the
/// other package's pixels. After the paperdoll overrides change, every open paperdoll is redrawn.
fn redraw_open_gumps(
    state: &mut GumpDialogState,
    client: GumpClient,
    enhanced_paperdoll: EnhancedPaperdoll,
    sources: &GumpSources,
    images: &mut Assets<Image>,
) {
    let GumpDialogState { open_gumps, enhanced_paperdoll_misses_logged, paperdolls_stale, .. } = state;
    let paperdolls_stale = std::mem::take(paperdolls_stale);
    for open_gump in open_gumps.iter_mut() {
        let drawn_as =
            DrawnAs::for_content(&open_gump.content, client, enhanced_paperdoll, sources.paperdoll_ec.is_some());
        let stale = paperdolls_stale && matches!(open_gump.content, OpenGumpContent::Paperdoll(_));
        if drawn_as == open_gump.drawn_as && !stale {
            continue;
        }
        open_gump.drawn_as = drawn_as;
        open_gump.paperdoll = None;
        open_gump.error =
            match draw_open_gump_content(&open_gump.content, drawn_as, sources, enhanced_paperdoll_misses_logged) {
                Ok(drawn) => {
                    open_gump.size = drawn.size;
                    open_gump.paperdoll = drawn.paperdoll;
                    images
                        .insert(open_gump.image.id(), drawn.image)
                        .err()
                        .map(|error| format!("Could not replace the gump image: {error}"))
                }
                Err(error) => Some(format!("No image with these gumps and paperdoll: {error}")),
            };
    }
}

/// An open window's image and its size in the window, in points; for a paperdoll, what it draws.
struct DrawnImage {
    image: Image,
    size: egui::Vec2,
    paperdoll: Option<PaperdollDrawn>,
}

/// Decodes a single gump, or composes a paperdoll, as `drawn_as` says, whole and premultiplied as egui blends it.
/// `logged_misses` holds the worn items whose missing 3D frame has been logged.
fn draw_open_gump_content(
    content: &OpenGumpContent,
    drawn_as: DrawnAs,
    sources: &GumpSources,
    logged_misses: &mut HashSet<u32>,
) -> color_eyre::eyre::Result<DrawnImage> {
    let client = match drawn_as {
        DrawnAs::Gumps(client) => client,
        DrawnAs::EnhancedFrames => GumpClient::Enhanced,
    };
    let gump = match content {
        OpenGumpContent::Gump(id) => {
            // A paperdoll gump is stored trimmed to its drawn texels: shown on its own, it gets its whole canvas back,
            // transparent around them.
            let mut gump = sources.gump_map()?.decode_gump(client, *id, &mut Vec::new())?.into_whole();
            // bevy_egui blends user textures as premultiplied colour (`BlendState::PREMULTIPLIED_ALPHA_BLENDING`, and its
            // shader doesn't multiply by alpha), so the gump's straight colour goes up premultiplied: a transparent texel then
            // adds nothing, whatever colour it keeps, as in the clients.
            udd_assets::premultiplied::premultiply_rgba8888(&mut gump.stored_rgba);
            gump
        }
        // The 3D paperdoll: the profile's body and the items, on the canvas every Enhanced paperdoll shares, shown at the
        // client window's scale. Premultiplied already, as the gump paperdoll.
        OpenGumpContent::Paperdoll(request) if drawn_as == DrawnAs::EnhancedFrames => {
            let package = sources
                .paperdoll_ec
                .ok_or_else(|| color_eyre::eyre::eyre!("paperdoll_ec.uddp is not loaded."))?;
            let tilemeta = &sources.tilemeta()?.0;
            let drawing = paperdoll_drawing(
                &package.0,
                tilemeta,
                sources.hues_package.map(|hues| hues.0.as_ref()),
                sources.order,
                request.profile.body,
                request.body_hue,
                &request.items,
                logged_misses,
            )?;
            let canvas = PaperdollCanvas::for_sets(package.0.sets());
            let (width, height) = canvas.display_size();
            return Ok(DrawnImage {
                image: canvas.image(&canvas.compose(&drawing.frames)),
                size: egui::vec2(width, height),
                paperdoll: Some(drawing.drawn(&canvas)),
            });
        }
        // Premultiplied already, as bevy_egui blends it: `alpha_blend_at` composes the layers over a transparent canvas.
        OpenGumpContent::Paperdoll(request) => {
            let tilemeta = &sources.tilemeta()?.0;
            let stored = StoredDressDecisions::new(
                sources.paperdoll_ec.map(|package| package.0.as_ref()),
                tilemeta.item_definitions(),
                request.profile.body,
            );
            let gump_map = sources.gump_map()?;
            let has_classic_gump = |gump_id: u32| gump_map.has_gump(GumpClient::Classic, gump_id);
            let (layers, taken) = gump_paperdoll_layers_taking_off(
                request,
                client,
                |item_id| tilemeta.item_tile(item_id).copied(),
                tilemeta.item_definitions(),
                ClassicGumpSources { tables: tilemeta.classic_paperdoll(), has_gump: &has_classic_gump },
                sources.order,
                &stored,
            )?;
            let (gump, picks) =
                compose_paperdoll_picked(sources.gump_map()?, client, sources.hues_package, &request.profile, &layers)?;
            let drawn = PaperdollDrawn {
                width: gump.physical_width,
                height: gump.physical_height,
                layers: picks,
                drawn: layers.iter().filter_map(|layer| layer.item).collect(),
                taken,
                body_frame: stored.body_frame,
            };
            let image = image_from_gump(&gump);
            return Ok(DrawnImage { size: logical_window_size(&gump), image, paperdoll: Some(drawn) });
        }
    };
    Ok(DrawnImage { size: logical_window_size(&gump), image: image_from_gump(&gump), paperdoll: None })
}

/// The image of a drawn gump or paperdoll (`draw_open_gump_content`). The window shows it at its logical size, so an
/// upscaled gump is shrunk: it is sampled linearly through mip levels when shrunk, and nearest when a texel covers more
/// than a pixel, which keeps 1x gumps sharp at 100% and above.
fn image_from_gump(gump: &udd_assets::gumps::GumpImage) -> Image {
    let canvas = gump.canvas_rgba();
    if gump.physical_width == 0 || gump.physical_height == 0 {
        let mut image = crate::util_lib::image::image_from_rgba8(gump.physical_width, gump.physical_height, &canvas);
        image.sampler = bevy::image::ImageSampler::nearest();
        return image;
    }
    let (data, mip_level_count) = with_mip_levels(gump.physical_width, gump.physical_height, &canvas);
    let mut image = Image::new_uninit(
        bevy::render::render_resource::Extent3d {
            width: gump.physical_width,
            height: gump.physical_height,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = mip_level_count;
    image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
        mag_filter: bevy::image::ImageFilterMode::Nearest,
        min_filter: bevy::image::ImageFilterMode::Linear,
        mipmap_filter: bevy::image::ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// A premultiplied RGBA8 image followed by its mip levels down to 1x1, and how many levels that makes. Each level
/// averages 2x2 texels of the one above; an odd edge's last row or column is left out, as GPUs halve sizes.
fn with_mip_levels(width: u32, height: u32, rgba: &[u8]) -> (Vec<u8>, u32) {
    let mut data = rgba.to_vec();
    let mut level_count = 1;
    let (mut level_width, mut level_height) = (width as usize, height as usize);
    let mut level_start = 0;
    while level_width > 1 || level_height > 1 {
        let (next_width, next_height) = ((level_width / 2).max(1), (level_height / 2).max(1));
        let mut next = Vec::with_capacity(next_width * next_height * RGBA_BYTES);
        let level = &data[level_start..level_start + level_width * level_height * RGBA_BYTES];
        for y in 0..next_height {
            let rows = [(2 * y).min(level_height - 1), (2 * y + 1).min(level_height - 1)];
            for x in 0..next_width {
                let columns = [(2 * x).min(level_width - 1), (2 * x + 1).min(level_width - 1)];
                for channel in 0..RGBA_BYTES {
                    let sum: u16 = rows
                        .iter()
                        .flat_map(|&row| columns.iter().map(move |&column| (row, column)))
                        .map(|(row, column)| u16::from(level[(row * level_width + column) * RGBA_BYTES + channel]))
                        .sum();
                    next.push(((sum + MIP_BOX_TEXELS / 2) / MIP_BOX_TEXELS) as u8);
                }
            }
        }
        level_start = data.len();
        data.extend_from_slice(&next);
        (level_width, level_height) = (next_width, next_height);
        level_count += 1;
    }
    (data, level_count)
}

/// A gump window shows its image at the logical size.
fn logical_window_size(gump: &udd_assets::gumps::GumpImage) -> egui::Vec2 {
    egui::vec2(gump.logical_width as f32, gump.logical_height as f32)
}

/// Draws `content` as `drawn_as` says and opens a window showing it.
fn open_gump_window(
    state: &mut GumpDialogState,
    title: String,
    content: OpenGumpContent,
    drawn_as: DrawnAs,
    sources: &GumpSources,
    images: &mut Assets<Image>,
    egui_contexts: &mut EguiContexts,
) -> color_eyre::eyre::Result<()> {
    let drawn = draw_open_gump_content(&content, drawn_as, sources, &mut state.enhanced_paperdoll_misses_logged)?;
    let image = images.add(drawn.image);
    let texture_id = egui_contexts.add_image(EguiTextureHandle::Strong(image.clone()));
    let window_id = state.next_window_id();
    state.open_gumps.push(OpenGump {
        title,
        window_id,
        size: drawn.size,
        image,
        texture_id,
        content,
        drawn_as,
        error: None,
        paperdoll: drawn.paperdoll,
        menu: None,
    });
    Ok(())
}

/// Hover texts of the Enhanced paperdoll choice.
const ENHANCED_PAPERDOLL_FRAMES_HOVER: &str = "With Enhanced gumps and paperdoll (Preferences), the paperdoll is the \
    Enhanced client's 3D one, from paperdoll_ec.uddp (the gump one without that package).";
const ENHANCED_PAPERDOLL_GUMPS_HOVER: &str = "With Enhanced gumps and paperdoll (Preferences), the paperdoll is the \
    old-style one of gumps, from gumps_ec.uddp.";
const BODY_GUMP_HOVER: &str = "The body gump of the gump paperdoll. The 3D paperdoll draws the profile's body.";

/// The egui id of Open Gump's ID field.
const GUMP_ID_FIELD: &str = "open gump id";
/// What the egui id of each gump window is made of, with the window's number.
const GUMP_WINDOW_ID_SALT: &str = "gump window";

fn render_open_gump_dialog(
    ctx: &mut egui::Context,
    state: &mut GumpDialogState,
    paperdoll_profiles: &PaperdollProfilesRes,
    gump_background: &mut ImageBackground,
    enhanced_paperdoll: &mut EnhancedPaperdoll,
) -> Option<GumpOpenRequest> {
    let mut window_open = state.open;
    let mut open_request = None;
    egui::Window::new("Open Gump")
        .default_pos([400.0, 240.0])
        .default_size([300.0, 260.0])
        .collapsible(false)
        .open(&mut window_open)
        .show(ctx, |ui| {
            let id_field = ui
                .horizontal(|ui| {
                    ui.label("ID:");
                    ui.add(egui::TextEdit::singleline(&mut state.id).id(egui::Id::new(GUMP_ID_FIELD)))
                })
                .inner;

            // Enter opens the gump from the ID field alone, not from the paperdoll's fields.
            let entered = id_field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if ui.button("Open").clicked() || entered {
                open_request = Some(GumpOpenRequest::GumpById);
            }

            ui.separator();
            // Behind the image of every gump and paperdoll window.
            ui.horizontal_wrapped(|ui| {
                let window_fill = ui.visuals().window_fill;
                image_background_control(ui, gump_background, window_fill);
            });

            ui.separator();
            ui.checkbox(&mut state.paperdoll_open, "Paperdoll");
            if state.paperdoll_open {
                // Kept in the user settings; Classic gumps and paperdoll always draw the gump paperdoll.
                ui.horizontal(|ui| {
                    ui.label("Enhanced paperdoll:");
                    ui.radio_value(enhanced_paperdoll, EnhancedPaperdoll::Frames, "3D")
                        .on_hover_text(ENHANCED_PAPERDOLL_FRAMES_HOVER);
                    ui.radio_value(enhanced_paperdoll, EnhancedPaperdoll::Gumps, "Gumps")
                        .on_hover_text(ENHANCED_PAPERDOLL_GUMPS_HOVER);
                });
                egui::ComboBox::from_label("Profile")
                    .selected_text(
                        paperdoll_profiles
                            .profile(&state.paperdoll_profile_id)
                            .unwrap_or_else(|| paperdoll_profiles.default_profile())
                            .label
                            .as_str(),
                    )
                    .show_ui(ui, |ui| {
                        for profile in &paperdoll_profiles.profiles {
                            ui.selectable_value(
                                &mut state.paperdoll_profile_id,
                                profile.id.clone(),
                                profile.label.as_str(),
                            );
                        }
                });
                ui.horizontal(|ui| {
                    ui.label("Body gump:").on_hover_text(BODY_GUMP_HOVER);
                    ui.text_edit_singleline(&mut state.paperdoll_body_id);
                    ui.label("Hue:");
                    ui.text_edit_singleline(&mut state.paperdoll_body_hue);
                });

                egui::Grid::new("paperdoll_equipment_grid")
                    .num_columns(3)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Item");
                        ui.label("Hue");
                        ui.end_row();

                        for row in &mut state.paperdoll_equipment {
                            ui.text_edit_singleline(&mut row.item_id);
                            ui.text_edit_singleline(&mut row.hue);
                            ui.end_row();
                        }
                    });

                ui.horizontal(|ui| {
                    if ui.button("Add Row").clicked() {
                        state.paperdoll_equipment.push(PaperdollEquipmentRow::default());
                    }
                    if ui.button("Open Paperdoll").clicked() {
                        open_request = Some(GumpOpenRequest::Paperdoll);
                    }
                });
            }
        });

    state.open = window_open;
    open_request
}

fn open_gump_by_id(
    state: &mut GumpDialogState,
    client: GumpClient,
    sources: &GumpSources,
    images: &mut Assets<Image>,
    egui_contexts: &mut EguiContexts,
) {
    if sources.gump_map.is_none() {
        ingame_sysmessage_logger::error("No gump source is loaded.".to_string());
        return;
    }

    let Ok(id) = state.id.trim().parse::<u32>() else {
        ingame_sysmessage_logger::error(format!("Invalid gump ID: {}", state.id));
        return;
    };

    if let Err(error) = open_gump_window(
        state,
        format!("Gump {id}"),
        OpenGumpContent::Gump(id),
        DrawnAs::Gumps(client),
        sources,
        images,
        egui_contexts,
    ) {
        ingame_sysmessage_logger::error(format!("Could not open gump {id}: {error}"));
    }
}

struct PaperdollLayer {
    gump_id: u32,
    /// The gump drawn when `gump_id` is missing: an Enhanced item's gump at the profile's `fallback_equipment_offset`.
    /// The Classic rule picks its fallbacks itself, so a Classic item has none.
    fallback_gump_id: Option<u32>,
    /// The worn item's layer and id; `None` for the body.
    item: Option<(usize, u32)>,
    hue_id: u16,
    partial_hue: bool,
    x: i32,
    y: i32,
}

/// Opens the paperdoll the dialog describes, drawn as the "Gumps and paperdoll" preference and the Enhanced paperdoll
/// setting say.
fn open_paperdoll(
    state: &mut GumpDialogState,
    client: GumpClient,
    enhanced_paperdoll: EnhancedPaperdoll,
    sources: &GumpSources,
    paperdoll_profiles: &PaperdollProfilesRes,
    images: &mut Assets<Image>,
    egui_contexts: &mut EguiContexts,
) {
    // Only the gump paperdoll draws a body gump: left empty, the 3D paperdoll still opens, with the profile's body.
    let body_gump = if state.paperdoll_body_id.trim().is_empty() {
        None
    } else {
        let Ok(body_gump) = parse_u32_field(&state.paperdoll_body_id) else {
            ingame_sysmessage_logger::error(format!(
                "Invalid paperdoll body gump ID: {}",
                state.paperdoll_body_id
            ));
            return;
        };
        Some(body_gump)
    };
    let body_hue = parse_optional_hue(&state.paperdoll_body_hue);
    let profile = paperdoll_profiles
        .profile(&state.paperdoll_profile_id)
        .unwrap_or_else(|| paperdoll_profiles.default_profile())
        .clone();

    let mut items = Vec::new();
    for row in &state.paperdoll_equipment {
        if row.item_id.trim().is_empty() {
            continue;
        }

        let Ok(item_id) = parse_u32_field(&row.item_id) else {
            ingame_sysmessage_logger::error(format!("Invalid equipment item ID: {}", row.item_id));
            return;
        };
        items.push(PaperdollItem { item_id, hue: parse_optional_hue(&row.hue) });
    }

    let title = format!("Paperdoll ({})", profile.label);
    let content = OpenGumpContent::Paperdoll(PaperdollRequest { profile, body_gump, body_hue, items });
    let drawn_as = DrawnAs::for_content(&content, client, enhanced_paperdoll, sources.paperdoll_ec.is_some());
    if let Err(error) = open_gump_window(state, title, content, drawn_as, sources, images, egui_contexts) {
        ingame_sysmessage_logger::error(format!("Could not compose paperdoll: {error}"));
    }
}

/// What the gump paperdolls take off beneath a dress-layer item: the decisions paperdoll_ec.uddp stores, on the frame
/// the 3D paperdoll draws for the profile's body. The gump art shows the garments' edges past a robe as the 3D frames
/// do, and the decisions measured on the frames take off few garments the gumps show in plain view, 3 of 17,166
/// (docs/agent_notes/ec_paperdoll_robe_override.md). Without the package, none.
#[derive(Clone, Copy)]
struct StoredDressDecisions<'a> {
    decisions: Option<&'a udd_assets::paperdoll_ec::PaperdollEcDressDecisions>,
    /// The number of the body frame the decisions are looked up on; `None` without the package or a frame.
    body_frame: Option<u32>,
    /// The package, the `tileart.uop` records and the profile's body, to tell the garments the packer measured; `None`
    /// in tests, where it measured every garment.
    frames: Option<(&'a udd_assets::PaperdollEcPackage, &'a TileMetaItemDefinitions, u32)>,
}

impl<'a> StoredDressDecisions<'a> {
    fn new(
        package: Option<&'a udd_assets::PaperdollEcPackage>,
        definitions: &'a TileMetaItemDefinitions,
        body: u32,
    ) -> Self {
        let body_frame = package
            .and_then(|package| body_frame(package, &Wearer::new(definitions, body)))
            .map(|(frame, _)| u32::from(frame.entry.frame_number));
        Self {
            decisions: package.map(|package| package.dress_decisions()),
            body_frame,
            frames: package.map(|package| (package, definitions, body)),
        }
    }

    /// No decisions: the client's draw order, under the overrides alone.
    #[cfg(test)]
    fn none() -> Self {
        Self { decisions: None, body_frame: None, frames: None }
    }

    /// The decision stored for the dress-layer item `covering`.
    #[cfg(test)]
    fn decision(&self, covering: u32) -> Option<&'a udd_assets::paperdoll_ec::PaperdollEcDressDecision> {
        self.decisions?.on(covering, self.body_frame?)
    }

    /// Whether the dress-layer item `covering` takes off `garment` (its layer and id) drawn beneath it: a garment the
    /// packer did not measure on the body ([`measured_garment`]) stays.
    fn takes_off(&self, covering: u32, (layer, garment): (usize, u32)) -> bool {
        match (self.decisions, self.body_frame) {
            (Some(decisions), Some(body_frame)) => {
                decisions.takes_off(covering, body_frame, layer, garment)
                    && self.frames.is_none_or(|(package, definitions, body)| {
                        measured_garment(package, definitions, body, garment)
                    })
            }
            _ => false,
        }
    }
}

/// The layers of the gump paperdoll, bottom first: the body gump, then the gump of each worn item in the paperdoll draw
/// order of `WearableRules.kdl` (`WearableRules::paperdoll_order`), which hides some layers under others, without what
/// a robe covers, as on the 3D paperdoll: `order`'s overrides, else `stored`, decide what an item takes off beneath it
/// (`content::paperdoll::taken_off`); a taken-off item counts as not worn and the order is taken again. Classic gumps
/// find an item's layer in tiledata; Enhanced gumps, as the 3D paperdoll does, in the item's `tileart.uop`
/// record first. The overrides of the draw order follow the race of the profile's body.
/// An item's gump: Classic gumps follow the Classic client's rule (`uocf::classic::paperdoll_gump`: the tiledata anim,
/// or tileart's appearance, `Equipconv.def`, the female gump, `gump.def`) on the profile's body; Enhanced gumps take
/// the profile's offsets on the Enhanced client's number (`uocf::enhanced::paperdoll_gump`: tileart's second Paperdoll
/// or Appearance property, else the item's own id).
/// `item_tile` gives an item's tiledata record; `definitions` are the `tileart.uop` records of tilemeta.uddp.
#[cfg(test)]
fn gump_paperdoll_layers(
    request: &PaperdollRequest,
    client: GumpClient,
    item_tile: impl Fn(u32) -> Option<TileMetaItemTile>,
    definitions: &TileMetaItemDefinitions,
    classic: ClassicGumpSources,
    order: &PaperdollOrder,
    stored: &StoredDressDecisions,
) -> color_eyre::eyre::Result<Vec<PaperdollLayer>> {
    gump_paperdoll_layers_taking_off(request, client, item_tile, definitions, classic, order, stored)
        .map(|(layers, _)| layers)
}

/// What the Classic rule reads besides tiledata and tileart: tilemeta.uddp's Classic tables, and whether the Classic
/// gumps have a gump.
#[derive(Clone, Copy)]
struct ClassicGumpSources<'a> {
    tables: &'a TileMetaClassicPaperdoll,
    has_gump: &'a dyn Fn(u32) -> bool,
}

/// [`gump_paperdoll_layers`], and every item taken off, in the order taken.
fn gump_paperdoll_layers_taking_off(
    request: &PaperdollRequest,
    client: GumpClient,
    item_tile: impl Fn(u32) -> Option<TileMetaItemTile>,
    definitions: &TileMetaItemDefinitions,
    classic: ClassicGumpSources,
    order: &PaperdollOrder,
    stored: &StoredDressDecisions,
) -> color_eyre::eyre::Result<(Vec<PaperdollLayer>, Vec<TakenOff>)> {
    let PaperdollRequest { profile, body_gump, body_hue, items } = request;
    let body_gump =
        body_gump.ok_or_else(|| color_eyre::eyre::eyre!("The gump paperdoll needs a body gump ID."))?;
    // The clients hue the body's greys only. Enhanced: `UOPaperdoll::BuildImage` 0x0050c790 draws it with partial hue
    // set. Classic: `DrawPaperdollGumpLayers` 0x0051a4a0 draws the bodies of its table with `BlitGumpRowPartialHue`
    // 0x005d8430, and only a body it knows by race alone with full hue; the dialog takes the gump, not the body.
    let mut layers = vec![PaperdollLayer {
        gump_id: body_gump,
        fallback_gump_id: None,
        item: None,
        hue_id: *body_hue,
        partial_hue: true,
        x: profile.body_x,
        y: profile.body_y,
    }];

    let wearer = Wearer::new(definitions, profile.body);
    let classic_body = paperdoll_body(profile.body, wearer.race, wearer.gender != DEFAULT_GENDER);
    let mut worn = [None; LAYER_COUNT];
    let mut worn_layers: [Option<PaperdollLayer>; LAYER_COUNT] = std::array::from_fn(|_| None);
    for item in items {
        let Some(tile) = item_tile(item.item_id) else {
            color_eyre::eyre::bail!("Unknown equipment item ID: {}", item.item_id);
        };
        let (anim, classic_body) = match client {
            GumpClient::Classic => {
                let body = classic_body.ok_or_else(|| {
                    color_eyre::eyre::eyre!("Body {} has no Classic paperdoll body.", profile.body)
                })?;
                (item_anim(definitions, classic.tables, body.body, item.item_id, u32::from(tile.anim_id)), Some(body))
            }
            GumpClient::Enhanced => (legacy_gump_number(definitions, item.item_id), None),
        };
        if anim == 0 {
            color_eyre::eyre::bail!("Equipment item {} has no paperdoll anim_id.", item.item_id);
        }
        // A tiledata layer of 0 is no layer.
        let tiledata_layer = Some(tile.quality).filter(|&layer| layer != 0);
        let layer = match client {
            GumpClient::Classic => tiledata_layer.map(usize::from).filter(|&layer| layer < LAYER_COUNT),
            GumpClient::Enhanced => item_layer(definitions, item.item_id, tiledata_layer),
        }
        .ok_or_else(|| color_eyre::eyre::eyre!("Equipment item {} has no layer.", item.item_id))?;
        if let Some(other) = worn[layer] {
            color_eyre::eyre::bail!(
                "Equipment items {other} and {} are both worn on layer {layer} ({}).",
                item.item_id,
                SLOT_NAMES[layer]
            );
        }
        worn[layer] = Some(item.item_id);
        let (gump_id, fallback_gump_id, hue_id) = match classic_body {
            Some(body) => {
                let (gump_id, hue_id) = item_gump(classic.tables, body, anim, item.hue, classic.has_gump);
                (gump_id, None, hue_id)
            }
            None => {
                let (gump_id, fallback_gump_id) = profile.equipment_gumps(anim);
                (gump_id, fallback_gump_id, item.hue)
            }
        };
        worn_layers[layer] = Some(PaperdollLayer {
            gump_id,
            fallback_gump_id,
            item: Some((layer, item.item_id)),
            hue_id,
            partial_hue: tile.flags & TaeFlag::PartialHue.bits() != 0,
            x: profile.equipment_x,
            y: profile.equipment_y,
        });
    }

    let race = wearer.race;
    let mut taken_in_all = Vec::new();
    loop {
        let drawn_layers = order.rules.paperdoll_order(&worn, race);
        let drawn: Vec<(usize, u32)> =
            drawn_layers.iter().filter_map(|&layer| worn[layer].map(|item_id| (layer, item_id))).collect();
        let taken = taken_off(&drawn, |covering, garment| {
            order.takes_off(covering, garment, stored.body_frame, || stored.takes_off(covering.1, garment))
        });
        if taken.is_empty() {
            layers.extend(drawn_layers.into_iter().filter_map(|layer| worn_layers[layer].take()));
            return Ok((layers, taken_in_all));
        }
        // Each pass leaves out one item at least, so the loop ends.
        for taken in &taken {
            worn[taken.garment.0] = None;
            worn_layers[taken.garment.0] = None;
        }
        taken_in_all.extend(taken);
    }
}

fn parse_u32_field(text: &str) -> Result<u32, std::num::ParseIntError> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16)
    } else {
        text.parse::<u32>()
    }
}

fn parse_optional_hue(text: &str) -> u16 {
    parse_u32_field(text).unwrap_or(0).min(u16::MAX as u32) as u16
}

/// The bytes of an RGBA texel.
const RGBA_BYTES: usize = 4;
/// Its R, G and B bytes, all `UOPaperdoll::DrawGumpLayer` reads of a texel.
const RGB_BYTES: usize = 3;
const ALPHA_BYTE: usize = 3;
/// `UOPaperdoll::BuildImage` (UOSA 0x0050c790) skips a gump of this width and height.
const ENHANCED_SKIPPED_GUMP_SIZE: u32 = 256;
/// A hue table has an entry for each red byte.
const HUE_TABLE_ENTRIES: usize = u8::MAX as usize + 1;
/// The texels a mip level averages from the level above: 2x2.
const MIP_BOX_TEXELS: u16 = 4;

/// Each entry's R, G, B and alpha.
type HueTable = [[u8; RGBA_BYTES]; HUE_TABLE_ENTRIES];

/// The gump a layer draws: its own, else its fallback (a female profile's item falls back to the male gump, as
/// ClassicUO's `GetAnimID` and the Enhanced client's `UOPaperdoll::BuildImage` do), else none. `has_gump` says whether
/// the chosen client's gumps have a gump.
fn layer_gump(layer: &PaperdollLayer, has_gump: impl Fn(u32) -> bool) -> Option<u32> {
    if has_gump(layer.gump_id) {
        return Some(layer.gump_id);
    }
    layer.fallback_gump_id.filter(|&fallback| has_gump(fallback))
}

/// A worn item in a log line: its id and its slot.
fn describe_item((slot, item_id): (usize, u32)) -> String {
    format!("item {item_id} (0x{item_id:04X}) on {}", SLOT_NAMES[slot])
}

/// Each layer's gump comes from the package `client`'s gumps read; the hues follow that client's drawing.
/// A worn item whose gump is missing, and its fallback too, is left out with a log line; the rest are drawn. The body
/// is not left out: a missing body gump, or no source for `client`'s gumps, fails the paperdoll with `decode_gump`'s
/// error.
#[cfg(test)]
fn compose_paperdoll(
    gump_map: &GumpMapRes,
    client: GumpClient,
    hues_package: Option<&HuesPackageRes>,
    profile: &PaperdollProfile,
    layers: &[PaperdollLayer],
) -> color_eyre::eyre::Result<udd_assets::gumps::GumpImage> {
    compose_paperdoll_picked(gump_map, client, hues_package, profile, layers).map(|(gump, _)| gump)
}

/// [`compose_paperdoll`], and the texels each worn item draws, for the paperdoll menu.
fn compose_paperdoll_picked(
    gump_map: &GumpMapRes,
    client: GumpClient,
    hues_package: Option<&HuesPackageRes>,
    profile: &PaperdollProfile,
    layers: &[PaperdollLayer],
) -> color_eyre::eyre::Result<(udd_assets::gumps::GumpImage, Vec<PickLayer>)> {
    let hue_texture_bytes = if layers.iter().any(|layer| layer.hue_id > 0) {
        let package = hues_package
            .ok_or_else(|| color_eyre::eyre::eyre!("hues.uddp is not loaded."))?;
        Some(package.0.texture_bytes())
    } else {
        None
    };
    let mut decoded_layers = Vec::with_capacity(layers.len());
    let mut scratch = Vec::new();

    for layer in layers {
        let gump_id = match layer.item {
            None => layer.gump_id,
            Some(item) => {
                let Some(gump_id) = layer_gump(layer, |gump_id| gump_map.has_gump(client, gump_id)) else {
                    let fallback = layer.fallback_gump_id.map(|fallback| format!(" nor {fallback}")).unwrap_or_default();
                    log::warn!(
                        "Paperdoll: no gump {}{fallback} for {}: that layer is not drawn.",
                        layer.gump_id,
                        describe_item(item)
                    );
                    continue;
                };
                if gump_id != layer.gump_id {
                    log::debug!("Paperdoll: gump {} is missing for {}: drawing {gump_id}.", layer.gump_id, describe_item(item));
                }
                gump_id
            }
        };
        let gump = gump_map.decode_gump(client, gump_id, &mut scratch)?;
        let hue = if layer.hue_id > 0 {
            Some(LayerHue {
                table: hue_table(hues_package, hue_texture_bytes, layer.hue_id)?,
                partial: layer.partial_hue,
            })
        } else {
            None
        };
        decoded_layers.push(DecodedPaperdollLayer { x: layer.x, y: layer.y, item: layer.item, gump, hue });
    }

    Ok(compose_decoded_layers_picked(client, profile.canvas_width, profile.canvas_height, decoded_layers))
}

/// A paperdoll layer's gump with its canvas at a logical position, and the hue it is drawn with.
struct DecodedPaperdollLayer {
    x: i32,
    y: i32,
    /// The worn item's layer and id; `None` for the body.
    item: Option<(usize, u32)>,
    gump: udd_assets::gumps::GumpImage,
    hue: Option<LayerHue>,
}

struct LayerHue {
    table: HueTable,
    partial: bool,
}

/// Composes `layers` in order on a canvas covering at least `canvas_width` x `canvas_height` logical texels, as
/// `client` draws them: each layer's stored texels go at its position plus their offset in its gump's canvas (an atlas
/// gump is stored trimmed to its drawn texels, `udd_assets::gumps::GumpImage`), hued (`apply_hue`) and blended by
/// alpha. Enhanced follows `UOPaperdoll::BuildImage` (UOSA 0x0050c790) and skips a 256x256 gump; the rest of its rule,
/// which texels `UOPaperdoll::DrawGumpLayer` draws, is baked into gumps_ec.uddp's alpha at packing time
/// (`udd_conv::ec_gumps::bake_enhanced_paperdoll_rule`), so both clients blend by alpha. A layer that came from the
/// Classic source, for an id gumps_ec.uddp lacks, draws by its alpha too: its colour 0 is transparent.
#[cfg(test)]
fn compose_decoded_layers(
    client: GumpClient,
    canvas_width: u32,
    canvas_height: u32,
    layers: Vec<DecodedPaperdollLayer>,
) -> udd_assets::gumps::GumpImage {
    compose_decoded_layers_picked(client, canvas_width, canvas_height, layers).0
}

/// [`compose_decoded_layers`], and the texels each worn item draws on the canvas, for the paperdoll menu.
fn compose_decoded_layers_picked(
    client: GumpClient,
    canvas_width: u32,
    canvas_height: u32,
    mut layers: Vec<DecodedPaperdollLayer>,
) -> (udd_assets::gumps::GumpImage, Vec<PickLayer>) {
    if client == GumpClient::Enhanced {
        layers.retain(|layer| {
            layer.gump.logical_width != ENHANCED_SKIPPED_GUMP_SIZE
                || layer.gump.logical_height != ENHANCED_SKIPPED_GUMP_SIZE
        });
    }
    let mut min_x = 0i32;
    let mut min_y = 0i32;
    let mut max_x = canvas_width as i32;
    let mut max_y = canvas_height as i32;
    for layer in &layers {
        min_x = min_x.min(layer.x);
        min_y = min_y.min(layer.y);
        max_x = max_x.max(layer.x + layer.gump.logical_width as i32);
        max_y = max_y.max(layer.y + layer.gump.logical_height as i32);
    }

    let logical_width = (max_x - min_x).max(1) as u32;
    let logical_height = (max_y - min_y).max(1) as u32;
    let output_scale = layers
        .iter()
        .map(|layer| u32::from(layer.gump.upscale_factor.max(1)))
        .max()
        .unwrap_or(1);
    let width = logical_width * output_scale;
    let height = logical_height * output_scale;
    let mut canvas = vec![0u8; width as usize * height as usize * RGBA_BYTES];
    let mut picks = Vec::new();
    for DecodedPaperdollLayer { x, y, item, mut gump, hue } in layers {
        if let Some(hue) = &hue {
            apply_hue(&mut gump.stored_rgba, hue, client);
        }
        let stored = gump.logical_stored_rect();
        let layer_width = stored.width * output_scale;
        let layer_height = stored.height * output_scale;
        let pixels = if gump.stored_rect.width == layer_width && gump.stored_rect.height == layer_height {
            gump.stored_rgba
        } else {
            resize_rgba_nearest(
                gump.stored_rect.width,
                gump.stored_rect.height,
                &gump.stored_rgba,
                layer_width,
                layer_height,
            )
        };
        let dst_x = (x + stored.x as i32 - min_x) * output_scale as i32;
        let dst_y = (y + stored.y as i32 - min_y) * output_scale as i32;
        alpha_blend_at(&mut canvas, width, dst_x, dst_y, layer_width, layer_height, &pixels);
        if let Some(item) = item {
            picks.push(PickLayer::from_rgba(item, dst_x, dst_y, layer_width, layer_height, &pixels));
        }
    }

    let gump = udd_assets::gumps::GumpImage::whole(width, height, output_scale.min(u32::from(u16::MAX)) as u16, canvas);
    (gump, picks)
}

fn resize_rgba_nearest(
    src_width: u32,
    src_height: u32,
    src: &[u8],
    dst_width: u32,
    dst_height: u32,
) -> Vec<u8> {
    if src_width == 0 || src_height == 0 || dst_width == 0 || dst_height == 0 {
        return Vec::new();
    }

    let mut dst = vec![0u8; dst_width as usize * dst_height as usize * 4];
    for y in 0..dst_height {
        let src_y = (y as u64 * src_height as u64 / dst_height as u64) as usize;
        for x in 0..dst_width {
            let src_x = (x as u64 * src_width as u64 / dst_width as u64) as usize;
            let src_i = (src_y * src_width as usize + src_x) * 4;
            let dst_i = (y as usize * dst_width as usize + x as usize) * 4;
            dst[dst_i..dst_i + 4].copy_from_slice(&src[src_i..src_i + 4]);
        }
    }
    dst
}

/// The colour of a hue for each red byte (`apply_hue`): `UOHues::GetHueTable` of the Enhanced client.
fn hue_table(
    hues_package: Option<&HuesPackageRes>,
    hue_texture_bytes: Option<&[u8]>,
    hue_id: u16,
) -> color_eyre::eyre::Result<HueTable> {
    let package = hues_package
        .ok_or_else(|| color_eyre::eyre::eyre!("hues.uddp is not loaded."))?;
    package
        .0
        .texture_coord_for_hue(hue_id)
        .ok_or_else(|| color_eyre::eyre::eyre!("Hue {hue_id} is not loaded."))?;
    let hue_texture_bytes = hue_texture_bytes
        .ok_or_else(|| color_eyre::eyre::eyre!("hues.uddp texture is not loaded."))?;

    let mut table = [[0; RGBA_BYTES]; HUE_TABLE_ENTRIES];
    for (intensity, entry) in table.iter_mut().enumerate() {
        *entry = sample_hue_lookup(hue_texture_bytes, hue_id, intensity as u8)
            .ok_or_else(|| color_eyre::eyre::eyre!("Hue {hue_id} lookup is outside hues.uddp."))?;
    }
    Ok(table)
}

/// Whether a texel takes the hue: every texel under a full hue, only an exact grey under a partial one (in the
/// Enhanced client the `CMP`s of `UOPaperdoll::DrawGumpLayer` at 0x00509d64 and 0x00509d6c).
fn is_hued(rgb: &[u8], partial_hue: bool) -> bool {
    !partial_hue || (rgb[0] == rgb[1] && rgb[0] == rgb[2])
}

/// Hues a layer as `client` draws it: the texels that are not transparent and take the hue (`is_hued`) become the
/// entry of their red. The Enhanced client blends an entry whose alpha is below 255 over the target
/// (`UOPaperdoll::DrawGumpLayer`, 0x00509ded..0x00509e51), so there the entry's alpha scales the texel's, which the
/// packing-time bake left opaque, and `alpha_blend_at` blends it; every client table is opaque
/// (`uocf::enhanced::hues`), so in practice the texel keeps its alpha. Classic writes the entry's colour.
fn apply_hue(pixels: &mut [u8], hue: &LayerHue, client: GumpClient) {
    for pixel in pixels.chunks_exact_mut(RGBA_BYTES) {
        if pixel[ALPHA_BYTE] == 0 {
            continue;
        }
        if !is_hued(pixel, hue.partial) {
            continue;
        }

        // Both clients index the hue by the red channel, not a luminance: the Enhanced client by the red byte
        // (`UOPaperdoll::DrawGumpLayer` 0x00509b30, at 0x00509d9e), Classic by the 5-bit red, `colour >> 10`
        // (`BlitGumpRowPartialHue` 0x005d8430, `BlitGumpRowFullHue` 0x005d83d0). Classic red expands to `red << 3`
        // and the hue strip holds hues.mul entry i at x = 8i, so the red byte reaches the same entry in both.
        let entry = hue.table[usize::from(pixel[0])];
        pixel[..RGB_BYTES].copy_from_slice(&entry[..RGB_BYTES]);
        if client == GumpClient::Enhanced {
            pixel[ALPHA_BYTE] =
                (u16::from(pixel[ALPHA_BYTE]) * u16::from(entry[ALPHA_BYTE]) / u16::from(u8::MAX)) as u8;
        }
    }
}

fn sample_hue_lookup(texture_bytes: &[u8], hue_id: u16, intensity: u8) -> Option<[u8; 4]> {
    let coord = uocf::enhanced::hues::atlas_coord_for_hue(hue_id)?;
    let x = coord.x + u32::from(intensity).min(udd_assets::hues::HUE_STRIP_WIDTH - 1);
    let y = coord.y;
    if x >= udd_assets::hues::HUES_TEXTURE_WIDTH || y >= udd_assets::hues::HUES_TEXTURE_HEIGHT {
        return None;
    }

    let offset = ((y * udd_assets::hues::HUES_TEXTURE_WIDTH + x) * 4) as usize;
    let color = texture_bytes.get(offset..offset.checked_add(4)?)?;
    Some([color[0], color[1], color[2], color[3]])
}

fn alpha_blend_at(
    canvas: &mut [u8],
    canvas_width: u32,
    dst_x: i32,
    dst_y: i32,
    layer_width: u32,
    layer_height: u32,
    layer: &[u8],
) {
    for y in 0..layer_height as usize {
        for x in 0..layer_width as usize {
            let canvas_x = x as i32 + dst_x;
            let canvas_y = y as i32 + dst_y;
            if canvas_x < 0 || canvas_y < 0 {
                continue;
            }

            let src_i = (y * layer_width as usize + x) * 4;
            let src_a = layer[src_i + 3] as u16;
            if src_a == 0 {
                continue;
            }

            let dst_i = (canvas_y as usize * canvas_width as usize + canvas_x as usize) * 4;
            if dst_i + 4 > canvas.len() {
                continue;
            }

            if src_a == 255 {
                canvas[dst_i..dst_i + 4].copy_from_slice(&layer[src_i..src_i + 4]);
                continue;
            }

            let inv_a = 255 - src_a;
            canvas[dst_i] =
                ((layer[src_i] as u16 * src_a + canvas[dst_i] as u16 * inv_a) / 255) as u8;
            canvas[dst_i + 1] =
                ((layer[src_i + 1] as u16 * src_a + canvas[dst_i + 1] as u16 * inv_a) / 255) as u8;
            canvas[dst_i + 2] =
                ((layer[src_i + 2] as u16 * src_a + canvas[dst_i + 2] as u16 * inv_a) / 255) as u8;
            canvas[dst_i + 3] = (src_a + (canvas[dst_i + 3] as u16 * inv_a) / 255) as u8;
        }
    }
}
