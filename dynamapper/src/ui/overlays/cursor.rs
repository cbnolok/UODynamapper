//! The cursor overlay: the click mode, the terrain cell under the cursor and, with `I`, the inspector describing that
//! cell's land and statics and the static drawn under the cursor.
use crate::input::cursor_controls::{CursorBehavior, CursorMode};
use crate::input::input_actions::ActionToggleCursorInspectPanel;
use crate::input::{InjectedPointer, effective_cursor_position};
use crate::render::statics::static_batches::StaticRenderTile;
use crate::render::statics::static_source::{shown_item, static_tile_is_surface_like, static_tile_renders_wet};
use crate::render::picking::cursor_map_id;
use crate::render::picking::hovered_static::{HoveredStaticKind, hovered_static};
use crate::render::picking::static_geometry::{StaticArtRoute, StaticPickingResources};
use crate::world::placed::{PlacedId, PlacedKind, PlacedObjects, PlacedObjectsRes, PlacedTile};
use crate::world::player::Player;
use crate::render::picking::terrain_cursor::{TerrainCursor, TerrainCursorSystems};
use crate::render::view::camera::PlayerCamera;
use crate::settings::ClientTextureSource;
use crate::world::statics::StaticsStoreRes;
use crate::content::{
    TexArtCcPackageRes, TexArtEcPackageRes, TexLandEcPackageRes, MapPlanesRes, TileMetaPackageRes,
};
use crate::ingame_sysmessage_logger;
use crate::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::text::{FontSmoothing, LineHeight};
use bevy::window::PrimaryWindow;
use uocf::classic::map::{MapCell, MapCellCoords};
use uocf::classic::statics::PackedStaticTile;

const FONT_SIZE: f32 = 13.0;
const CLASSIC_STATIC_ART_ID_OFFSET: u16 = 0x4000;
// The inspector stays a compact panel in the corner: long values wrap inside this width.
const CURSOR_INSPECT_MAX_WIDTH_PX: f32 = 400.0;
const CURSOR_INSPECT_MAX_STATICS: usize = 3;
const CURSOR_INSPECT_NAME_CHARS: usize = 20;
const CURSOR_INSPECT_NAME_ELLIPSIS: &str = "..";

#[derive(Resource, Default)]
pub struct CursorInspectOverlayState {
    pub enabled: bool,
}

pub struct CursorOverlayPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(CursorOverlayPlugin);

#[derive(Component)]
pub struct OverlayCursorBehaviorContainer;

#[derive(Component)]
pub struct OverlayCursorModeText;

#[derive(Component)]
pub struct OverlayCursorPositionText;

#[derive(Component)]
pub struct OverlayCursorInspectContainer;

#[derive(Component)]
pub struct OverlayCursorInspectText;

#[derive(SystemParam)]
pub struct CursorInspectResources<'w> {
    settings: Res<'w, crate::settings::Settings>,
    inspect_state: Res<'w, CursorInspectOverlayState>,
    map_planes_r: Res<'w, MapPlanesRes>,
    terrain: Res<'w, TerrainCursor>,
    statics_res: Res<'w, StaticsStoreRes>,
    tex_art_cc_res: Option<Res<'w, TexArtCcPackageRes>>,
    tex_art_ec_res: Option<Res<'w, TexArtEcPackageRes>>,
    tex_land_ec_res: Option<Res<'w, TexLandEcPackageRes>>,
    tilemeta_res: Option<Res<'w, TileMetaPackageRes>>,
    placed: Res<'w, PlacedObjectsRes>,
}

#[derive(SystemParam)]
pub struct CursorInspectLocals<'w, 's> {
    last_show_inspect: Local<'s, bool>,
    last_scale: Local<'s, f32>,
    last_cursor_pos: Local<'s, Option<Vec2>>,
    last_window_size: Local<'s, Option<(f32, f32)>>,
    last_camera_view: Local<'s, Option<(Mat4, Mat4)>>,
    last_player_map_id: Local<'s, Option<u8>>,
    _marker: std::marker::PhantomData<&'w ()>,
}

impl Plugin for CursorOverlayPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.init_resource::<CursorInspectOverlayState>()
            .add_observer(sys_toggle_cursor_inspect_panel)
            .add_systems(OnEnter(AppState::InGame), setup_overlay_cursor_behavior)
            .add_systems(
                Update,
                (
                    update_cursor_behavior_text.after(TerrainCursorSystems).run_if(in_state(AppState::InGame)),
                    update_cursor_inspect_text.after(TerrainCursorSystems).after(crate::app::system_sets::SceneRenderArtSystems::CollectVisibleStatics)
                        .run_if(in_state(AppState::InGame)),
                ),
            );
    }
}

pub fn setup_overlay_cursor_behavior(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    settings: Res<crate::settings::Settings>,
) {
    crate::util_lib::tracked_plugin::log_system_add_one_shot::<CursorOverlayPlugin>(
        "OnEnter(InGame)",
        "None",
        crate::fname!(),
    );
    let font: Handle<Font> = asset_server.load("fonts/uo/UOClassicRough.ttf");

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(20.0),
                top: Val::Px(108.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Start,
                justify_content: JustifyContent::Start,
                padding: UiRect::all(Val::Px(7.0 * settings.app.window.cursor_position_scale)),
                max_width: Val::Px(CURSOR_INSPECT_MAX_WIDTH_PX * settings.app.window.cursor_position_scale),
                display: if settings.app.performance.cursor_inspect_overlay_visible() {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.65)),
            GlobalZIndex(100),
            OverlayCursorBehaviorContainer,
        ))
        .with_children(|builder| {
            let scale = settings.app.window.cursor_position_scale;
            builder.spawn((
                Text::new("Cursor mode: Select"),
                TextFont {
                    font: font.clone().into(),
                    font_size: (FONT_SIZE * scale).into(),
                    font_smoothing: FontSmoothing::AntiAliased,
                    ..default()
                },
                LineHeight::Px(FONT_SIZE * scale),
                TextColor(Color::WHITE),
                OverlayCursorModeText,
            ));
            builder.spawn((
                Text::new("Cursor position: (NA, NA, NA)"),
                TextFont {
                    font: font.clone().into(),
                    font_size: (FONT_SIZE * scale).into(),
                    font_smoothing: FontSmoothing::AntiAliased,
                    ..default()
                },
                LineHeight::Px(FONT_SIZE * scale),
                TextColor(Color::WHITE),
                OverlayCursorPositionText,
            ));
            builder
                .spawn((
                    Node {
                        margin: UiRect::top(Val::Px(6.0 * scale)),
                        display: Display::None,
                        ..default()
                    },
                    OverlayCursorInspectContainer,
                ))
                .with_children(|builder| {
                    builder.spawn((
                        Text::new("Cell: [disabled]"),
                        TextFont {
                            font: font.clone().into(),
                            font_size: (FONT_SIZE * scale).into(),
                            font_smoothing: FontSmoothing::AntiAliased,
                            ..default()
                        },
                        LineHeight::Px(FONT_SIZE * scale),
                        TextColor(Color::WHITE),
                        OverlayCursorInspectText,
                    ));
                });
        });
}

pub(crate) fn update_cursor_behavior_text(
    settings: Res<crate::settings::Settings>,
    cursor: Res<CursorBehavior>,
    player_q: Query<&Player>,
    windows: (Query<&Window, With<PrimaryWindow>>, Option<Res<InjectedPointer>>),
    camera_q: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    terrain: Res<TerrainCursor>,
    mut mode_text_q: Query<
        (&mut Text, &mut TextFont, &mut LineHeight),
        (
            With<OverlayCursorModeText>,
            Without<OverlayCursorPositionText>,
        ),
    >,
    mut position_text_q: Query<
        (&mut Text, &mut TextFont, &mut LineHeight),
        (
            With<OverlayCursorPositionText>,
            Without<OverlayCursorModeText>,
        ),
    >,
    mut node_q: Query<&mut Node, With<OverlayCursorBehaviorContainer>>,
    mut last_show_overlay: Local<bool>,
    mut last_scale: Local<f32>,
    mut last_mode: Local<Option<CursorMode>>,
    mut last_cursor_pos: Local<Option<Vec2>>,
    mut last_window_size: Local<Option<(f32, f32)>>,
    mut last_camera_translation: Local<Option<Vec3>>,
    mut last_player_map_id: Local<Option<u8>>,
) {
    let (windows, injected_pointer) = windows;
    let current_scale = settings.app.window.cursor_position_scale;
    let scale_changed = (*last_scale - current_scale).abs() > 0.001;

    let show_overlay = settings.app.performance.cursor_inspect_overlay_visible();
    if *last_show_overlay != show_overlay || scale_changed {
        if let Ok(mut node) = node_q.single_mut() {
            node.display = if show_overlay {
                Display::Flex
            } else {
                Display::None
            };
            node.padding = UiRect::all(Val::Px(7.0 * current_scale));
        }
        *last_show_overlay = show_overlay;
    }

    if scale_changed {
        if let Ok((_, mut text_font, mut line_height)) = mode_text_q.single_mut() {
            text_font.font_size = (FONT_SIZE * current_scale).into();
            *line_height = LineHeight::Px(FONT_SIZE * current_scale);
        }
        if let Ok((_, mut text_font, mut line_height)) = position_text_q.single_mut() {
            text_font.font_size = (FONT_SIZE * current_scale).into();
            *line_height = LineHeight::Px(FONT_SIZE * current_scale);
        }
        *last_scale = current_scale;
    }

    if *last_mode != Some(cursor.mode) {
        if let Ok((mut mode_text, _, _)) = mode_text_q.single_mut() {
            let next_text = format!("Cursor mode: {}", cursor.mode.label());
            if mode_text.0 != next_text {
                mode_text.0 = next_text;
            }
        }
        *last_mode = Some(cursor.mode);
    }

    let window_size = windows
        .single()
        .ok()
        .map(|window| (window.width(), window.height()));
    let camera_translation = camera_q
        .single()
        .ok()
        .map(|(_, camera_tf)| camera_tf.translation());
    let cursor_pos = windows
        .single()
        .ok()
        .and_then(|window| effective_cursor_position(window, injected_pointer.as_deref()));
    let player_map_id = player_q
        .single()
        .ok()
        .and_then(|player| player.current_pos.map(|p| p.m));

    let needs_rebuild = *last_cursor_pos != cursor_pos
        || *last_window_size != window_size
        || *last_camera_translation != camera_translation
        || *last_player_map_id != player_map_id
        || terrain.is_changed();

    if needs_rebuild {
        let cursor_position_label = match terrain.hit {
            Some(hit) => format!("Cursor position:\n[{}, {}, {}]", hit.logical.x, hit.logical.y, hit.logical.z),
            None => "Cursor position:\n[NA, NA, NA]".to_string(),
        };

        if let Ok((mut position_text, _, _)) = position_text_q.single_mut() {
            if position_text.0 != cursor_position_label {
                position_text.0 = cursor_position_label;
            }
        }

        *last_cursor_pos = cursor_pos;
        *last_window_size = window_size;
        *last_camera_translation = camera_translation;
        *last_player_map_id = player_map_id;
    }
}

pub(crate) fn update_cursor_inspect_text(
    resources: CursorInspectResources,
    mut picking: StaticPickingResources,
    player_q: Query<&Player>,
    windows: Query<&Window, With<PrimaryWindow>>,
    injected_pointer: Option<Res<InjectedPointer>>,
    camera_q: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>,
    mut inspect_text_q: Query<
        (&mut Text, &mut TextFont, &mut LineHeight),
        With<OverlayCursorInspectText>,
    >,
    mut inspect_node_q: Query<&mut Node, With<OverlayCursorInspectContainer>>,
    mut locals: CursorInspectLocals,
) {
    let current_scale = resources.settings.app.window.cursor_position_scale;
    let scale_changed = (*locals.last_scale - current_scale).abs() > 0.001;
    let show_inspect =
        resources.settings.app.performance.cursor_inspect_overlay_visible() && resources.inspect_state.enabled;

    if *locals.last_show_inspect != show_inspect || scale_changed {
        if let Ok(mut node) = inspect_node_q.single_mut() {
            node.display = if show_inspect {
                Display::Flex
            } else {
                Display::None
            };
            node.margin = UiRect::top(Val::Px(6.0 * current_scale));
        }
        *locals.last_show_inspect = show_inspect;
    }

    if scale_changed {
        if let Ok((_, mut text_font, mut line_height)) = inspect_text_q.single_mut() {
            text_font.font_size = (FONT_SIZE * current_scale).into();
            *line_height = LineHeight::Px(FONT_SIZE * current_scale);
        }
        *locals.last_scale = current_scale;
    }

    let window_size = windows
        .single()
        .ok()
        .map(|window| (window.width(), window.height()));
    let camera_view = camera_q
        .single()
        .ok()
        .map(|(camera, camera_tf)| (camera_tf.to_matrix(), camera.clip_from_view()));
    let cursor_pos = windows
        .single()
        .ok()
        .and_then(|window| effective_cursor_position(window, injected_pointer.as_deref()));
    let player_map_id = player_q
        .single()
        .ok()
        .and_then(|player| player.current_pos.map(|p| p.m));

    let needs_rebuild = *locals.last_cursor_pos != cursor_pos
        || *locals.last_window_size != window_size
        || *locals.last_camera_view != camera_view
        || *locals.last_player_map_id != player_map_id
        || scale_changed
        || resources.inspect_state.is_changed()
        || resources.settings.is_changed()
        || picking.is_changed()
        || resources.terrain.is_changed()
        || resources.placed.is_changed();

    if !show_inspect || !needs_rebuild {
        return;
    }

    let inspect_label = build_cursor_inspect_label(
        &mut picking,
        cursor_pos,
        camera_q.single().ok(),
        player_q.single().ok(),
        &resources.settings,
        &resources.terrain,
        &resources.map_planes_r,
        (&resources.statics_res, &resources.placed.0),
        resources.tex_art_cc_res.as_deref(),
        resources.tex_art_ec_res.as_deref(),
        resources.tex_land_ec_res.as_deref(),
        resources.tilemeta_res.as_deref(),
    );

    if let Ok((mut inspect_text, _, _)) = inspect_text_q.single_mut() {
        if inspect_text.0 != inspect_label {
            inspect_text.0 = inspect_label;
        }
    }

    *locals.last_cursor_pos = cursor_pos;
    *locals.last_window_size = window_size;
    *locals.last_camera_view = camera_view;
    *locals.last_player_map_id = player_map_id;
}


fn sys_toggle_cursor_inspect_panel(
    _trigger: On<ActionToggleCursorInspectPanel>,
    mut inspect: ResMut<CursorInspectOverlayState>,
) {
    inspect.enabled = !inspect.enabled;
    ingame_sysmessage_logger::normal(format!(
        "Cursor tile inspect: {}",
        if inspect.enabled { "On" } else { "Off" }
    ));
}

fn build_cursor_inspect_label(
    picking: &mut StaticPickingResources,
    cursor_pos: Option<Vec2>,
    camera: Option<(&Camera, &GlobalTransform)>,
    player: Option<&Player>,
    settings: &crate::settings::Settings,
    terrain: &TerrainCursor,
    map_planes_r: &MapPlanesRes,
    (statics_res, placed): (&StaticsStoreRes, &PlacedObjects),
    tex_art_cc_res: Option<&TexArtCcPackageRes>,
    tex_art_ec_res: Option<&TexArtEcPackageRes>,
    tex_land_ec_res: Option<&TexLandEcPackageRes>,
    tilemeta_res: Option<&TileMetaPackageRes>,
) -> String {
    let Some(map_id) = cursor_map_id(player, settings) else {
        return "Cell: [NA]".to_string();
    };

    let hovered_object_line = describe_hovered_object(
        picking,
        placed,
        cursor_pos,
        camera,
        settings,
        tex_art_cc_res,
        tex_art_ec_res,
        tex_land_ec_res,
        tilemeta_res,
        map_id,
    );
    let Some(hit) = terrain.hit.filter(|hit| hit.logical.m == map_id) else {
        return format!("Cell: no terrain, map {}\n{}", map_id, hovered_object_line);
    };
    let (cursor_x, cursor_y) = (hit.logical.x, hit.logical.y);
    let land_line = describe_land_tile(map_planes_r, tilemeta_res, map_id, cursor_x, cursor_y);
    let statics_line = describe_static_tiles(
        picking,
        (statics_res, placed),
        tilemeta_res,
        map_id,
        (cursor_x, cursor_y),
        settings.world_rendering.show_hidden_multi_parts,
    );

    format!(
        "Cell: {},{} map {} art {:?}\n{}\n{}\n{}",
        cursor_x,
        cursor_y,
        map_id,
        settings.graphics.art_texture_source,
        hovered_object_line,
        land_line,
        statics_line
    )
}

fn describe_hovered_object(
    picking: &mut StaticPickingResources,
    placed: &PlacedObjects,
    cursor_pos: Option<Vec2>,
    camera: Option<(&Camera, &GlobalTransform)>,
    settings: &crate::settings::Settings,
    tex_art_cc_res: Option<&TexArtCcPackageRes>,
    tex_art_ec_res: Option<&TexArtEcPackageRes>,
    tex_land_ec_res: Option<&TexLandEcPackageRes>,
    tilemeta_res: Option<&TileMetaPackageRes>,
    map_id: u8,
) -> String {
    let Some(cursor_pos) = cursor_pos else {
        return "Object: [no cursor]".to_string();
    };
    let Some((camera, camera_tf)) = camera else {
        return "Object: [no camera]".to_string();
    };

    let Some(best_match) = hovered_static(picking, cursor_pos, camera, camera_tf, settings, map_id) else {
        return "Object: none".to_string();
    };

    let kind = match best_match.kind {
        HoveredStaticKind::Sprite => "sprite",
        HoveredStaticKind::Ground => "ground",
    };
    let owner = best_match.owner.map_or_else(String::new, |owner| placed_object_label(placed, owner));
    let own_hue = placed_object_hue(placed, best_match.owner);
    let multi = placed_multi_line(placed, best_match.owner).map_or_else(String::new, |line| format!("\n{line}"));
    format!(
        "Object: {}{}{}\n  at {},{} {}\n  {}",
        describe_static_tile_line(tilemeta_res, best_match.tile, own_hue, Some(best_match.route), picking.art_source()),
        owner,
        multi,
        best_match.global_x,
        best_match.global_y,
        kind,
        describe_static_tile_sources(
            tex_art_cc_res,
            tex_art_ec_res,
            tex_land_ec_res,
            tilemeta_res,
            best_match.tile,
            Some(best_match.route),
        ),
    )
}

fn describe_land_tile(
    map_planes_r: &MapPlanesRes,
    tilemeta_res: Option<&TileMetaPackageRes>,
    map_id: u8,
    x: u16,
    y: u16,
) -> String {
    let Some(plane) = map_planes_r
        .0
        .get(map_id as usize)
        .and_then(|opt| opt.as_ref())
    else {
        return "Land: [missing map plane]".to_string();
    };

    let cell = MapCellCoords {
        x: x as u32,
        y: y as u32,
    };
    let block_pos = MapCell::coords_of_parent_block(&cell);
    let Some(block) = plane.block_no_update(block_pos) else {
        return "Land: [uncached block]".to_string();
    };
    let rel = MapCell::coords_in_block(&cell);
    let Ok(cell) = block.cell(rel.x, rel.y) else {
        return "Land: [invalid cell]".to_string();
    };

    let meta = tilemeta_res.and_then(|meta| meta.0.land_tile(cell.id as u32));
    let name = meta
        .map(|tile| tile.name_ascii())
        .filter(|name| !name.is_empty())
        .unwrap_or("<unnamed>");
    let texture_id = meta
        .map(|tile| tile.texture_id.to_string())
        .unwrap_or_else(|| "?".to_string());

    format!("Land: {} z{} tex {} {}", cell.id, cell.z, texture_id, shorten_tile_name(name))
}

/// ` placed #<id> <source> flags 0x<byte>`, what the inspector adds to the line of a tile of the placed object `owner`.
fn placed_object_label(placed: &PlacedObjects, owner: PlacedId) -> String {
    match placed.get(owner) {
        Some(object) => format!(" placed #{} {} flags {:#04X}", owner.get(), object.source, object.flags.0),
        None => format!(" placed #{} (gone)", owner.get()),
    }
}

/// `  multi 0x<id> placed #<id> <source> at <x>,<y>,<z> hue 0x<hue>`, the line the inspector adds under a picked
/// tile of a multi's part: the multi it is a part of, by its definition's id and its placed id, with its anchor and
/// hue. None for a map static's tile or a placed item's.
fn placed_multi_line(placed: &PlacedObjects, owner: Option<PlacedId>) -> Option<String> {
    let owner = owner?;
    let object = placed.get(owner)?;
    let PlacedKind::Multi { multi_id } = object.kind else {
        return None;
    };
    Some(format!("  multi {multi_id:#06X} placed #{} {} at {},{},{} hue {:#06X}", owner.get(), object.source, object.x,
        object.y, object.z, object.hue))
}

/// The own hue of the placed object `owner`, which its tiles are drawn in unless it is hidden (`HIDDEN_ITEM_HUE`).
fn placed_object_hue(placed: &PlacedObjects, owner: Option<PlacedId>) -> Option<u16> {
    owner.and_then(|owner| placed.get(owner)).map(|object| object.hue)
}

/// The statics of the cell (`x`, `y`) in the order its block draws them (`block_objects`): the multis' parts, the
/// hidden ones only with `show_hidden_parts`, the map statics, then the placed items.
fn describe_static_tiles(
    picking: &mut StaticPickingResources,
    (statics_res, placed): (&StaticsStoreRes, &PlacedObjects),
    tilemeta_res: Option<&TileMetaPackageRes>,
    map_id: u8,
    (x, y): (u16, u16),
    show_hidden_parts: bool,
) -> String {
    let Some(store) = statics_res
        .0
        .get(map_id as usize)
        .and_then(|opt| opt.as_ref())
    else {
        return "Statics: [missing store]".to_string();
    };

    let mut store = store.lock();
    let block_x = x as u32 / 8;
    let block_y = y as u32 / 8;
    let local_x = (x & 0x07) as u8;
    let local_y = (y & 0x07) as u8;
    // A block whose statics cannot be read still draws its placed tiles (`block_objects`): they are listed.
    let block_tiles = store.block_tiles(block_x, block_y);
    let read_error = if block_tiles.is_err() { "\n  [map statics: read error]" } else { "" };
    let block_tiles = block_tiles.unwrap_or_default();

    // The parts, the map statics, then the placed items, the placed tiles in arrival order, each in the hue it is drawn
    // in.
    let placed_tiles = placed.cell_tiles(u32::from(map_id), x, y).filter(|tile| tile.shown(show_hidden_parts))
        .collect::<Vec<_>>();
    let placed_tile =
        |tile: &&PlacedTile| (PackedStaticTile::new(tile.graphic, local_x, local_y, tile.z, tile.hue), Some(tile.owner));
    let mut matches = placed_tiles
        .iter()
        .filter(|tile| tile.part.is_some())
        .map(placed_tile)
        .chain(block_tiles
            .iter()
            .copied()
            .filter(|tile| tile.x_offset() == local_x && tile.y_offset() == local_y)
            .map(|tile| (tile, None)))
        .chain(placed_tiles.iter().filter(|tile| tile.part.is_none()).map(placed_tile))
        .collect::<Vec<_>>();

    if matches.is_empty() {
        return if read_error.is_empty() { "Statics: none" } else { "Statics: [read error]" }.to_string();
    }

    // Top first: by z, and of equal z the later first, since of equals the one drawn later draws on top.
    matches.reverse();
    matches.sort_by_key(|(tile, _)| std::cmp::Reverse(tile.z()));

    let summary = matches
        .iter()
        .take(CURSOR_INSPECT_MAX_STATICS)
        .map(|(tile, owner)| {
            let cell_tile = StaticRenderTile { graphic: tile.graphic, world_x: f32::from(x), world_z: f32::from(y),
                z: tile.z(), hue: tile.hue };
            let is_drawn = owner.is_some() || picking.draws_map_static(cell_tile);
            let route = picking.resolve(tile.graphic, cell_tile.world_x, cell_tile.world_z, cell_tile.z)
                .filter(|_| is_drawn).map(|geometry| geometry.route);
            let own_hue = placed_object_hue(placed, *owner);
            let owner = owner.map_or_else(String::new, |owner| placed_object_label(placed, owner));
            let line = describe_static_tile_line(tilemeta_res, *tile, own_hue, route, picking.art_source());
            format!("  {line}{owner}")
        })
        .collect::<Vec<_>>()
        .join("\n");

    let hidden = matches.len().saturating_sub(CURSOR_INSPECT_MAX_STATICS);
    if hidden > 0 {
        format!("Statics: {}\n{}\n  +{} more{read_error}", matches.len(), summary, hidden)
    } else {
        format!("Statics: {}\n{}{read_error}", matches.len(), summary)
    }
}

/// One line per tile: what it is and the art its graphic is drawn from. `tile` has the hue it is drawn in; `own_hue` is
/// its placed object's own, when it has one. `route` is None for a tile that is not drawn, such as a map static its
/// cell leaves out: a whole tile of swamp on the swamp's land, of Classic art or with an Enhanced picture of its own
/// (`statics_collect::lies_on_drawn_liquid`).
fn describe_static_tile_line(
    tilemeta_res: Option<&TileMetaPackageRes>,
    tile: uocf::classic::statics::PackedStaticTile,
    own_hue: Option<u16>,
    route: Option<StaticArtRoute>,
    art_source: Option<ClientTextureSource>,
) -> String {
    let graphic = tile.graphic;
    // The tile data of the art the tile is drawn with (`TileMetaPackageRes::for_art`).
    let drawn_art = match route {
        Some(StaticArtRoute::CcArt(_)) => Some(ClientTextureSource::Cc),
        Some(StaticArtRoute::EcArt(_) | StaticArtRoute::EcLand(_)) => Some(ClientTextureSource::Ec),
        _ => art_source,
    };
    let package = tilemeta_res.map(|package| package.for_art(drawn_art).as_ref());
    let meta = package.and_then(|package| package.item_tile(graphic as u32));
    let name = meta
        .map(|item| item.name_ascii())
        .filter(|name| !name.is_empty())
        .unwrap_or("<unnamed>");
    let selected_source = match route {
        Some(StaticArtRoute::CcArt(_)) => Some(ClientTextureSource::Cc),
        _ => art_source,
    };
    let renders_wet = !matches!(route, Some(StaticArtRoute::MissingArt)) &&
        static_tile_renders_wet(meta, package, u32::from(graphic), selected_source);
    format_static_tile_line(
        graphic,
        tile.z(),
        (own_hue.unwrap_or(tile.hue), tile.hue),
        name,
        static_tile_is_surface_like(meta, renders_wet),
        route,
    )
}

/// `hue` is the tile's own hue and the hue it is drawn in, which differ for a hidden placed object.
fn format_static_tile_line(
    graphic: u16,
    z: i16,
    (hue, drawn_hue): (u16, u16),
    name: &str,
    is_surface_like: bool,
    route: Option<StaticArtRoute>,
) -> String {
    let mut line = format!("{} z{} {}", graphic, z, shorten_tile_name(name));
    if hue != 0 || drawn_hue != hue {
        line.push_str(&format!(" hue {}", hue));
    }
    if drawn_hue != hue {
        line.push_str(&format!(" (drawn {})", drawn_hue));
    }
    if is_surface_like {
        line.push_str(" surface");
    }
    line.push_str(&format!(": {}", static_route_label(route)));
    line
}

fn static_route_label(route: Option<StaticArtRoute>) -> String {
    match route {
        Some(StaticArtRoute::CcArt(slot)) => format!("cc art {}", slot),
        Some(StaticArtRoute::EcArt(slot)) => format!("ec art {}", slot),
        Some(StaticArtRoute::MissingArt) => "missing art".to_string(),
        Some(StaticArtRoute::EcLand(slot)) => format!("ec land {}", slot),
        None => "not drawn".to_string(),
    }
}

fn shorten_tile_name(name: &str) -> String {
    match name.char_indices().nth(CURSOR_INSPECT_NAME_CHARS) {
        Some((end, _)) => format!("{}{}", &name[..end], CURSOR_INSPECT_NAME_ELLIPSIS),
        None => name.to_string(),
    }
}

/// The source textures of the hovered tile, the Enhanced one that of the item whose picture it shows (`shown_item`),
/// naming only the package slots that are absent.
fn describe_static_tile_sources(
    tex_art_cc_res: Option<&TexArtCcPackageRes>,
    tex_art_ec_res: Option<&TexArtEcPackageRes>,
    tex_land_ec_res: Option<&TexLandEcPackageRes>,
    tilemeta_res: Option<&TileMetaPackageRes>,
    tile: uocf::classic::statics::PackedStaticTile,
    route: Option<StaticArtRoute>,
) -> String {
    let graphic = u32::from(tile.graphic);
    let ec_graphic = u32::from(shown_item(tile.graphic, Some(ClientTextureSource::Ec)));
    let cc_texture_id = tilemeta_res
        .and_then(|meta| meta.0.item_tile(graphic))
        .map(|item| item.cc_texture_id);
    let ec_texture = tilemeta_res.and_then(|meta| meta.0.main_ec_texture_id_with_branch(ec_graphic));
    let cc_art_present = cc_texture_id
        .map(|id| id.saturating_add(CLASSIC_STATIC_ART_ID_OFFSET as u32))
        .and_then(|art_id| tex_art_cc_res.and_then(|package| package.0.present_slot(art_id)))
        .is_some();
    let ec_art_present = tex_art_ec_res.and_then(|package| package.0.present_slot(ec_graphic)).is_some();
    let ec_land_present = match route {
        Some(StaticArtRoute::EcLand(slot)) => tex_land_ec_res.and_then(|package| package.0.present_slot(slot)).is_some(),
        _ => true,
    };

    let mut sources = format!("tex cc {}", cc_texture_id.map_or("?".to_string(), |id| id.to_string()));
    match ec_texture {
        Some((id, branch)) => sources.push_str(&format!(" ec {} ({})", id, branch)),
        None => sources.push_str(" ec ?"),
    }
    let missing: Vec<&str> = [
        (cc_art_present, "cc art"),
        (ec_art_present, "ec art"),
        (ec_land_present, "ec land"),
    ]
    .into_iter()
    .filter_map(|(present, label)| (!present).then_some(label))
    .collect();
    if !missing.is_empty() {
        sources.push_str(&format!("; no {}", missing.join(", ")));
    }
    sources
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_static_line_names_only_what_applies() {
        assert_eq!(
            format_static_tile_line(1826, 7, (0, 0), "stone wall", false, Some(StaticArtRoute::CcArt(18210))),
            "1826 z7 stone wall: cc art 18210",
        );
        assert_eq!(
            format_static_tile_line(6039, -5, (33, 33), "water", true, Some(StaticArtRoute::EcLand(12))),
            "6039 z-5 water hue 33 surface: ec land 12",
        );
        assert_eq!(format_static_tile_line(1, 0, (0, 0), "x", false, None), "1 z0 x: not drawn");
        // A hidden placed object: its own hue, and the hue it is drawn in.
        assert_eq!(format_static_tile_line(2512, 0, (33, 910), "apple", false, None),
            "2512 z0 apple hue 33 (drawn 910): not drawn");
        assert_eq!(format_static_tile_line(2512, 0, (0, 910), "apple", false, None),
            "2512 z0 apple hue 0 (drawn 910): not drawn");
    }

    #[test]
    fn long_names_are_cut_on_a_character_boundary() {
        let long = "a very long tile name that would overflow";
        let shortened = shorten_tile_name(long);
        assert_eq!(shortened.chars().count(), CURSOR_INSPECT_NAME_CHARS + CURSOR_INSPECT_NAME_ELLIPSIS.len());
        assert!(shortened.ends_with(CURSOR_INSPECT_NAME_ELLIPSIS));
        assert_eq!(shorten_tile_name("short"), "short");
        assert_eq!(shorten_tile_name(&"\u{e8}".repeat(CURSOR_INSPECT_NAME_CHARS + 1)).chars().count(),
            CURSOR_INSPECT_NAME_CHARS + CURSOR_INSPECT_NAME_ELLIPSIS.len());
    }

    /// The swamp tile 0x3236 names the Enhanced texture of 0x3241, whose picture it shows (`shown_item`), and its own
    /// Classic one.
    #[test]
    #[ignore = "requires current canonical packages in DYNAMAPPER_TEST_PACKAGES"]
    fn canonical_a_static_names_the_enhanced_texture_it_shows() {
        const TEAL_SWAMP: u16 = 0x3236;
        const SWAMP: u16 = 0x3241;
        let root = std::path::PathBuf::from(std::env::var_os("DYNAMAPPER_TEST_PACKAGES")
            .expect("set DYNAMAPPER_TEST_PACKAGES to the matching current package directory"));
        let meta = TileMetaPackageRes::new(std::sync::Arc::new(
            udd_assets::tilemeta::TileMetaPackage::load(root.join("tilemeta.uddp")).unwrap())).unwrap();
        let texture = |graphic: u16| meta.0.main_ec_texture_id_with_branch(graphic.into()).expect("a texture");
        assert_ne!(texture(TEAL_SWAMP), texture(SWAMP));
        let (shown, branch) = texture(SWAMP);
        for graphic in [TEAL_SWAMP, SWAMP] {
            let classic = meta.0.item_tile(graphic.into()).unwrap().cc_texture_id;
            let tile = PackedStaticTile::new(graphic, 0, 0, 0, 0);
            let sources = describe_static_tile_sources(None, None, None, Some(&meta), tile, None);
            assert!(sources.starts_with(&format!("tex cc {classic} ec {shown} ({branch})")), "{graphic:#x}: {sources}");
        }
    }

    /// A picked part names its multi, by its definition's id and its placed id, with its anchor and hue; an item's
    /// tile and a map static's add nothing.
    #[test]
    fn a_picked_part_names_its_multi() {
        use crate::world::multis::MultiPart;
        use crate::world::placed::tests::{definitions, item, multi, store_of_map_with, HOUSE};
        use crate::world::placed::PlacedObject;
        const MAP_CELLS: u32 = 64;
        const ITEM_COUNT: u32 = 2;
        let parts = vec![MultiPart { item_id: 1, x: 0, y: 0, z: 0, drawn: true }];
        let mut placed = store_of_map_with(MAP_CELLS, ITEM_COUNT, Some(definitions(parts)));
        let house = placed.place(PlacedObject { hue: 0x0021, ..multi(0, 10, 12, 5, HOUSE) }).unwrap();
        let apple = placed.place(item(0, 10, 12, 5, 1)).unwrap();
        assert_eq!(placed_multi_line(&placed, Some(house)).as_deref(),
            Some(format!("  multi 0x0064 placed #{} control at 10,12,5 hue 0x0021", house.get()).as_str()));
        assert_eq!(placed_multi_line(&placed, Some(apple)), None);
        assert_eq!(placed_multi_line(&placed, None), None);
        placed.remove(house).unwrap();
        assert_eq!(placed_multi_line(&placed, Some(house)), None, "a multi gone names nothing");
    }
}
