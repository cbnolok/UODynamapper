use super::*;
use crate::input::InjectedPointer;
use crate::input::cursor_controls::{CursorBehavior, CursorControlsPlugin, CursorMode};
use crate::render::picking::terrain_cursor::{TerrainCursor, TerrainCursorHit};
use crate::render::mobiles::clips::MobileClips;
use crate::render::scene::RecomputeVisibleChunksEvent;
use crate::world::maps::{MapPlaneMetadata, WorldGeoData};
use crate::world::placed::tests::{mobile, store_of_map};
use bevy::state::app::StatesPlugin;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContext, PrimaryEguiContext};
use effect_player::test_package::{TestPackage, ids, open};

const MAP: u8 = 0;
const MAP_CELLS: u32 = 64;
const PLAYER: UOVec4 = UOVec4::new(10, 11, 5, MAP);
const CLICKED: UOVec4 = UOVec4::new(20, 21, 7, MAP);
const ON_PLAYER: EffectEnd = EffectEnd { object: Some(EffectObject::Player), x: 10, y: 11, z: 5 };
const AT_CLICKED: EffectEnd = EffectEnd { object: None, x: 20, y: 21, z: 7 };

fn spells() -> Spells {
    Spells::decode("Spells.kdl", "spell 18 \"Fireball\" school=\"Magery\" target=\"mobile\" {\n    hands 9041\n    \
        to 0x36D4 speed=7\n}\nspell 41 \"Dispel\" school=\"Magery\" target=\"mobile\" {\n    on 0x3728\n}\n")
        .unwrap()
}

fn state_with(tab: Tab) -> EffectsDialogState {
    EffectsDialogState { open: true, tab, ..default() }
}

/// What Play plays, with nothing placed.
fn requests(state: &EffectsDialogState) -> Vec<EffectRequest> {
    let requests = state.requests(&spells(), PLAYER, &PlacedObjects::default());
    requests.into_iter().map(|(_, request)| request).collect()
}

fn found(rows: &[Row], search: &str) -> Vec<u16> {
    rows_found(rows, search).iter().map(|row| row.id).collect()
}

#[test]
fn a_search_finds_the_rows_with_all_its_words() {
    let rows = spell_rows(&spells());
    assert_eq!(rows[0].text, "18  Fireball  (Magery)");
    let searches = [("", &[18, 41][..]), ("  ", &[18, 41]), ("FIRE", &[18]), ("mage 41", &[41]), ("41 fire", &[])];
    for (search, ids) in searches {
        assert_eq!(found(&rows, search), ids, "{search}");
    }
}

#[test]
fn the_rows_of_the_package_say_what_they_play() {
    let (package, _) = open(TestPackage::standard());
    let rows = PackageRows::of(Arc::into_inner(package).unwrap(), None);
    // The effects as packets number them, one more than the package does.
    let numbers: Vec<u16> = rows.effects.iter().map(|row| row.id).collect();
    assert_eq!(numbers, (2..2 + ids::COLLECTION_COUNT as u16).collect::<Vec<_>>());
    let plain = &rows.effects[0];
    assert!(plain.text.starts_with("2  ") && plain.text.contains("spark"), "{}", plain.text);
    assert!(plain.loops && plain.text.ends_with("(loops)"), "{}", plain.text);
    // Items are found by either way to write their number.
    let item = ids::TILE as u16;
    assert_eq!((found(&rows.items, "0x1234"), found(&rows.items, "4660")), (vec![item], vec![item]));
}

#[test]
fn a_row_turns_into_what_it_plays() {
    let mut state = state_with(Tab::Spells);
    assert!(requests(&state).is_empty());
    state.choose(18);
    let hands = EffectRequest { effect: 9041, ..EffectRequest::fixed(MAP, 0, ON_PLAYER) };
    assert_eq!(requests(&state), [hands, EffectRequest::moving(MAP, 0x36D4, 7, ON_PLAYER, ON_PLAYER)]);
    state.target = Target::Cell(Some(CLICKED));
    assert_eq!(requests(&state)[1], EffectRequest::moving(MAP, 0x36D4, 7, ON_PLAYER, AT_CLICKED));

    let mut state = state_with(Tab::Effects);
    assert!(requests(&state).is_empty());
    state.choose(4019);
    let [effect] = requests(&state)[..] else { panic!("one request") };
    assert_eq!((effect.item, effect.effect, effect.duration, effect.kind), (0, 4019, 0, EffectKind::OnObject));
    assert_eq!((effect.source, effect.target), (ON_PLAYER, ON_PLAYER));

    // The frames of an item that does not animate stay to be seen.
    state.tab = Tab::Items;
    state.choose(0x3709);
    let [item] = requests(&state)[..] else { panic!("one request") };
    assert_eq!((item.item, item.effect, item.duration), (0x3709, 0, ITEM_TICKS));
}

#[test]
fn an_effect_is_aimed_as_its_kind_says() {
    let fields = |kind| EffectRequest { kind, ..EffectRequest::fixed(9, 0x36D4, EffectEnd::default()) };
    let ends = |kind, target| {
        let request = aimed(&fields(kind), MAP, ON_PLAYER, target);
        assert_eq!((request.map_id, request.item), (MAP, 0x36D4));
        (request.kind, request.source, request.target)
    };
    let feet = EffectEnd { object: None, ..ON_PLAYER };
    assert_eq!(ends(EffectKind::Moving, AT_CLICKED), (EffectKind::Moving, ON_PLAYER, AT_CLICKED));
    assert_eq!(ends(EffectKind::OnObject, ON_PLAYER), (EffectKind::OnObject, ON_PLAYER, ON_PLAYER));
    assert_eq!(ends(EffectKind::OnObject, AT_CLICKED), (EffectKind::AtCell, AT_CLICKED, AT_CLICKED));
    assert_eq!(ends(EffectKind::AtCell, ON_PLAYER), (EffectKind::AtCell, feet, feet));
    assert_eq!(ends(EffectKind::Lightning, AT_CLICKED), (EffectKind::Lightning, AT_CLICKED, AT_CLICKED));
}

#[test]
fn a_target_that_is_gone_plays_nothing() {
    let mut placed = store_of_map(MAP_CELLS, 1);
    let id = placed.place(mobile(MAP, 12, 13, 1, 400)).unwrap();
    let target = Target::Mobile(Some(id));
    let on_mobile = EffectEnd { object: Some(EffectObject::Placed(id)), x: 12, y: 13, z: 1 };
    assert_eq!(target.end(PLAYER, &placed), Some(on_mobile));
    assert_eq!(target.end(UOVec4::new(10, 11, 5, MAP + 1), &placed), None);
    placed.remove(id).unwrap();
    assert_eq!(target.end(PLAYER, &placed), None);
    for unset in [Target::Mobile(None), Target::Cell(None)] {
        assert_eq!(unset.end(PLAYER, &placed), None);
    }
}

#[test]
fn clear_takes_away_what_the_window_played_alone() {
    let (mut state, mut active) = (state_with(Tab::Items), ActiveEffects::default());
    let another = active.play(EffectRequest::fixed(MAP, 1, AT_CLICKED), PlayOptions::default());
    state.choose(0x3709);
    let played = state.requests(&spells(), PLAYER, &PlacedObjects::default());
    state.play(&played, &mut active);
    state.play(&played, &mut active);
    let handles = state.played.handles.clone();
    assert_eq!(handles.len(), 2);
    state.played.take_away(&mut active);
    assert!(handles.iter().all(|&handle| !active.remove(handle)));
    assert!(active.remove(another));
    // It keeps no more handles than effects can play.
    for _ in 0..=MAX_ACTIVE_EFFECTS {
        state.play(&played, &mut active);
    }
    assert_eq!(state.played.handles.len(), MAX_ACTIVE_EFFECTS);
}

#[test]
fn an_effect_that_loops_goes_before_it_plays_again() {
    let (package, _) = open(TestPackage::standard());
    let (mut state, mut active) = (state_with(Tab::Effects), ActiveEffects::default());
    state.package = PackageState::Ready(PackageRows::of(Arc::into_inner(package).unwrap(), None));
    state.choose(ids::PLAIN as u16 + 1);
    for _ in 0..2 {
        let played = state.requests(&spells(), PLAYER, &PlacedObjects::default());
        state.play(&played, &mut active);
        assert_eq!(state.played.handles.len(), 1);
    }
    // With a duration it ends by itself.
    state.fields.duration = 1;
    let played = state.requests(&spells(), PLAYER, &PlacedObjects::default());
    state.play(&played, &mut active);
    assert_eq!(state.played.handles.len(), 2);
}

#[test]
fn repeating_starts_with_play_and_ends_as_the_window_closes() {
    const FRAME: Duration = Duration::from_millis(500);
    let mut active = ActiveEffects::default();
    let mut state = state_with(Tab::Spells);
    let due = |state: &mut EffectsDialogState| {
        let interval = state.interval();
        state.played.is_due(FRAME, interval)
    };
    state.play(&[], &mut active);
    assert!(state.played.next_in.is_none() && !due(&mut state));
    state.repeats = true;
    assert!(!due(&mut state));
    state.repeat_secs = 1.0;
    state.play(&[], &mut active);
    assert_eq!([(); 4].map(|()| due(&mut state)), [false, true, false, true]);
    state.set_open(false);
    state.set_open(true);
    assert!(state.repeats && !due(&mut state));
    // A time that nobody can play at is not taken.
    state.repeat_secs = 0.0;
    assert_eq!(state.interval(), Duration::from_secs_f32(REPEAT_SECS_MIN));
}

#[test]
fn another_map_leaves_nothing_behind() {
    let mut state = state_with(Tab::Items);
    let mut active = ActiveEffects::default();
    state.repeats = true;
    state.keep_to(MAP);
    state.choose(0x3709);
    state.target = Target::Cell(Some(CLICKED));
    let played = state.requests(&spells(), PLAYER, &PlacedObjects::default());
    state.play(&played, &mut active);
    state.keep_to(MAP);
    assert!(!state.played.handles.is_empty() && state.played.next_in.is_some());
    state.keep_to(MAP + 1);
    assert!(state.played.handles.is_empty() && state.played.next_in.is_none());
    assert!(state.target == Target::Player);
}

/// The app with the two systems that take a click, the pointer over `CLICKED` in teleport mode.
fn app_with_pointer() -> App {
    let pointer = Vec2::new(300.0, 200.0);
    let mut world = WorldGeoData::default();
    world.maps.insert(MAP.into(), MapPlaneMetadata { id: MAP.into(), width: MAP_CELLS, height: MAP_CELLS });
    let mut app = App::new();
    app.add_plugins(StatesPlugin)
        .insert_state(AppState::InGame)
        .add_plugins(CursorControlsPlugin { registered_by: "test" })
        .add_plugins(EffectsDialogPlugin { registered_by: "test" })
        .insert_resource(CursorBehavior { mode: CursorMode::Teleport })
        .insert_resource(crate::settings::bundled_settings())
        .insert_resource(InjectedPointer(Some(pointer)))
        .insert_resource(TerrainCursor {
            hit: Some(TerrainCursorHit { logical: CLICKED, graphic: 3, world_position: Vec3::ZERO }),
            pointer: Some(pointer),
        })
        .insert_resource(world)
        .init_resource::<ButtonInput<MouseButton>>()
        .init_resource::<MobileClips>()
        .init_resource::<bevy_egui::EguiUserTextures>()
        .add_message::<RecomputeVisibleChunksEvent>();
    app.world_mut().spawn((Window::default(), PrimaryWindow));
    app.world_mut().spawn((Player { current_pos: Some(PLAYER), prev_rendered_pos: None }, Transform::default()));
    app
}

/// Clicks, and gives the cell the player is on afterwards.
fn click(app: &mut App) -> UOVec4 {
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
    app.update();
    let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    mouse.release(MouseButton::Left);
    mouse.clear();
    app.world_mut().query::<&Player>().single(app.world()).unwrap().current_pos.unwrap()
}

#[test]
fn the_click_that_sets_the_target_does_nothing_else() {
    let mut app = app_with_pointer();
    let state = |app: &App| app.world().resource::<EffectsDialogState>().target;
    *app.world_mut().resource_mut::<EffectsDialogState>() =
        EffectsDialogState { target: Target::Cell(None), ..state_with(Tab::Spells) };
    assert!(click(&mut app) == PLAYER, "the click moved the player");
    assert!(state(&app) == Target::Cell(Some(CLICKED)));
    // The next click is the world's again.
    assert!(click(&mut app) == CLICKED);
    assert!(state(&app) == Target::Cell(Some(CLICKED)));
}

/// Also when the pointer was elsewhere in the last frame, which is all that egui has seen of it.
#[test]
fn a_click_on_a_dialog_is_none_on_the_world() {
    let mut app = app_with_pointer();
    app.world_mut().resource_mut::<EffectsDialogState>().target = Target::Cell(None);
    app.world_mut().resource_mut::<EffectsDialogState>().open = true;
    let mut context = EguiContext::default();
    let at = app.world().resource::<InjectedPointer>().0.unwrap();
    // The first time egui only measures.
    for _ in 0..2 {
        let _ = context.get_mut().run_ui(egui::RawInput::default(), |ui| {
            let dialog = egui::Area::new(egui::Id::new("dialog")).fixed_pos([at.x - 1.0, at.y - 1.0]);
            dialog.show(ui.ctx(), |ui| ui.label("Play"));
        });
    }
    let dialog = app.world_mut().spawn((context, PrimaryEguiContext)).id();
    let target = |app: &App| app.world().resource::<EffectsDialogState>().target;
    assert!(click(&mut app) == PLAYER && target(&app) == Target::Cell(None));
    app.world_mut().despawn(dialog);
    click(&mut app);
    assert!(target(&app) == Target::Cell(Some(CLICKED)));
}

#[test]
fn a_closed_window_takes_no_click() {
    let mut app = app_with_pointer();
    app.world_mut().resource_mut::<EffectsDialogState>().target = Target::Cell(None);
    assert!(click(&mut app) == CLICKED);
    assert!(app.world().resource::<EffectsDialogState>().target == Target::Cell(None));
}
