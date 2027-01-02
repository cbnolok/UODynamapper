//! The Effects window: plays the spells of `Spells.kdl` (`world::spells`), the items that have an effect in the effects
//! package and the particle effects there, as the control channel does (`ActiveEffects::play`). The player casts them;
//! the target is the player, or a cell or a placed mobile that is clicked.
//!
//! An effect goes on after the window closes, but none is repeated any more; those of another map are taken away by
//! `render::effects::requests`, and the window forgets them, the target and the repeating with them.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use color_eyre::eyre;
use effect_player::resolve::{ResolveContext, resolve};
use udd_assets::EffectsEcPackage;
use udd_assets::tilemeta::TileMetaPackage;

use crate::app::background::{Priority, Task, TaskPoll, background_pool};
use crate::content::{EffectsEcPathRes, TileMetaPackageRes};
use crate::input::cursor_controls::{WorldPointer, sys_teleport_on_click};
use crate::input::input_actions::{ActionCloseActiveDialog, ActionToggleEffectsDialog};
use crate::prelude::*;
use crate::render::effects::load::{EffectAssetsState, effect_style};
use crate::render::effects::requests::{ActiveEffects, EffectHandle, MAX_ACTIVE_EFFECTS, PlayOptions};
use crate::render::picking::hovered_mobile::PlacedMobilesInView;
use crate::render::statics::static_source::StaticArtSourceState;
use crate::render::view::camera::UiCameraResource;
use crate::ui::dialogs;
use crate::world::effect_package::EffectPackage;
use crate::world::effect_request::{
    EFFECT_TICK, EffectDisplay, EffectEnd, EffectKind, EffectObject, EffectRequest, EffectShow, EffectStyle, FrameForm,
    resolve_request,
};
use crate::world::placed::{PlacedId, PlacedObjects, PlacedObjectsRes};
use crate::world::player::Player;
use crate::world::spells::{Spells, spell_requests};

const WINDOW_DEFAULT_POS: [f32; 2] = [40.0, 60.0];
const WINDOW_DEFAULT_WIDTH: f32 = 440.0;
const SECTION_SPACING: f32 = 8.0;
/// The height of the list, and the most of the screen's height it takes in a small window.
const LIST_HEIGHT: f32 = 260.0;
const LIST_SCREEN_SHARE: f32 = 0.35;
const SEARCH_WIDTH: f32 = 160.0;

const REPEAT_SECS_DEFAULT: f32 = 2.0;
const REPEAT_SECS_MIN: f32 = 0.2;
const REPEAT_SECS_MAX: f32 = 60.0;
const REPEAT_SECS_DRAG_SPEED: f32 = 0.05;
/// How long an item of the list of effects shows, in `EFFECT_TICK`s: the frames of one that does not animate would be
/// gone at once.
const ITEM_TICKS: u8 = 60;
/// The speed of a flight until another is set, that of the spells in `Spells.kdl`.
const FLIGHT_SPEED: u8 = 5;

const TABS: [(&str, Tab, &str); 3] = [
    ("Spells", Tab::Spells, "The spells of the runtime spec effects/Spells.kdl."),
    ("Effects", Tab::Effects, "The items that have particles of their own in the Enhanced Client's package, besides \
        their frames."),
    ("Particle Effects", Tab::Parteffects, "The particle effects a server can name, of the Enhanced Client's package. \
        \"Loops\": without a duration it plays until Clear."),
];
const KINDS: [(&str, EffectKind, &str); 4] = [
    ("On the target", EffectKind::OnObject, "It follows a mobile, and stays on a cell."),
    ("Where it stands", EffectKind::AtCell, "At the cell of the target, where it stays."),
    ("Flying to it", EffectKind::Moving, "From the player to the target, always as its effect."),
    ("Lightning", EffectKind::Lightning, "A lightning that strikes the target."),
];

const SEARCH_TIP: &str = "Rows that hold all these words: a part of a name, a number, a school.";
const TARGET_PLAYER_TIP: &str = "The effects play on the player.";
const TARGET_CELL_TIP: &str =
    "The next click on the land sets the cell. That click does nothing else, and Escape closes the window instead.";
const TARGET_MOBILE_TIP: &str = "The next click on a placed mobile sets it, also through a wall or a roof. That click \
    does nothing else, and Escape closes the window instead.";
const REPEAT_TIP: &str = "Play starts it. It ends when this is unchecked, with Clear, and when the window closes.";
const CLEAR_TIP: &str = "Takes away what this window has played, and stops repeating.";
const EFFECT_TIP: &str = "The animated item whose frames play, 0 for none.";
const PARTEFFECT_TIP: &str = "As effect packets number it. 0: the effect's own particles, if it has any.";
const DURATION_TIP: &str = "In ticks of 50 ms. 0: the frames play once, and particles until they end by themselves.";
const HUE_TIP: &str = "The hue the frames are drawn with, 0 for none. An effect packet has it one lower.";
const RENDER_MODE_TIP: &str = "How the frames of the effect blend with the world, as the Classic Client numbers it.";

const READING_PACKAGE: &str = "Reading the effects package...";
const NO_PACKAGE: &str = "There is no effects package (effects_ec.uddp).";
const PACKAGE_FAILED: &str = "The effects package (effects_ec.uddp) did not load; the log says why.";

pub struct EffectsDialogPlugin {
    pub registered_by: &'static str,
}
impl_tracked_plugin!(EffectsDialogPlugin);

impl Plugin for EffectsDialogPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        app.init_resource::<EffectsDialogState>()
            .add_observer(sys_effects_dialog_toggle)
            .add_observer(sys_effects_dialog_close)
            // After what a click does otherwise, which leaves this one alone (`waits_for_click`).
            .add_systems(Update, sys_pick_target.after(sys_teleport_on_click)
                .run_if(in_state(AppState::InGame).and_then(waits_for_click)))
            .add_systems(EguiPrimaryContextPass, sys_render_effects_dialog.run_if(in_state(AppState::InGame)));
    }
}

fn sys_effects_dialog_toggle(_trigger: On<ActionToggleEffectsDialog>, mut state: ResMut<EffectsDialogState>) {
    log_system_add_one_shot::<EffectsDialogPlugin>("Observer", "ActionToggleEffectsDialog", fname!());
    let open = !state.open;
    state.set_open(open);
}

fn sys_effects_dialog_close(_trigger: On<ActionCloseActiveDialog>, mut state: ResMut<EffectsDialogState>) {
    log_system_add_one_shot::<EffectsDialogPlugin>("Observer", "ActionCloseActiveDialog", fname!());
    state.set_open(false);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Spells,
    Effects,
    Parteffects,
}

/// What the effects play on, and where a flight ends.
#[derive(Clone, Copy, Default, PartialEq)]
enum Target {
    #[default]
    Player,
    /// `None` until a cell is clicked.
    Cell(Option<UOVec4>),
    /// `None` until a placed mobile is clicked.
    Mobile(Option<PlacedId>),
}

impl Target {
    /// `None` before one is picked, and when it is gone or on another map than the `player`.
    fn end(self, player: UOVec4, placed: &PlacedObjects) -> Option<EffectEnd> {
        match self {
            Self::Player => Some(EffectEnd::player(player)),
            Self::Cell(cell) => cell.filter(|cell| cell.m == player.m).map(EffectEnd::cell),
            Self::Mobile(id) => EffectEnd::placed_mobile(placed, id?, player.m),
        }
    }
}

/// A row of a list.
#[derive(Debug)]
struct Row {
    /// The spell's, the item's, or the particle effect's as packets number it.
    id: u16,
    text: String,
    /// `text` in lower case, for the search.
    searched: String,
    /// Its particles never end by themselves.
    loops: bool,
}

impl Row {
    fn new(id: u16, text: String, loops: bool) -> Self {
        Self { id, searched: text.to_lowercase(), text, loops }
    }
}

fn spell_rows(spells: &Spells) -> Vec<Row> {
    spells.0.iter()
        .map(|spell| Row::new(spell.id, format!("{}  {}  ({})", spell.id, spell.name, spell.school), false))
        .collect()
}

/// The rows that hold every word of `search`, whatever its case.
fn rows_found<'a>(rows: &'a [Row], search: &str) -> Vec<&'a Row> {
    let search = search.to_lowercase();
    rows.iter().filter(|row| search.split_whitespace().all(|word| row.searched.contains(word))).collect()
}

/// The effects package and its rows.
struct PackageRows {
    package: EffectPackage,
    /// The items that have an effect.
    effects: Vec<Row>,
    /// The particle effects, the entries of the collection.
    parteffects: Vec<Row>,
}

impl PackageRows {
    fn load(path: &Path, tilemeta: Option<&TileMetaPackage>) -> eyre::Result<Self> {
        Ok(Self::of(EffectsEcPackage::load(path)?, tilemeta))
    }

    fn of(package: EffectsEcPackage, tilemeta: Option<&TileMetaPackage>) -> Self {
        // What an entry plays: the names of its systems, and whether one loops.
        let particles = |first: u32, count: u32| {
            let parts = resolve(&package, package.list(first, count), &ResolveContext::default());
            let mut names: Vec<&str> = parts.iter().map(|part| system_label(&package, part.variant.system)).collect();
            names.sort_unstable();
            names.dedup();
            let names = if names.is_empty() { "no particles".to_owned() } else { names.join(", ") };
            (names, parts.iter().any(|part| part.variant.looping))
        };
        let parteffects = package.collection().iter().filter_map(|record| {
            let id = u16::try_from(record.collection_id).ok()?.checked_add(1)?;
            let (names, loops) = particles(record.list_first, record.list_count);
            Some(Row::new(id, format!("{id}  {names}{}", if loops { "  (loops)" } else { "" }), loops))
        });
        let effects = package.tileart().iter().filter_map(|record| {
            let id = u16::try_from(record.tile_id).ok()?;
            let (names, loops) = particles(record.list_first, record.list_count);
            let item_name = tilemeta.and_then(|tilemeta| tilemeta.item_tile(record.tile_id))
                .map(|tile| tile.name_ascii());
            Some(Row::new(id, format!("{id:#06X}  {id}  {}  ({names})", item_name.unwrap_or_default().trim()), loops))
        });
        let (effects, parteffects) = (effects.collect(), parteffects.collect());
        Self { package: EffectPackage::new(package), effects, parteffects }
    }
}

/// The name of the file of `system`, without its folder and extension.
fn system_label(package: &EffectsEcPackage, system: u32) -> &str {
    let name = package.system_name(system);
    Path::new(name).file_stem().and_then(|stem| stem.to_str()).unwrap_or(name)
}

/// The rows of the package, read in the background from the first time the window is open.
#[derive(Default)]
enum PackageState {
    #[default]
    NotAsked,
    Loading(Task<eyre::Result<PackageRows>>),
    Ready(PackageRows),
    /// There is no package.
    Missing,
    /// There is one, but its tables cannot be read.
    Failed,
}

impl PackageState {
    /// Starts the load, and takes over what it loaded.
    fn load(&mut self, path: Option<&EffectsEcPathRes>, tilemeta: Option<&TileMetaPackageRes>) {
        match self {
            Self::NotAsked => {
                let Some(EffectsEcPathRes(path)) = path else { return };
                let tilemeta = tilemeta.map(|tilemeta| Arc::clone(&tilemeta.0));
                *self = path.clone().map_or(Self::Missing, |path| {
                    let job = move || PackageRows::load(&path, tilemeta.as_deref());
                    Self::Loading(background_pool().spawn(Priority::Ahead, "names of the effects", job))
                });
            }
            Self::Loading(task) => *self = match task.poll() {
                TaskPoll::Pending => return,
                TaskPoll::Ready(Ok(rows)) => Self::Ready(rows),
                TaskPoll::Ready(Err(error)) => {
                    console_logger::one(LogSev::Error, LogAbout::Renderer,
                        &format!("The Effects window lists no effects of the package: {error:#}"));
                    Self::Failed
                }
                // The panic has been logged.
                TaskPoll::Failed => Self::Failed,
            },
            Self::Ready(_) | Self::Missing | Self::Failed => {}
        }
    }

    fn rows(&self) -> Option<&PackageRows> {
        match self {
            Self::Ready(rows) => Some(rows),
            _ => None,
        }
    }

    fn is_loading(&self) -> bool {
        matches!(self, Self::NotAsked | Self::Loading(_))
    }

    /// Why rows are missing, or why none plays: its textures load apart from the rows, as `assets`.
    fn trouble(&self, assets: &EffectAssetsState) -> Option<&'static str> {
        match (self, assets) {
            (Self::Failed, _) | (_, EffectAssetsState::Failed) => Some(PACKAGE_FAILED),
            (Self::Missing, _) => Some(NO_PACKAGE),
            (Self::NotAsked | Self::Loading(_), _) => Some(READING_PACKAGE),
            (Self::Ready(_), _) => None,
        }
    }
}

/// What the window has played, and when it does again.
#[derive(Default)]
struct Played {
    /// Those that may still play: past `MAX_ACTIVE_EFFECTS` the older ones are gone.
    handles: Vec<EffectHandle>,
    /// The time to the next play while they repeat.
    next_in: Option<Duration>,
}

impl Played {
    fn play(&mut self, requests: &[(Duration, EffectRequest)], active: &mut ActiveEffects) {
        self.handles.extend(requests.iter()
            .map(|&(delay, request)| active.play(request, PlayOptions { delay, ..default() })));
        let gone = self.handles.len().saturating_sub(MAX_ACTIVE_EFFECTS);
        self.handles.drain(..gone);
    }

    fn take_away(&mut self, active: &mut ActiveEffects) {
        self.handles.drain(..).for_each(|handle| {
            active.remove(handle);
        });
    }

    /// Lets the time pass; whether they are to be played again, which they are each `interval` from then on.
    fn is_due(&mut self, elapsed: Duration, interval: Duration) -> bool {
        let Some(left) = &mut self.next_in else { return false };
        *left = left.saturating_sub(elapsed);
        let due = left.is_zero();
        if due {
            *left = interval;
        }
        due
    }
}

#[derive(Resource)]
pub struct EffectsDialogState {
    pub open: bool,
    tab: Tab,
    search: String,
    /// The spell chosen, by its id.
    spell: Option<u16>,
    /// What the other tabs play. Its map and its ends are set when it is played (`aimed`).
    fields: EffectRequest,
    target: Target,
    repeats: bool,
    repeat_secs: f32,
    played: Played,
    /// The map the player was on when the window was last shown.
    map_id: Option<u8>,
    /// Filled when the window first shows.
    spells: Vec<Row>,
    package: PackageState,
}

impl Default for EffectsDialogState {
    fn default() -> Self {
        let fields = EffectRequest {
            kind: EffectKind::OnObject,
            speed: FLIGHT_SPEED,
            ..EffectRequest::fixed(0, 0, EffectEnd::default())
        };
        Self {
            open: false,
            tab: Tab::default(),
            search: String::new(),
            spell: None,
            fields,
            target: Target::default(),
            repeats: false,
            repeat_secs: REPEAT_SECS_DEFAULT,
            played: Played::default(),
            map_id: None,
            spells: Vec::new(),
            package: PackageState::default(),
        }
    }
}

impl EffectsDialogState {
    fn set_open(&mut self, open: bool) {
        self.open = open;
        if !open {
            self.played.next_in = None;
        }
    }

    /// On another map than before, the target and what the window has played are gone.
    fn keep_to(&mut self, map_id: u8) {
        if self.map_id.replace(map_id).is_some_and(|last| last != map_id) {
            self.played = Played::default();
            self.target = Target::default();
        }
    }

    fn rows(&self) -> &[Row] {
        let package = self.package.rows();
        match self.tab {
            Tab::Spells => &self.spells,
            Tab::Effects => package.map_or(&[], |package| &package.effects),
            Tab::Parteffects => package.map_or(&[], |package| &package.parteffects),
        }
    }

    /// Chooses the row `id` of the tab.
    fn choose(&mut self, id: u16) {
        let fields = &mut self.fields;
        match self.tab {
            Tab::Spells => self.spell = Some(id),
            Tab::Effects => (fields.effect, fields.parteffect, fields.duration) = (id, 0, ITEM_TICKS),
            Tab::Parteffects => (fields.effect, fields.parteffect, fields.duration) = (0, id, 0),
        }
    }

    fn is_chosen(&self, id: u16) -> bool {
        match self.tab {
            Tab::Spells => self.spell == Some(id),
            Tab::Effects => self.fields.effect == id,
            Tab::Parteffects => self.fields.parteffect == id,
        }
    }

    /// The name of what Play plays, which the list need not show: another tab or a search can hide it, and the fields
    /// take any number.
    fn chosen(&self) -> Option<String> {
        let text = |rows: &[Row], id: u16| rows.iter().find(|row| row.id == id).map(|row| row.text.clone());
        if self.tab == Tab::Spells {
            return text(&self.spells, self.spell?);
        }
        let EffectRequest { kind, effect, parteffect, .. } = self.fields;
        if kind == EffectKind::Lightning {
            return Some("Lightning".to_owned());
        }
        let (effects, parteffects) =
            self.package.rows().map_or((&[][..], &[][..]), |rows| (&rows.effects[..], &rows.parteffects[..]));
        let mut names = Vec::new();
        if effect != 0 {
            names.push(format!("Effect {}", text(effects, effect).unwrap_or_else(|| format!("{effect:#06X}"))));
        }
        if parteffect != 0 {
            let name = text(parteffects, parteffect).unwrap_or_else(|| parteffect.to_string());
            names.push(format!("Particle effect {name}"));
        }
        (!names.is_empty()).then(|| names.join("; "))
    }

    /// What Play plays, each with the time it waits: nothing without a choice and a target.
    fn requests(&self, spells: &Spells, player: UOVec4, placed: &PlacedObjects) -> Vec<(Duration, EffectRequest)> {
        let Some(target) = self.target.end(player, placed) else { return Vec::new() };
        let caster = EffectEnd::player(player);
        match self.tab {
            Tab::Spells => {
                let spell = self.spell.and_then(|id| spells.get(id));
                spell.map_or_else(Vec::new, |spell| spell_requests(spell, player.m, caster, target))
            }
            Tab::Effects | Tab::Parteffects => {
                let names_one = self.fields.effect != 0 || self.fields.parteffect != 0;
                (names_one || self.fields.kind == EffectKind::Lightning)
                    .then(|| (Duration::ZERO, aimed(&self.fields, player.m, caster, target)))
                    .into_iter().collect()
            }
        }
    }

    /// Whether one of the `requests` plays until it is cleared, so that it has to go before it is played again.
    fn never_ends(&self, requests: &[(Duration, EffectRequest)]) -> bool {
        let loops = |parteffect: u16| {
            let rows = self.package.rows().map_or(&[][..], |package| &package.parteffects);
            rows.iter().any(|row| row.id == parteffect && row.loops)
        };
        requests.iter().any(|(_, request)| match request.kind {
            // The flight itself ends, whatever it shows.
            EffectKind::Moving => request.ends_in_explosion() && loops(request.explode_parteffect),
            _ => request.duration == 0 && loops(request.parteffect),
        })
    }

    fn play(&mut self, requests: &[(Duration, EffectRequest)], active: &mut ActiveEffects) {
        if self.never_ends(requests) {
            self.played.take_away(active);
        }
        self.played.play(requests, active);
        self.played.next_in = self.repeats.then(|| self.interval());
    }

    fn interval(&self) -> Duration {
        Duration::from_secs_f32(self.repeat_secs.clamp(REPEAT_SECS_MIN, REPEAT_SECS_MAX))
    }
}

/// `fields` from the `caster` to the `target`, or on the `target`.
fn aimed(fields: &EffectRequest, map_id: u8, caster: EffectEnd, target: EffectEnd) -> EffectRequest {
    let place = EffectEnd { object: None, ..target };
    let (kind, source, target) = match fields.kind {
        EffectKind::Moving => (EffectKind::Moving, caster, target),
        EffectKind::OnObject if target.object.is_some() => (EffectKind::OnObject, target, target),
        EffectKind::OnObject | EffectKind::AtCell => (EffectKind::AtCell, place, place),
        EffectKind::Lightning => (EffectKind::Lightning, target, target),
    };
    EffectRequest { kind, map_id, source, target, ..*fields }
}

/// Whether the next click on the world is the window's, and does nothing else.
pub(crate) fn waits_for_click(state: Res<EffectsDialogState>) -> bool {
    state.open && matches!(state.target, Target::Cell(None) | Target::Mobile(None))
}

/// Takes the cell or the mobile that is clicked.
fn sys_pick_target(
    mut state: ResMut<EffectsDialogState>,
    mut pointer: WorldPointer,
    mobiles: PlacedMobilesInView,
) {
    let picked = match state.target {
        Target::Mobile(_) => pointer.clicked().and_then(|at| mobiles.at(at)).map(|id| Target::Mobile(Some(id))),
        _ => pointer.clicked_cell().map(|cell| Target::Cell(Some(cell))),
    };
    if let Some(target) = picked {
        state.target = target;
    }
}

/// A button of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressed {
    Play,
    Clear,
    ShowParticles,
}

#[allow(clippy::too_many_arguments)]
fn sys_render_effects_dialog(
    mut egui_contexts: EguiContexts,
    egui_ui_camera: Res<UiCameraResource>,
    mut state: ResMut<EffectsDialogState>,
    mut settings: ResMut<Settings>,
    mut active: ResMut<ActiveEffects>,
    time: Res<Time>,
    spells: Res<Spells>,
    placed: Res<PlacedObjectsRes>,
    source_state: Res<StaticArtSourceState>,
    assets: Res<EffectAssetsState>,
    package_path: Option<Res<EffectsEcPathRes>>,
    tilemeta: Option<Res<TileMetaPackageRes>>,
    player_q: Query<&Player>,
) {
    if !state.open {
        return;
    }
    let Some(ctx) = dialogs::get_egui_context_ready_mut(&mut egui_contexts, &egui_ui_camera) else {
        return;
    };
    let Some(player) = player_q.single().ok().and_then(|player| player.current_pos) else {
        return;
    };
    let state = &mut *state;
    state.keep_to(player.m);
    state.package.load(package_path.as_deref(), tilemeta.as_deref());
    if state.spells.is_empty() {
        state.spells = spell_rows(&spells);
    }

    let mut window_open = true;
    let mut pressed = None;
    egui::Window::new(format!("Effects [{:?}]", settings.keybindings.effects))
        .default_pos(WINDOW_DEFAULT_POS)
        .default_width(WINDOW_DEFAULT_WIDTH)
        .open(&mut window_open)
        // It may take the whole height, takes what its rows need and scrolls where that is more.
        .min_height(ctx.content_rect().height())
        .resizable([true, false])
        .show(ctx, |ui| egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            pressed = lists(ui, state, &assets);
            ui.separator();
            target_choice(ui, state, player, &placed.0);
            let requests = state.requests(&spells, player, &placed.0);
            pressed = pressed.or(play_buttons(ui, state, !requests.is_empty()));
            if let Some(style) = effect_style(&settings, &source_state) {
                pressed = pressed.or(what_shows(ui, state, &assets, &requests, style));
            }
            ui.collapsing("All fields", |ui| match state.tab {
                Tab::Spells => fields_of_steps(ui, &requests),
                Tab::Effects | Tab::Parteffects => edit_fields(ui, &mut state.fields),
            });
        }));

    let due = state.played.is_due(time.delta(), state.interval());
    match pressed {
        Some(Pressed::ShowParticles) => settings.world_rendering.effect_display = EffectDisplay::Particles,
        Some(Pressed::Clear) => {
            state.played.take_away(&mut active);
            state.played.next_in = None;
        }
        _ if due || pressed == Some(Pressed::Play) => {
            let requests = state.requests(&spells, player, &placed.0);
            state.play(&requests, &mut active);
        }
        _ => {}
    }
    if !window_open {
        state.set_open(false);
    }
}

/// The tabs, the search and the rows it leaves, of which only those in view are laid out.
fn lists(ui: &mut egui::Ui, state: &mut EffectsDialogState, assets: &EffectAssetsState) -> Option<Pressed> {
    ui.horizontal_wrapped(|ui| {
        for (label, tab, tip) in TABS {
            ui.selectable_value(&mut state.tab, tab, label).on_hover_text(tip);
        }
        ui.separator();
        ui.label("Search:");
        ui.add(egui::TextEdit::singleline(&mut state.search).desired_width(SEARCH_WIDTH)).on_hover_text(SEARCH_TIP);
    });

    if state.tab != Tab::Spells {
        if let Some(trouble) = state.package.trouble(assets) {
            ui.weak(trouble);
        }
        state.package.rows()?;
    }
    let rows = rows_found(state.rows(), &state.search);
    ui.weak(format!("{} of {}. A double click plays.", rows.len(), state.rows().len()));

    let mut clicked = None;
    let mut double_clicked = false;
    let list_height = LIST_HEIGHT.min(ui.ctx().content_rect().height() * LIST_SCREEN_SHARE);
    let row_height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        // Each tab keeps its place.
        .id_salt(state.tab as usize)
        .max_height(list_height)
        .min_scrolled_height(list_height)
        .auto_shrink(false)
        .show_rows(ui, row_height, rows.len(), |ui, shown| {
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                for row in &rows[shown] {
                    let label = egui::Button::selectable(state.is_chosen(row.id), row.text.as_str()).truncate();
                    let response = ui.add(label.min_size(egui::vec2(0.0, row_height)));
                    if response.clicked() {
                        clicked = Some(row.id);
                        double_clicked = response.double_clicked();
                    }
                }
            });
        });
    if let Some(id) = clicked {
        state.choose(id);
    }
    double_clicked.then_some(Pressed::Play)
}

fn target_choice(ui: &mut egui::Ui, state: &mut EffectsDialogState, player: UOVec4, placed: &PlacedObjects) {
    let target = &mut state.target;
    ui.horizontal_wrapped(|ui| {
        ui.label("Target:");
        if ui.selectable_label(*target == Target::Player, "Player").on_hover_text(TARGET_PLAYER_TIP).clicked() {
            *target = Target::Player;
        }
        let is_cell = matches!(target, Target::Cell(_));
        if ui.selectable_label(is_cell, "Next click on the ground").on_hover_text(TARGET_CELL_TIP).clicked() {
            *target = Target::Cell(None);
        }
        let is_mobile = matches!(target, Target::Mobile(_));
        if ui.selectable_label(is_mobile, "Next click on a mobile").on_hover_text(TARGET_MOBILE_TIP).clicked() {
            *target = Target::Mobile(None);
        }
    });
    ui.weak(target_text(*target, player, placed));
}

fn target_text(target: Target, player: UOVec4, placed: &PlacedObjects) -> String {
    match (target, target.end(player, placed)) {
        (Target::Player, _) => "On the player".to_owned(),
        (Target::Cell(_), Some(EffectEnd { x, y, z, .. })) => format!("At {x}, {y}, {z}"),
        (Target::Cell(_), None) => "Click on the ground to set the target".to_owned(),
        (Target::Mobile(_), Some(EffectEnd { x, y, z, .. })) => format!("On the mobile at {x}, {y}, {z}"),
        (Target::Mobile(None), None) => "Click on a placed mobile to set the target".to_owned(),
        (Target::Mobile(Some(_)), None) => "The mobile is gone".to_owned(),
    }
}

fn play_buttons(ui: &mut egui::Ui, state: &mut EffectsDialogState, can_play: bool) -> Option<Pressed> {
    let mut pressed = None;
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(can_play, egui::Button::new("Play")).clicked() {
            pressed = Some(Pressed::Play);
        }
        if ui.checkbox(&mut state.repeats, "Repeat every").on_hover_text(REPEAT_TIP).changed() && !state.repeats {
            state.played.next_in = None;
        }
        ui.add(egui::DragValue::new(&mut state.repeat_secs).range(REPEAT_SECS_MIN..=REPEAT_SECS_MAX)
            .speed(REPEAT_SECS_DRAG_SPEED).suffix(" s")).on_hover_text(REPEAT_TIP);
        if ui.button("Clear").on_hover_text(CLEAR_TIP).clicked() {
            pressed = Some(Pressed::Clear);
        }
    });
    pressed
}

/// The name of what Play plays, a line for each of its `requests`, and what keeps particles from showing.
fn what_shows(
    ui: &mut egui::Ui,
    state: &EffectsDialogState,
    assets: &EffectAssetsState,
    requests: &[(Duration, EffectRequest)],
    style: EffectStyle,
) -> Option<Pressed> {
    ui.add_space(SECTION_SPACING);
    if let Some(chosen) = state.chosen() {
        ui.add(egui::Label::new(egui::RichText::new(chosen).strong()).truncate());
    }
    if state.package.is_loading() {
        ui.weak(READING_PACKAGE);
        return None;
    }
    let package = state.package.rows().filter(|_| !assets.plays_none()).map(|rows| &rows.package);
    for (delay, request) in requests {
        ui.label(show_text(*delay, request, resolve_request(request, style, package)));
    }
    if !style.enhanced_art {
        ui.weak("Classic frames: the world is drawn with the Classic art");
        return None;
    }
    // The other tabs say it above their list.
    if let Some(trouble) = state.package.trouble(assets).filter(|_| state.tab == Tab::Spells) {
        ui.weak(trouble);
    }
    let with_particles = EffectStyle { display: EffectDisplay::Particles, ..style };
    let hides_particles = requests.iter().any(|(_, request)| {
        let particles = |style| resolve_request(request, style, package).particles;
        particles(style) != particles(with_particles)
    });
    let mut pressed = None;
    if hides_particles {
        ui.horizontal_wrapped(|ui| {
            ui.weak("Frames alone: \"Show Effects As\" is \"Animation Frames\"");
            pressed = ui.button("Show Particle Effects").clicked().then_some(Pressed::ShowParticles);
        });
    }
    pressed
}

/// "After 1 s: particles flying to the mobile, then an explosion".
fn show_text(delay: Duration, request: &EffectRequest, show: EffectShow) -> String {
    let when = if delay.is_zero() { "At once".to_owned() } else { format!("After {} s", delay.as_secs_f32()) };
    let frames = show.frames.map(|form| match form {
        FrameForm::Item(item) => format!("the frames of effect {item:#06X}"),
        FrameForm::Lightning => "the Classic lightning".to_owned(),
    });
    let what = match (frames, show.particles) {
        (None, None) => "nothing".to_owned(),
        (None, Some(_)) => "particles".to_owned(),
        (Some(frames), None) => frames,
        (Some(frames), Some(_)) => format!("particles over {frames}"),
    };
    let object = |end: EffectEnd| match end.object {
        Some(EffectObject::Player) => "the player",
        Some(EffectObject::Placed(_)) => "the mobile",
        None => "the cell",
    };
    let place = match request.kind {
        EffectKind::Moving => format!("flying to {}", object(request.target)),
        _ => format!("on {}", object(request.source)),
    };
    let after = match request {
        EffectRequest { kind: EffectKind::Moving, returns: true, .. } => ", and back",
        EffectRequest { kind: EffectKind::Moving, explodes: true, .. } => ", then an explosion",
        _ => "",
    };
    format!("{when}: {what} {place}{after}")
}

/// The numbers of a spell's steps.
fn fields_of_steps(ui: &mut egui::Ui, requests: &[(Duration, EffectRequest)]) {
    egui::Grid::new("effects_steps").striped(true).show(ui, |ui| {
        for heading in ["Effect", "Particle effect", "Duration", "Speed", "Hue", "Blending", "Explosion"] {
            ui.weak(heading);
        }
        ui.end_row();
        for (_, request) in requests {
            ui.label(format!("{:#06X}", request.effect));
            let numbers = [request.parteffect, request.duration.into(), request.speed.into(), request.hue,
                request.render_mode.into(), request.explode_parteffect];
            for number in numbers {
                ui.label(number.to_string());
            }
            ui.end_row();
        }
    });
}

/// An item's number as it is typed, with or without the prefix that the field shows.
fn parse_item(text: &str) -> Option<f64> {
    let text = text.trim();
    u32::from_str_radix(dialogs::hex_digits(text).unwrap_or(text), dialogs::HEX_RADIX).ok().map(f64::from)
}

fn edit_fields(ui: &mut egui::Ui, fields: &mut EffectRequest) {
    ui.horizontal_wrapped(|ui| {
        for (label, kind, tip) in KINDS {
            ui.selectable_value(&mut fields.kind, kind, label).on_hover_text(tip);
        }
    });
    egui::Grid::new("effects_fields").num_columns(4).show(ui, |ui| {
        ui.label("Effect").on_hover_text(EFFECT_TIP);
        ui.add(egui::DragValue::new(&mut fields.effect).hexadecimal(4, false, true).prefix("0x")
            .custom_parser(parse_item)).on_hover_text(EFFECT_TIP);
        ui.label("Particle Effect").on_hover_text(PARTEFFECT_TIP);
        ui.add(egui::DragValue::new(&mut fields.parteffect)).on_hover_text(PARTEFFECT_TIP);
        ui.end_row();
        ui.label("Duration").on_hover_text(DURATION_TIP);
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut fields.duration)).on_hover_text(DURATION_TIP);
            ui.weak(format!("{} s", (EFFECT_TICK * fields.duration.into()).as_secs_f32()));
        });
        ui.label("Hue").on_hover_text(HUE_TIP);
        ui.add(egui::DragValue::new(&mut fields.hue)).on_hover_text(HUE_TIP);
        ui.end_row();
        ui.label("Blending").on_hover_text(RENDER_MODE_TIP);
        ui.add(egui::DragValue::new(&mut fields.render_mode)).on_hover_text(RENDER_MODE_TIP);
        ui.end_row();
    });
    ui.add_enabled_ui(fields.kind == EffectKind::Moving, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Speed");
            ui.add(egui::DragValue::new(&mut fields.speed));
            ui.checkbox(&mut fields.returns, "Flies back");
            ui.checkbox(&mut fields.explodes, "Explodes, with particle effect");
            ui.add(egui::DragValue::new(&mut fields.explode_parteffect));
            ui.checkbox(&mut fields.fixed_direction, "Frames not turned");
        });
    });
}

#[cfg(test)]
mod tests;
