use crate::{
    render::uniform_state::UniformState,
    render::lighting::client_night::{
        CLIENT_NIGHT_OVERLAY_STRENGTH, MAX_CLIENT_LIGHT_LEVEL, MAX_NIGHT_OVERLAY_STRENGTH, MIN_NIGHT_OVERLAY_STRENGTH,
        NIGHT_MAP_MEAN,
    },
    render::terrain::mesh_material::{
        ClientLocalLights, ClientNightLighting, LandMaterialUniformsPresets, LandRenderStylePresetsPerMode,
        LandShaderModePresets, COVERED_SUN_RANGE, LOCAL_LIGHT_INTENSITY_RANGE, MOBILE_SHARPENING_RANGE,
        TONE_CURVE_PROFILE,
    },
    app::system_sets::StartupSystems,
    prelude::*,
    util_lib::tracked_plugin::*,
};
use bevy::prelude::*;
use color_eyre::eyre;


const SHADER_PRESETS_FILE_NAME: &str = "defaults/shader_presets.toml";
const SHADER_SETTINGS_FILE_NAME: &str = "settings/shaders/land.toml";
/// The land.toml key of the selected preset (`LandShaderModePresets::default_preset`).
const DEFAULT_PRESET_KEY: &str = "default_preset";

/// Preset groups, the first part of a preset key such as "kr.morning". One group per render style.
pub const CLASSIC_PRESET_GROUP: &str = "classic";
pub const ENHANCED_PRESET_GROUP: &str = "enhanced";
pub const KR_PRESET_GROUP: &str = "kr";
pub const PAINTERLY_PRESET_GROUP: &str = "painterly";
/// Every preset group, in file order.
const PRESET_GROUPS: [&str; 4] = [CLASSIC_PRESET_GROUP, ENHANCED_PRESET_GROUP, KR_PRESET_GROUP, PAINTERLY_PRESET_GROUP];
/// The groups whose render style draws with the KR post-process profile (unit-tested against the render styles).
pub const KR_PROFILE_PRESET_GROUPS: [&str; 2] = [KR_PRESET_GROUP, PAINTERLY_PRESET_GROUP];
/// The KR profile curve's retired separate pre-scale, `lighting.kr_tonemap_params.x`, and the value the shader used
/// when a file left it unset (<= 0). The old hardcoded value was ≈ 0.09 (middle_gray(0.18) / luminance(2.0)), which
/// crushed KR ~11x darker than EC; this default sat near EC's own pre-scale (~1.0) so KR presets were legible.
const RETIRED_KR_TONEMAP_KEY: &str = "kr_tonemap_params";
const RETIRED_KR_TONEMAP_DEFAULT_GAIN: f64 = 0.9;
/// Lighting colours and parameters whose fourth component was never read; they hold three now.
const RETIRED_FOURTH_COMPONENT_KEYS: [&str; 3] = ["grade_warm_color", "grade_cool_color", "gloom_params"];
const THREE_COMPONENTS: usize = 3;

/// The scene multiplier of the styles without one of their own (KR-like and Enhanced): the identity.
pub const CLIENT_LIT_SCENE_MULTIPLIER: f32 = 1.0;

/// The overlay colour's channels are 8-bit values in 0..1.
const OVERLAY_COLOR_RANGE: std::ops::RangeInclusive<f32> = 0.0..=1.0;

/// The preset periods, the second part of a preset key such as "kr.morning".
const PRESET_PERIODS: [&str; 4] = ["morning", "afternoon", "night", "cave"];

/// Classic and UOD-Painterly keep a scene multiplier of their own (`global_lighting`), their day look; KR-like and
/// Enhanced have none, as their clients. Every style dims at night and in caves by its light level
/// (`client_lighting`).
pub fn preset_group_has_scene_multiplier(group: &str) -> bool {
    matches!(group, CLASSIC_PRESET_GROUP | PAINTERLY_PRESET_GROUP)
}

/// KR-like, Enhanced and UOD-Painterly dim through the KR and Enhanced clients' composite and its night map, whose
/// overlay they set (`client_lighting.overlay_strength` and `overlay_color`); Classic dims by the Classic client's
/// rule, which has no night map.
pub fn preset_group_has_night_map(group: &str) -> bool {
    group != CLASSIC_PRESET_GROUP
}

/// KR-like, Enhanced and UOD-Painterly draw the clients' light sprites (`lighting::client_light_sprites`) and choose their
/// local lights (`local_lights`); Classic draws light.mul's decals (`lighting::static_lights`).
pub fn preset_group_draws_light_sprites(group: &str) -> bool {
    matches!(group, KR_PRESET_GROUP | ENHANCED_PRESET_GROUP | PAINTERLY_PRESET_GROUP)
}

/// KR-like and UOD-Painterly follow the KR client's light rules where the two clients differ (the "clients" light
/// cover, `LightCoverRule::of_style`); Enhanced and Classic follow the Enhanced client's.
pub fn preset_group_follows_kr_light_rules(group: &str) -> bool {
    matches!(group, KR_PRESET_GROUP | PAINTERLY_PRESET_GROUP)
}

/// KR-like draws the KR client's static shadows (`client_shadows`) in place of the projected and contact sprite
/// shadows; the Enhanced client draws none for statics, and Classic and UOD-Painterly keep their own.
pub fn preset_group_uses_client_shadows(group: &str) -> bool {
    group == KR_PRESET_GROUP
}

/// KR-like and UOD-Painterly choose the rule "Show Only the Player's Floor" follows (`player_floor_rule`), ClassicUO's
/// or the KR client's; Enhanced and Classic follow ClassicUO's.
pub fn preset_group_has_player_floor_rule(group: &str) -> bool {
    matches!(group, KR_PRESET_GROUP | PAINTERLY_PRESET_GROUP)
}

/// KR-like, Enhanced and UOD-Painterly draw the KR and Enhanced terrain materials, whose repetition
/// `land_texture_variation` may break up; Classic draws none.
pub fn preset_group_has_land_texture_variation(group: &str) -> bool {
    group != CLASSIC_PRESET_GROUP
}

/// Immutable factory presets loaded from `assets/defaults/shader_presets.toml`.
///
/// The effective `LandShaderModePresets` resource may contain bundled or cached user
/// overrides, so the UI needs this separate resource for a real factory reset.
#[derive(Resource)]
pub struct FactoryShaderPresets(pub LandShaderModePresets);

/// The presets as last saved, or as loaded at launch until then: what "Undo to Last Saved" goes back to.
///
/// The effective `LandShaderModePresets` resource takes the live edits at every switch of style or time of day, saved
/// or not.
#[derive(Resource)]
pub struct SavedShaderPresets(LandShaderModePresets);

pub struct ShaderPresetsPlugin {
    pub registered_by: &'static str,
}

impl_tracked_plugin!(ShaderPresetsPlugin);

impl Plugin for ShaderPresetsPlugin {
    fn build(&self, app: &mut App) {
        log_plugin_build(self);
        let exit = |error: eyre::Report| crate::settings::exit_on_startup_config_error(&error);
        let factory_presets = load_factory_presets().unwrap_or_else(exit);
        let effective_presets = load_effective_presets(&factory_presets).unwrap_or_else(exit);

        app.insert_resource(SavedShaderPresets(clone_presets(&effective_presets)))
            .insert_resource(effective_presets)
            .insert_resource(FactoryShaderPresets(factory_presets))
            .add_systems(Startup, setup_uniform_state);
    }
}

fn load_effective_presets(factory_presets: &LandShaderModePresets) -> eyre::Result<LandShaderModePresets> {
    Ok(load_shader_settings(factory_presets)?.unwrap_or_else(|| clone_presets(factory_presets)))
}

/// The factory presets: hand-written and required, read strictly.
fn load_factory_presets() -> eyre::Result<LandShaderModePresets> {
    let presets = crate::settings::load_bundled_settings(SHADER_PRESETS_FILE_NAME)?;
    validate_preset_lighting(&presets).map_err(|error| eyre::eyre!("{SHADER_PRESETS_FILE_NAME}: {error}"))?;
    Ok(presets)
}

/// Each preset group with its name, in file order.
fn preset_groups(presets: &LandShaderModePresets) -> [(&'static str, &LandRenderStylePresetsPerMode); 4] {
    [
        (CLASSIC_PRESET_GROUP, &presets.classic),
        (ENHANCED_PRESET_GROUP, &presets.enhanced),
        (KR_PRESET_GROUP, &presets.kr),
        (PAINTERLY_PRESET_GROUP, &presets.painterly),
    ]
}

/// The group and period names of each preset slot, in file order.
fn preset_slots(presets: &LandShaderModePresets) -> Vec<(&'static str, &'static str, &LandMaterialUniformsPresets)> {
    preset_groups(presets)
        .into_iter()
        .flat_map(|(group, slots)| {
            PRESET_PERIODS
                .into_iter()
                .zip([&slots.morning, &slots.afternoon, &slots.night, &slots.cave])
                .map(move |(period, slot)| (group, period, slot))
        })
        .collect()
}

/// The problems of a style's night lighting, described for an error or a warning: the night overlay controls missing
/// where the style dims through the night map or given where it does not (Classic), and the out-of-range values.
fn client_lighting_problems(lighting: &ClientNightLighting, group: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if lighting.light_level > MAX_CLIENT_LIGHT_LEVEL {
        problems.push(format!("light_level {} is above {MAX_CLIENT_LIGHT_LEVEL}", lighting.light_level));
    }
    let night_map = preset_group_has_night_map(group);
    for (key, present) in [
        ("overlay_strength", lighting.overlay_strength.is_some()),
        ("overlay_color", lighting.overlay_color.is_some()),
    ] {
        match (night_map, present) {
            (true, false) => problems.push(format!("missing `{key}`")),
            (false, true) => problems.push(format!(
                "`{key}` is not a setting there: Classic dims by the Classic client's rule, which has no night map"
            )),
            _ => {}
        }
    }
    if let Some(strength) =
        lighting.overlay_strength.filter(|strength| !(MIN_NIGHT_OVERLAY_STRENGTH..=MAX_NIGHT_OVERLAY_STRENGTH).contains(strength))
    {
        problems.push(format!(
            "overlay_strength {strength} is outside {MIN_NIGHT_OVERLAY_STRENGTH}..={MAX_NIGHT_OVERLAY_STRENGTH}"
        ));
    }
    if let Some(color) = lighting
        .overlay_color
        .filter(|color| !color.to_array().iter().all(|channel| OVERLAY_COLOR_RANGE.contains(channel)))
    {
        problems.push(format!("overlay_color {color} is outside 0..=1"));
    }
    problems
}

/// The out-of-range intensities of a style's local lights, described for an error or a warning.
fn local_lights_range_problems(local_lights: &ClientLocalLights) -> Vec<String> {
    [
        ("light_sprites_intensity", local_lights.light_sprites_intensity),
        ("light_mul_intensity", local_lights.light_mul_intensity),
    ]
    .into_iter()
    .filter(|(_, intensity)| !LOCAL_LIGHT_INTENSITY_RANGE.contains(intensity))
    .map(|(key, intensity)| {
        format!(
            "{key} {intensity} is outside {}..={}",
            LOCAL_LIGHT_INTENSITY_RANGE.start(),
            LOCAL_LIGHT_INTENSITY_RANGE.end()
        )
    })
    .collect()
}

/// A style's mobile sharpening outside `MOBILE_SHARPENING_RANGE`.
fn mobile_sharpening_range_problem(strength: f32) -> Option<String> {
    (!MOBILE_SHARPENING_RANGE.contains(&strength)).then(|| {
        format!("{strength} is outside {}..={}", MOBILE_SHARPENING_RANGE.start(), MOBILE_SHARPENING_RANGE.end())
    })
}

/// A style's sun under a cover outside `COVERED_SUN_RANGE`.
fn covered_sun_range_problem(share: f32) -> Option<String> {
    (!COVERED_SUN_RANGE.contains(&share)).then(|| {
        format!("{share} is outside {}..={}", COVERED_SUN_RANGE.start(), COVERED_SUN_RANGE.end())
    })
}

/// A style's local lights with both intensities brought into their range.
fn clamp_local_lights(local_lights: ClientLocalLights) -> ClientLocalLights {
    let (min, max) = (*LOCAL_LIGHT_INTENSITY_RANGE.start(), *LOCAL_LIGHT_INTENSITY_RANGE.end());
    ClientLocalLights {
        source: local_lights.source,
        light_sprites_intensity: local_lights.light_sprites_intensity.clamp(min, max),
        light_mul_intensity: local_lights.light_mul_intensity.clamp(min, max),
        centre_on_items: local_lights.centre_on_items,
    }
}

/// A style's night lighting brought in line with `client_lighting_problems`: the night overlay controls dropped where
/// the style has no night map and taken from `default` where it has one and they are missing, every value in range.
fn normalize_client_lighting(
    lighting: ClientNightLighting,
    default: Option<&ClientNightLighting>,
    group: &str,
) -> ClientNightLighting {
    let night_map = preset_group_has_night_map(group);
    let strength = lighting.overlay_strength.or(default.and_then(|default| default.overlay_strength));
    let color = lighting.overlay_color.or(default.and_then(|default| default.overlay_color));
    ClientNightLighting {
        light_level: lighting.light_level.min(MAX_CLIENT_LIGHT_LEVEL),
        overlay_strength: night_map.then(|| {
            strength
                .unwrap_or(CLIENT_NIGHT_OVERLAY_STRENGTH)
                .clamp(MIN_NIGHT_OVERLAY_STRENGTH, MAX_NIGHT_OVERLAY_STRENGTH)
        }),
        overlay_color: night_map.then(|| {
            color
                .unwrap_or(NIGHT_MAP_MEAN)
                .clamp(Vec3::splat(*OVERLAY_COLOR_RANGE.start()), Vec3::splat(*OVERLAY_COLOR_RANGE.end()))
        }),
    }
}

/// A hand-written preset file must give every slot `client_lighting`, with the night overlay controls in every group
/// but Classic and none in Classic, and Classic and UOD-Painterly alone `global_lighting`, with every value in range;
/// KR-like, alone, `client_shadows`; KR-like and UOD-Painterly,
/// alone, `player_floor_rule`; KR-like, Enhanced and UOD-Painterly, alone, their `local_lights`, in range; every
/// group but Classic, alone, its `land_texture_variation`; and every group its `mobile_sharpening` and `covered_sun`
/// in range.
fn validate_preset_lighting(presets: &LandShaderModePresets) -> eyre::Result<()> {
    let mut problems = Vec::new();
    for (group, slots) in preset_groups(presets) {
        if let Some(problem) = mobile_sharpening_range_problem(slots.mobile_sharpening) {
            problems.push(format!("`{group}.mobile_sharpening`: {problem}"));
        }
        if let Some(problem) = covered_sun_range_problem(slots.covered_sun) {
            problems.push(format!("`{group}.covered_sun`: {problem}"));
        }
        match (preset_group_has_land_texture_variation(group), slots.land_texture_variation) {
            (true, None) => problems.push(format!("missing `{group}.land_texture_variation`")),
            (false, Some(_)) => problems.push(format!(
                "`{group}.land_texture_variation` is not a setting there: Classic draws no KR or Enhanced materials"
            )),
            _ => {}
        }
        match (preset_group_has_player_floor_rule(group), slots.player_floor_rule) {
            (true, None) => problems.push(format!("missing `{group}.player_floor_rule`")),
            (false, Some(_)) => problems.push(format!(
                "`{group}.player_floor_rule` is not a setting there: only KR-like and UOD-Painterly choose it, the \
                 others follow ClassicUO's"
            )),
            _ => {}
        }
        match (preset_group_draws_light_sprites(group), &slots.local_lights) {
            (true, None) => problems.push(format!("missing `{group}.local_lights`")),
            (true, Some(local_lights)) => problems.extend(
                local_lights_range_problems(local_lights)
                    .into_iter()
                    .map(|problem| format!("`{group}.local_lights`: {problem}")),
            ),
            (false, Some(_)) => problems.push(format!(
                "`{group}.local_lights` is not a setting there: only KR-like, Enhanced and UOD-Painterly choose their \
                 local lights"
            )),
            (false, None) => {}
        }
    }
    for (group, period, slot) in preset_slots(presets) {
        let key = format!("{group}.{period}");
        match (preset_group_has_scene_multiplier(group), slot.global_lighting) {
            (true, None) => problems.push(format!("missing `{key}.global_lighting`")),
            (false, Some(_)) => problems.push(format!(
                "`{key}.global_lighting` is not a setting there: KR-like and Enhanced have no scene multiplier, as \
                 their clients"
            )),
            _ => {}
        }
        match &slot.client_lighting {
            None => problems.push(format!("missing `{key}.client_lighting`")),
            Some(lighting) => problems.extend(
                client_lighting_problems(lighting, group)
                    .into_iter()
                    .map(|problem| format!("`{key}.client_lighting`: {problem}")),
            ),
        }
        match (preset_group_uses_client_shadows(group), slot.client_shadows) {
            (true, None) => problems.push(format!("missing `{key}.client_shadows`")),
            (false, Some(_)) => {
                problems.push(format!("`{key}.client_shadows` is not a setting there: only KR-like has the KR client's shadows"))
            }
            _ => {}
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(eyre::eyre!("{}", problems.join("; ")))
    }
}

/// Bring a leniently read land.toml in line with `validate_preset_lighting`: drop the dimming settings a group does not
/// use, fill those it lacks from `defaults` and clamp out-of-range values; likewise `client_shadows`,
/// `local_lights`, `land_texture_variation`, `player_floor_rule`, `mobile_sharpening` and `covered_sun`. Returns a
/// warning per change.
///
/// A land.toml saved before the night composite keeps `global_lighting` in KR-like and Enhanced; it is dropped there.
/// One saved before Classic and UOD-Painterly dimmed by the light level lacks their `client_lighting`: it is filled
/// from the defaults, and their own `global_lighting` stays, so their nights and caves then dim by both.
/// One saved before `local_lights` has a `client_lighting.local_light_source` per slot instead: the lenient load drops
/// it as an unknown key and fills `local_lights` from the defaults.
fn normalize_cached_preset_lighting(
    presets: &mut LandShaderModePresets,
    defaults: &LandShaderModePresets,
    file_name: &str,
) -> Vec<String> {
    let mut warnings = Vec::new();
    for (group, default_slots) in preset_groups(defaults) {
        let Some(slots) = get_preset_group_mut(presets, group) else {
            continue;
        };
        if let Some(problem) = mobile_sharpening_range_problem(slots.mobile_sharpening) {
            slots.mobile_sharpening = slots.mobile_sharpening.clamp(*MOBILE_SHARPENING_RANGE.start(), *MOBILE_SHARPENING_RANGE.end());
            warnings.push(format!("{file_name}: `{group}.mobile_sharpening` clamped: {problem}"));
        }
        if let Some(problem) = covered_sun_range_problem(slots.covered_sun) {
            slots.covered_sun = slots.covered_sun.clamp(*COVERED_SUN_RANGE.start(), *COVERED_SUN_RANGE.end());
            warnings.push(format!("{file_name}: `{group}.covered_sun` clamped: {problem}"));
        }
        if preset_group_has_land_texture_variation(group) {
            if slots.land_texture_variation.is_none() {
                slots.land_texture_variation = default_slots.land_texture_variation;
                warnings.push(format!("{file_name}: missing key `{group}.land_texture_variation` filled from the default"));
            }
        } else if slots.land_texture_variation.take().is_some() {
            warnings.push(format!(
                "{file_name}: `{group}.land_texture_variation` dropped: Classic draws no KR or Enhanced materials"
            ));
        }
        if preset_group_has_player_floor_rule(group) {
            if slots.player_floor_rule.is_none() {
                slots.player_floor_rule = default_slots.player_floor_rule;
                warnings.push(format!("{file_name}: missing key `{group}.player_floor_rule` filled from the default"));
            }
        } else if slots.player_floor_rule.take().is_some() {
            warnings.push(format!(
                "{file_name}: `{group}.player_floor_rule` dropped: only KR-like and UOD-Painterly choose it"
            ));
        }
        if preset_group_draws_light_sprites(group) {
            match slots.local_lights {
                None => {
                    slots.local_lights = default_slots.local_lights;
                    warnings.push(format!("{file_name}: missing key `{group}.local_lights` filled from the default"));
                }
                Some(local_lights) => {
                    let problems = local_lights_range_problems(&local_lights);
                    if !problems.is_empty() {
                        slots.local_lights = Some(clamp_local_lights(local_lights));
                        warnings.push(format!("{file_name}: `{group}.local_lights` clamped: {}", problems.join("; ")));
                    }
                }
            }
        } else if slots.local_lights.take().is_some() {
            warnings.push(format!(
                "{file_name}: `{group}.local_lights` dropped: only KR-like, Enhanced and UOD-Painterly choose their \
                 local lights"
            ));
        }
    }
    for (group, period, default_slot) in preset_slots(defaults) {
        let key = format!("{group}.{period}");
        let Some(slot) = get_preset_slot_mut(presets, &key) else {
            continue;
        };
        if preset_group_has_scene_multiplier(group) {
            if slot.global_lighting.is_none() {
                slot.global_lighting = default_slot.global_lighting;
                warnings.push(format!("{file_name}: missing key `{key}.global_lighting` filled from the default"));
            }
        } else if slot.global_lighting.take().is_some() {
            warnings.push(format!(
                "{file_name}: `{key}.global_lighting` dropped: KR-like and Enhanced have no scene multiplier"
            ));
        }
        match slot.client_lighting {
            None => {
                slot.client_lighting = default_slot.client_lighting;
                warnings.push(format!("{file_name}: missing key `{key}.client_lighting` filled from the default"));
            }
            Some(lighting) => {
                let problems = client_lighting_problems(&lighting, group);
                if !problems.is_empty() {
                    slot.client_lighting =
                        Some(normalize_client_lighting(lighting, default_slot.client_lighting.as_ref(), group));
                    warnings.push(format!("{file_name}: `{key}.client_lighting` fixed: {}", problems.join("; ")));
                }
            }
        }
        if preset_group_uses_client_shadows(group) {
            if slot.client_shadows.is_none() {
                slot.client_shadows = default_slot.client_shadows;
                warnings.push(format!("{file_name}: missing key `{key}.client_shadows` filled from the default"));
            }
        } else if slot.client_shadows.take().is_some() {
            warnings.push(format!(
                "{file_name}: `{key}.client_shadows` dropped: only KR-like has the KR client's shadows"
            ));
        }
    }
    warnings
}

// ---------------------------------------------------------------------------
//  User shader settings persistence (land.toml)
// ---------------------------------------------------------------------------

/// Try to load user-saved shader settings from `settings/shaders/land.toml`.
///
/// The bundled copy under `assets/` is hand-written and read strictly; it is optional and stands in for the
/// factory presets when present. The cache copy the app writes is read over it leniently: keys it lacks keep the
/// bundled values, unknown keys are dropped, each with a warning, and the file is rewritten complete right away.
/// Returns `None` if neither copy exists.
pub fn load_shader_settings(
    factory_presets: &LandShaderModePresets,
) -> eyre::Result<Option<LandShaderModePresets>> {
    let bundled_path = crate::app::paths::valid_asset_dir().join(SHADER_SETTINGS_FILE_NAME);
    let bundled = if bundled_path.exists() {
        let bundled =
            crate::settings::load_bundled_settings::<LandShaderModePresets>(SHADER_SETTINGS_FILE_NAME)?;
        validate_preset_lighting(&bundled).map_err(|error| eyre::eyre!("{SHADER_SETTINGS_FILE_NAME}: {error}"))?;
        Some(bundled)
    } else {
        None
    };

    let cache_path = crate::app::paths::valid_cache_dir().join(SHADER_SETTINGS_FILE_NAME);
    let Ok(contents) = std::fs::read_to_string(&cache_path) else {
        return Ok(bundled);
    };
    let defaults = bundled.as_ref().unwrap_or(factory_presets);
    let contents = match migrate_cached_kr_to_painterly(&contents) {
        Some(migrated) => {
            console_logger::one(
                LogSev::Warn,
                LogAbout::Settings,
                &format!(
                    "{}: the saved KR-like presets are the UOD-Painterly presets now; KR-like takes its new defaults",
                    cache_path.display()
                ),
            );
            migrated
        }
        None => contents,
    };
    let retired = migrate_cached_retired_lighting(&contents, defaults);
    let migrated_retired = retired.is_some();
    let contents = match retired {
        Some(migrated) => {
            console_logger::one(
                LogSev::Warn,
                LogAbout::Settings,
                &format!(
                    "{}: KR Tonemap Brightness is folded into the exposure of the saved KR-profile presets; the unused \
                     fourth value of the grade colours and gloom parameters is dropped",
                    cache_path.display()
                ),
            );
            migrated
        }
        None => contents,
    };
    let file_name = cache_path.display().to_string();
    match uocf::utils::config_toml::parse_app_state(&file_name, &contents, defaults) {
        Ok(mut load) => {
            let lighting_warnings = normalize_cached_preset_lighting(&mut load.value, defaults, &file_name);
            load.warnings.extend(lighting_warnings);
            for warning in &load.warnings {
                console_logger::one(LogSev::Warn, LogAbout::Settings, warning);
            }
            if !load.warnings.is_empty() || migrated_retired {
                save_shader_settings(&load.value);
            }
            Ok(Some(load.value))
        }
        Err(error) => {
            console_logger::one(
                LogSev::Warn,
                LogAbout::Settings,
                &format!("{error:#}; using the bundled shader presets, the file is rewritten on the next save"),
            );
            Ok(Some(clone_presets(defaults)))
        }
    }
}

/// The preset the app saved as selected, `default_preset` of the cached land.toml; `None` when there is no cache copy
/// (the shipped default preset is selected) or it names none.
pub fn saved_preset_key() -> Option<String> {
    let cache_path = crate::app::paths::valid_cache_dir().join(SHADER_SETTINGS_FILE_NAME);
    let table: toml::Table = toml::from_str(&std::fs::read_to_string(cache_path).ok()?).ok()?;
    table.get(DEFAULT_PRESET_KEY)?.as_str().map(str::to_owned)
}

/// A cached land.toml written before UOD-Painterly existed holds the painterly look under `kr`, which is the faithful
/// KR-like look now. Move that group, with the user's edits, to `painterly`; `kr` is then missing and the lenient load
/// fills it from the defaults. `default_preset` is kept, so a saved KR-like selection stays KR-like.
///
/// Returns the migrated text, or `None` when the file already has `painterly`, has no `kr`, or is not valid TOML (the
/// lenient load reports that).
fn migrate_cached_kr_to_painterly(contents: &str) -> Option<String> {
    let mut table: toml::Table = toml::from_str(contents).ok()?;
    if table.contains_key(PAINTERLY_PRESET_GROUP) {
        return None;
    }
    let kr = table.remove(KR_PRESET_GROUP)?;
    table.insert(PAINTERLY_PRESET_GROUP.to_string(), kr);
    toml::to_string(&table).ok()
}

/// A cached land.toml written before the KR tonemap gain and the unused fourth components were removed:
/// - drops `lighting.kr_tonemap_params`. Where its `.x` acted (a KR-profile group drawn with the profile tone curve)
///   it multiplied exactly like `exposure`, so the slot's exposure takes it, and the slot looks the same;
/// - keeps the first three values of `grade_warm_color`, `grade_cool_color` and `gloom_params`, which a three-value
///   field would otherwise reject, failing the whole file.
///
/// A slot's tone curve missing from the file is the one the lenient load fills in from `defaults`.
/// Returns the migrated text, or `None` when there is nothing to migrate or the text is not valid TOML (the lenient
/// load reports that). A migrated file has no `kr_tonemap_params`, so the fold is never applied twice.
fn migrate_cached_retired_lighting(contents: &str, defaults: &LandShaderModePresets) -> Option<String> {
    let mut table: toml::Table = toml::from_str(contents).ok()?;
    let mut migrated = false;
    for group in PRESET_GROUPS {
        for period in PRESET_PERIODS {
            let Some(lighting) = table
                .get_mut(group)
                .and_then(|value| value.get_mut(period))
                .and_then(|value| value.get_mut("lighting"))
                .and_then(toml::Value::as_table_mut)
            else {
                continue;
            };
            for key in RETIRED_FOURTH_COMPONENT_KEYS {
                if let Some(toml::Value::Array(values)) = lighting.get_mut(key) {
                    if values.len() > THREE_COMPONENTS {
                        values.truncate(THREE_COMPONENTS);
                        migrated = true;
                    }
                }
            }
            let Some(kr_tonemap) = lighting.remove(RETIRED_KR_TONEMAP_KEY) else {
                continue;
            };
            migrated = true;
            let tone_curve = lighting
                .get("tone_curve")
                .and_then(toml::Value::as_integer)
                .and_then(|curve| u32::try_from(curve).ok())
                .or_else(|| get_preset_slot(defaults, &format!("{group}.{period}")).map(|slot| slot.lighting.tone_curve));
            if !KR_PROFILE_PRESET_GROUPS.contains(&group) || tone_curve != Some(TONE_CURVE_PROFILE) {
                continue;
            }
            let gain = kr_tonemap
                .as_array()
                .and_then(|values| values.first())
                .and_then(toml_number)
                .filter(|gain| *gain > 0.0)
                .unwrap_or(RETIRED_KR_TONEMAP_DEFAULT_GAIN);
            if let Some(exposure) = lighting.get("exposure").and_then(toml_number) {
                lighting.insert("exposure".to_string(), toml::Value::Float(exposure * gain));
            }
        }
    }
    migrated.then(|| toml::to_string(&table).ok()).flatten()
}

/// A TOML float, or an integer written where a float is meant.
fn toml_number(value: &toml::Value) -> Option<f64> {
    value.as_float().or_else(|| value.as_integer().map(|integer| integer as f64))
}

/// Save the active shader settings to the cache dir's `settings/shaders/land.toml`
/// (never the read-only asset tree — the bundled `assets/` copy is the fallback default).
/// Overwrites the full preset structure (all modes × time-of-day) plus the active preset key.
/// Returns whether the file was written; a failure is logged.
fn save_shader_settings(presets: &LandShaderModePresets) -> bool {
    let path = crate::app::paths::valid_cache_dir().join(SHADER_SETTINGS_FILE_NAME);

    // Ensure parent directory exists
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            bevy::log::error!("Failed to create shaders settings dir: {e}");
            return false;
        }
    }

    match toml::to_string_pretty(presets) {
        Ok(toml_str) => {
            if let Err(e) = crate::app::paths::write_atomically(&path, toml_str.as_bytes()) {
                bevy::log::error!("Failed to save land.toml: {e:#}");
                false
            } else {
                console_logger::one(
                    LogSev::Info,
                    LogAbout::Settings,
                    "Saved shader settings to land.toml",
                );
                true
            }
        }
        Err(e) => {
            bevy::log::error!("Failed to serialize shader settings: {e}");
            false
        }
    }
}

/// Save the live shader values with the other presets, as closing a window that edits them does, and keep them in
/// `saved` once they are on disk.
pub fn save_live_presets(u: &UniformState, presets: &LandShaderModePresets, saved: &mut SavedShaderPresets) {
    let live = build_save_presets(u, presets);
    if save_shader_settings(&live) {
        saved.0 = live;
    }
}

/// Put the live values back to the active preset's as last saved, whichever preset was active at that save.
///
/// The water animation is one playback choice for every preset, so it goes back to the one of the preset active at the
/// save; the terrain transitions follow the graphics settings and stay.
pub fn undo_to_saved(u: &mut UniformState, saved: &SavedShaderPresets) {
    let mut state = uniform_state_of_preset(&saved.0, &u.active_preset);
    if let Some(selected) = get_preset_slot(&saved.0, &saved.0.default_preset) {
        state.effects.enable_water_animation = selected.effects.enable_water_animation;
    }
    state.effects.terrain_transition_flags = u.effects.terrain_transition_flags;
    *u = state;
}

/// Build a full `LandShaderModePresets` from the current `UniformState`, writing
/// the live values into the slot matching `active_preset` and keeping the rest
/// from the base presets.
fn build_save_presets(u: &UniformState, base: &LandShaderModePresets) -> LandShaderModePresets {
    // Start with a clone of the base (either user-saved or factory defaults).
    // We only overwrite the active preset's slot so other modes are preserved.
    let mut out = clone_presets(base);
    store_active_preset(&mut out, u);
    out
}

/// Capture the live shader values in their active mode × time-of-day slot, and the style's local lights, land
/// texture variation, light cover, player floor rule, mobile sharpening and sun under a cover in its group.
///
/// The UI calls this before changing presets so edits are not discarded when the
/// next slot is applied. Disk persistence remains tied to closing a window that edits them, or the app
/// (`save_live_presets`).
pub fn store_active_preset(presets: &mut LandShaderModePresets, u: &UniformState) {
    if let Some(slots) = preset_key_group(&u.active_preset).and_then(|group| get_preset_group_mut(presets, group)) {
        slots.local_lights = u.local_lights;
        slots.land_texture_variation = u.land_texture_variation;
        slots.light_cover = u.light_cover;
        slots.player_floor_rule = u.player_floor_rule;
        slots.mobile_sharpening = u.mobile_sharpening;
        slots.covered_sun = u.covered_sun;
    }
    if let Some(slot) = get_preset_slot_mut(presets, &u.active_preset) {
        slot.effects = u.effects;
        slot.lighting = u.lighting;
        slot.land_lighting = u.land_lighting;
        // A slot keeps the scene multiplier only in the styles that have one; every style keeps its light level.
        slot.global_lighting = u.has_scene_multiplier().then_some(u.global_lighting);
        slot.client_lighting = u.client_lighting;
        slot.client_shadows = u.client_shadows;
        slot.sun = u.sun;
    }

    presets.default_preset = u.active_preset.clone();
}

/// The group of a preset key such as "kr.morning".
pub(crate) fn preset_key_group(key: &str) -> Option<&str> {
    key.split_once('.').map(|(group, _)| group)
}

/// Get a mutable reference to a preset group (one render style) by name.
fn get_preset_group_mut<'a>(
    presets: &'a mut LandShaderModePresets,
    group: &str,
) -> Option<&'a mut LandRenderStylePresetsPerMode> {
    match group {
        CLASSIC_PRESET_GROUP => Some(&mut presets.classic),
        ENHANCED_PRESET_GROUP => Some(&mut presets.enhanced),
        KR_PRESET_GROUP => Some(&mut presets.kr),
        PAINTERLY_PRESET_GROUP => Some(&mut presets.painterly),
        _ => None,
    }
}

/// Get an immutable reference to a preset group (one render style) by name.
pub fn get_preset_group<'a>(presets: &'a LandShaderModePresets, group: &str) -> Option<&'a LandRenderStylePresetsPerMode> {
    match group {
        CLASSIC_PRESET_GROUP => Some(&presets.classic),
        ENHANCED_PRESET_GROUP => Some(&presets.enhanced),
        KR_PRESET_GROUP => Some(&presets.kr),
        PAINTERLY_PRESET_GROUP => Some(&presets.painterly),
        _ => None,
    }
}

/// Get a mutable reference to a particular mode×time slot by key.
fn get_preset_slot_mut<'a>(
    presets: &'a mut LandShaderModePresets,
    key: &str,
) -> Option<&'a mut LandMaterialUniformsPresets> {
    let parts: Vec<&str> = key.split('.').collect();
    if parts.len() != 2 {
        return None;
    }
    let mode_group = get_preset_group_mut(presets, parts[0])?;
    match parts[1] {
        "morning" => Some(&mut mode_group.morning),
        "afternoon" => Some(&mut mode_group.afternoon),
        "night" => Some(&mut mode_group.night),
        "cave" => Some(&mut mode_group.cave),
        _ => None,
    }
}

/// Get an immutable reference to a particular mode×time slot by key.
pub fn get_preset_slot<'a>(
    presets: &'a LandShaderModePresets,
    key: &str,
) -> Option<&'a LandMaterialUniformsPresets> {
    let parts: Vec<&str> = key.split('.').collect();
    if parts.len() != 2 {
        return None;
    }
    let mode_group = get_preset_group(presets, parts[0])?;
    match parts[1] {
        "morning" => Some(&mode_group.morning),
        "afternoon" => Some(&mode_group.afternoon),
        "night" => Some(&mode_group.night),
        "cave" => Some(&mode_group.cave),
        _ => None,
    }
}

/// Replace one mode × time-of-day slot with its immutable factory values, and its style's local lights, land
/// texture variation, light cover, player floor rule and mobile sharpening, which the shader window shows with the
/// slot's values.
pub fn reset_preset_to_factory(
    presets: &mut LandShaderModePresets,
    factory_presets: &LandShaderModePresets,
    key: &str,
) -> bool {
    let Some(factory_slot) = get_preset_slot(factory_presets, key) else {
        return false;
    };
    let Some(target_slot) = get_preset_slot_mut(presets, key) else {
        return false;
    };
    *target_slot = clone_slot(factory_slot);
    let group = preset_key_group(key);
    let factory_slots = group.and_then(|group| get_preset_group(factory_presets, group));
    let factory_local_lights = factory_slots.and_then(|slots| slots.local_lights);
    let factory_land_texture_variation = factory_slots.and_then(|slots| slots.land_texture_variation);
    let factory_light_cover = factory_slots.map(|slots| slots.light_cover);
    let factory_player_floor_rule = factory_slots.and_then(|slots| slots.player_floor_rule);
    let factory_mobile_sharpening = factory_slots.map(|slots| slots.mobile_sharpening);
    let factory_covered_sun = factory_slots.map(|slots| slots.covered_sun);
    if let Some(slots) = group.and_then(|group| get_preset_group_mut(presets, group)) {
        slots.local_lights = factory_local_lights;
        slots.land_texture_variation = factory_land_texture_variation;
        slots.player_floor_rule = factory_player_floor_rule;
        if let Some(light_cover) = factory_light_cover {
            slots.light_cover = light_cover;
        }
        if let Some(mobile_sharpening) = factory_mobile_sharpening {
            slots.mobile_sharpening = mobile_sharpening;
        }
        if let Some(covered_sun) = factory_covered_sun {
            slots.covered_sun = covered_sun;
        }
    }
    true
}

/// Clone a `LandShaderModePresets` (field-by-field since the inner Copy types make this easy).
fn clone_presets(p: &LandShaderModePresets) -> LandShaderModePresets {
    LandShaderModePresets {
        classic: clone_mode(&p.classic),
        enhanced: clone_mode(&p.enhanced),
        kr: clone_mode(&p.kr),
        painterly: clone_mode(&p.painterly),
        default_preset: p.default_preset.clone(),
    }
}

fn clone_mode(m: &LandRenderStylePresetsPerMode) -> LandRenderStylePresetsPerMode {
    LandRenderStylePresetsPerMode {
        land_texture_variation: m.land_texture_variation,
        light_cover: m.light_cover,
        player_floor_rule: m.player_floor_rule,
        mobile_sharpening: m.mobile_sharpening,
        covered_sun: m.covered_sun,
        local_lights: m.local_lights,
        morning: clone_slot(&m.morning),
        afternoon: clone_slot(&m.afternoon),
        night: clone_slot(&m.night),
        cave: clone_slot(&m.cave),
    }
}

fn clone_slot(s: &LandMaterialUniformsPresets) -> LandMaterialUniformsPresets {
    LandMaterialUniformsPresets {
        global_lighting: s.global_lighting,
        client_lighting: s.client_lighting,
        client_shadows: s.client_shadows,
        effects: s.effects,
        lighting: s.lighting,
        land_lighting: s.land_lighting,
        sun: s.sun,
    }
}

// ---------------------------------------------------------------------------

fn setup_uniform_state(mut commands: Commands, shader_presets: Res<LandShaderModePresets>) {
    log_system_add_startup::<ShaderPresetsPlugin>(StartupSystems::LoadStartupUOFiles, fname!());

    let state = uniform_state_from_presets(&shader_presets);

    commands.insert_resource(state);
}

fn uniform_state_from_presets(source: &LandShaderModePresets) -> UniformState {
    uniform_state_of_preset(source, &source.default_preset)
}

fn uniform_state_of_preset(source: &LandShaderModePresets, preset_key: &str) -> UniformState {
    let preset = get_preset_slot(source, preset_key).unwrap_or_else(|| {
        let msg = format!(
            "Invalid active preset '{}', falling back to classic.morning",
            preset_key
        );
        console_logger::one(LogSev::Warn, LogAbout::Settings, &msg);
        &source.classic.morning
    });

    let global_lighting = preset_scene_multiplier(preset);
    let style = preset_key_group(preset_key).and_then(|group| get_preset_group(source, group));
    let local_lights = style.and_then(|slots| slots.local_lights);
    let land_texture_variation = style.and_then(|slots| slots.land_texture_variation);
    // An invalid active preset falls back to classic.morning, and so to Classic's light cover.
    let light_cover = style.map_or(source.classic.light_cover, |slots| slots.light_cover);
    let player_floor_rule = style.and_then(|slots| slots.player_floor_rule);
    let mobile_sharpening = style.map_or(source.classic.mobile_sharpening, |slots| slots.mobile_sharpening);
    let covered_sun = style.map_or(source.classic.covered_sun, |slots| slots.covered_sun);
    let mut state = UniformState {
        effects: preset.effects,
        lighting: preset.lighting,
        land_lighting: preset.land_lighting,
        global_lighting,
        client_lighting: preset.client_lighting,
        client_shadows: preset.client_shadows,
        local_lights,
        land_texture_variation,
        light_cover,
        player_floor_rule,
        mobile_sharpening,
        covered_sun,
        sun: preset.sun,
        dirty: true,
        active_preset: preset_key.to_string(),
    };
    state.sync_local_light_intensity();
    state.sync_land_texture_variation();
    state.sync_mobile_sharpening();
    state.sync_covered_sun();
    state
}

/// The scene multiplier a preset slot applies: its `global_lighting`, or the identity in the styles without one
/// (KR-like and Enhanced).
pub fn preset_scene_multiplier(preset: &LandMaterialUniformsPresets) -> f32 {
    preset.global_lighting.unwrap_or(CLIENT_LIT_SCENE_MULTIPLIER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::lighting::light_cover::{LightCover, LightCoverRule};
    use crate::render::terrain::mesh_material::{
        GlobalLightingUniforms, LandEffectsUniform, LandLightingUniforms, PlayerFloorRule,
        SunAngles,
    };

    fn slot(mode: u32, global_lighting: f32, exposure: f32) -> LandMaterialUniformsPresets {
        LandMaterialUniformsPresets {
            global_lighting: Some(global_lighting),
            client_lighting: None,
            client_shadows: None,
            effects: LandEffectsUniform {
                shading_mode: mode,
                ..Default::default()
            },
            lighting: GlobalLightingUniforms {
                exposure,
                ..Default::default()
            },
            land_lighting: LandLightingUniforms::default(),
            sun: SunAngles::default(),
        }
    }

    fn mode(base_mode: u32, base_global: f32) -> LandRenderStylePresetsPerMode {
        LandRenderStylePresetsPerMode {
            land_texture_variation: None,
            light_cover: LightCover::ClassicUo,
            player_floor_rule: None,
            mobile_sharpening: crate::render::terrain::mesh_material::MOBILE_SHARPENING_OFF,
            covered_sun: crate::render::terrain::mesh_material::COVERED_SUN_FULL,
            local_lights: None,
            morning: slot(base_mode, base_global, 1.0),
            afternoon: slot(base_mode, base_global + 0.1, 1.1),
            night: slot(base_mode, base_global + 0.2, 1.2),
            cave: slot(base_mode, base_global + 0.3, 1.3),
        }
    }

    fn presets() -> LandShaderModePresets {
        LandShaderModePresets {
            classic: mode(0, 1.0),
            enhanced: mode(1, 2.0),
            kr: mode(2, 3.0),
            painterly: mode(2, 4.0),
            default_preset: "kr.afternoon".to_string(),
        }
    }

    #[test]
    fn uniform_state_uses_effective_preset_resource() {
        let source = presets();
        let state = uniform_state_from_presets(&source);

        assert_eq!(state.active_preset, "kr.afternoon");
        assert_eq!(state.effects.shading_mode, 2);
        assert_eq!(state.global_lighting, 3.1);
        assert_eq!(state.lighting.exposure, 1.1);
    }

    #[test]
    fn saving_active_slot_preserves_other_effective_preset_slots() {
        let source = presets();
        let mut state = uniform_state_from_presets(&source);
        state.active_preset = "classic.morning".to_string();
        state.global_lighting = 0.25;
        state.lighting.exposure = 0.75;

        let saved = build_save_presets(&state, &source);

        assert_eq!(saved.classic.morning.global_lighting, Some(0.25));
        assert_eq!(saved.classic.morning.lighting.exposure, 0.75);
        assert_eq!(saved.kr.afternoon.global_lighting, Some(3.1));
        assert_eq!(saved.kr.afternoon.lighting.exposure, 1.1);
        assert_eq!(saved.default_preset, "classic.morning");
    }

    #[test]
    fn painterly_presets_are_their_own_slots() {
        let mut effective = presets();
        let mut state = uniform_state_from_presets(&effective);
        state.active_preset = "painterly.night".to_string();
        state.global_lighting = 9.0;

        store_active_preset(&mut effective, &state);

        assert_eq!(effective.painterly.night.global_lighting, Some(9.0));
        assert_eq!(effective.kr.night.global_lighting, Some(3.2));
        assert_eq!(effective.default_preset, "painterly.night");
    }

    #[test]
    fn storing_active_preset_updates_only_its_combination() {
        let mut effective = presets();
        let mut state = uniform_state_from_presets(&effective);
        state.active_preset = "classic.cave".to_string();
        state.global_lighting = 9.0;
        state.lighting.exposure = 8.0;

        store_active_preset(&mut effective, &state);

        assert_eq!(effective.classic.cave.global_lighting, Some(9.0));
        assert_eq!(effective.classic.cave.lighting.exposure, 8.0);
        assert_eq!(effective.classic.morning.global_lighting, Some(1.0));
        assert_eq!(effective.enhanced.cave.global_lighting, Some(2.3));
        assert_eq!(effective.default_preset, "classic.cave");
    }

    #[test]
    fn resetting_preset_restores_only_the_active_factory_combination() {
        let factory = presets();
        let mut effective = presets();
        effective.classic.morning.global_lighting = Some(9.0);
        effective.classic.cave.lighting.exposure = 8.0;
        effective.enhanced.afternoon.global_lighting = Some(7.0);
        effective.default_preset = "classic.cave".to_string();

        assert!(reset_preset_to_factory(
            &mut effective,
            &factory,
            "classic.cave",
        ));

        assert_eq!(effective.classic.morning.global_lighting, Some(9.0));
        assert_eq!(effective.classic.cave.lighting.exposure, 1.3);
        assert_eq!(effective.enhanced.afternoon.global_lighting, Some(7.0));
        assert_eq!(effective.default_preset, "classic.cave");
    }

    /// The shader window shows a style's local lights with the slot's values, so resetting a slot resets them too.
    #[test]
    fn resetting_a_preset_restores_its_style_local_lights() {
        use crate::render::lighting::static_lights::ClientLocalLightSource;
        let local_lights = |source, light_mul_intensity| ClientLocalLights {
            source,
            light_sprites_intensity: 1.0,
            light_mul_intensity,
            centre_on_items: true,
        };
        let mut factory = presets();
        factory.kr.local_lights = Some(local_lights(ClientLocalLightSource::LightSprites, 1.0));
        factory.enhanced.local_lights = factory.kr.local_lights;
        let mut effective = presets();
        effective.kr.local_lights = Some(local_lights(ClientLocalLightSource::LightMul, 0.5));
        effective.enhanced.local_lights = effective.kr.local_lights;

        assert!(reset_preset_to_factory(&mut effective, &factory, "kr.night"));

        assert_eq!(effective.kr.local_lights, factory.kr.local_lights);
        assert_eq!(effective.enhanced.local_lights, Some(local_lights(ClientLocalLightSource::LightMul, 0.5)));
    }

    /// The shader window shows a style's light cover with the slot's values, so resetting a slot resets it too, and
    /// only in that style.
    #[test]
    fn resetting_a_preset_restores_its_style_light_cover() {
        let factory = presets();
        let mut effective = presets();
        effective.kr.light_cover = LightCover::Clients;
        effective.classic.light_cover = LightCover::Clients;

        assert!(reset_preset_to_factory(&mut effective, &factory, "kr.night"));

        assert_eq!(effective.kr.light_cover, LightCover::ClassicUo);
        assert_eq!(effective.classic.light_cover, LightCover::Clients);
    }

    /// The light cover belongs to the style: storing the live state writes it to the active group, and loading a
    /// style's preset reads it back.
    #[test]
    fn the_light_cover_is_stored_in_and_read_from_its_style() {
        let mut source = presets();
        source.default_preset = "painterly.night".to_string();
        source.painterly.light_cover = LightCover::Clients;
        let mut u = uniform_state_from_presets(&source);
        assert_eq!(u.light_cover, LightCover::Clients);

        u.light_cover = LightCover::ClassicUo;
        u.active_preset = "enhanced.cave".to_string();
        let mut stored = presets();
        stored.enhanced.light_cover = LightCover::Clients;
        store_active_preset(&mut stored, &u);
        assert_eq!(stored.enhanced.light_cover, LightCover::ClassicUo);
        assert_eq!(stored.painterly.light_cover, LightCover::ClassicUo);

        // Undo brings the saved value back.
        u.light_cover = LightCover::Clients;
        undo_to_saved(&mut u, &SavedShaderPresets(stored));
        assert_eq!(u.light_cover, LightCover::ClassicUo);
    }

    /// Undo after a switch of style or time of day gives the preset in view its own saved values, not those of the
    /// preset that was in view at the save, which closing the window would then store in the wrong slot.
    #[test]
    fn undo_restores_the_active_preset_after_a_switch() {
        const EDITED: f32 = 0.25;
        const TRANSITION_FLAGS: u32 = 3;
        let saved = SavedShaderPresets(presets());
        let mut effective = presets();
        let mut u = uniform_state_from_presets(&effective);
        assert_eq!(u.active_preset, "kr.afternoon");

        // An edit of the first preset, a switch, then an edit of the second.
        u.lighting.exposure = EDITED;
        store_active_preset(&mut effective, &u);
        u = uniform_state_of_preset(&effective, "classic.morning");
        u.lighting.exposure = EDITED;
        u.global_lighting = EDITED;
        u.effects.enable_water_animation = 1 - u.effects.enable_water_animation;
        u.effects.terrain_transition_flags = TRANSITION_FLAGS;
        undo_to_saved(&mut u, &saved);

        assert_eq!(u.active_preset, "classic.morning");
        assert_eq!(u.effects.shading_mode, 0);
        assert_eq!(u.lighting.exposure, saved.0.classic.morning.lighting.exposure);
        assert_eq!(u.global_lighting, 1.0);
        assert_eq!(u.effects.enable_water_animation, saved.0.kr.afternoon.effects.enable_water_animation);
        assert_eq!(u.effects.terrain_transition_flags, TRANSITION_FLAGS);
        assert!(u.dirty);

        // The first preset keeps its edit, as no undo was asked for it.
        let closed = build_save_presets(&u, &effective);
        assert_eq!(closed.classic.morning.global_lighting, Some(1.0));
        assert_eq!(closed.kr.afternoon.lighting.exposure, EDITED);
    }

    /// "clients" is the KR client's rule in KR-like and UOD-Painterly, which draws KR-like's light sprites, and the
    /// Enhanced client's in Enhanced and Classic.
    #[test]
    fn the_clients_light_cover_follows_kr_in_kr_like_and_painterly() {
        let mut source = presets();
        for group in PRESET_GROUPS {
            get_preset_group_mut(&mut source, group).expect("group").light_cover = LightCover::Clients;
        }
        for (group, rule) in [
            (CLASSIC_PRESET_GROUP, LightCoverRule::EnhancedClient),
            (ENHANCED_PRESET_GROUP, LightCoverRule::EnhancedClient),
            (KR_PRESET_GROUP, LightCoverRule::KrClient),
            (PAINTERLY_PRESET_GROUP, LightCoverRule::KrClient),
        ] {
            source.default_preset = format!("{group}.night");
            assert_eq!(uniform_state_from_presets(&source).light_cover_rule(), rule, "{group}");
        }
        source.kr.light_cover = LightCover::ClassicUo;
        source.default_preset = "kr.night".to_string();
        assert_eq!(uniform_state_from_presets(&source).light_cover_rule(), LightCoverRule::ClassicUo);
    }

    const BUNDLED_FACTORY_PRESETS: &str = include_str!("../../assets/defaults/shader_presets.toml");
    const BUNDLED_LAND_SETTINGS: &str = include_str!("../../assets/settings/shaders/land.toml");

    fn parse(text: &str) -> eyre::Result<LandShaderModePresets> {
        uocf::utils::config_toml::parse_strict("shader_presets.toml", text)
    }

    #[test]
    fn bundled_shader_preset_files_parse_strictly() {
        parse(BUNDLED_FACTORY_PRESETS).unwrap_or_else(|error| panic!("{error}"));
        parse(BUNDLED_LAND_SETTINGS).unwrap_or_else(|error| panic!("{error}"));
    }

    /// A fresh install starts from the shipped land.toml, and Reset to Factory from the factory presets: they must be
    /// the same values, or the first reset changes a preset the user never edited.
    #[test]
    fn bundled_land_settings_match_the_factory_presets() {
        let shipped: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("shipped");
        let factory: toml::Table = toml::from_str(BUNDLED_FACTORY_PRESETS).expect("factory");
        assert_eq!(shipped, factory);
    }

    #[test]
    fn shader_presets_reject_unknown_and_missing_keys() {
        let unknown = BUNDLED_FACTORY_PRESETS.replacen("exposure = ", "exposur = ", 1);
        let error = parse(&unknown).err().expect("unknown key").to_string();
        assert!(error.contains("unknown field `exposur`, expected one of `enable_fog`"), "{error}");
        assert!(error.contains("line "), "{error}");

        let padded = BUNDLED_FACTORY_PRESETS.replacen("exposure = ", "_pad0_ = 0.0\nexposure = ", 1);
        let error = parse(&padded).err().expect("layout padding is not a setting").to_string();
        assert!(error.contains("unknown field `_pad0_`"), "{error}");

        let missing = BUNDLED_FACTORY_PRESETS.replacen("tone_curve = ", "# tone_curve = ", 1);
        let error = parse(&missing).err().expect("missing key").to_string();
        assert!(error.contains("missing field `tone_curve`"), "{error}");
    }

    #[test]
    fn cached_shader_settings_drop_retired_keys_and_fill_new_ones() {
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let cache = BUNDLED_LAND_SETTINGS
            .replacen("[classic.morning.effects]\n", "[classic.morning.effects]\n_pad_eff0 = 0.0\n", 1)
            .replacen("tone_curve = 0\n", "", 1);
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &cache, &bundled).expect("lenient load");
        assert_eq!(
            load.warnings,
            [
                "land.toml: missing key `classic.morning.lighting.tone_curve` filled from the default",
                "land.toml: unknown key `classic.morning.effects._pad_eff0` dropped",
            ]
        );
        let rewritten = toml::to_string_pretty(&load.value).expect("serialize");
        parse(&rewritten).expect("rewritten file is complete");
    }

    #[test]
    fn cached_kr_like_presets_from_before_painterly_become_painterly() {
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let painterly_start = BUNDLED_LAND_SETTINGS.find("[painterly.morning]\n").expect("painterly group");
        assert!(!BUNDLED_LAND_SETTINGS[painterly_start..].contains("\n[kr."), "painterly is the last group");
        // Before UOD-Painterly, `kr` held the painterly look: the bundled painterly group renamed to `kr`, with an edit.
        let painterly = &BUNDLED_LAND_SETTINGS[painterly_start..];
        let kr_start = BUNDLED_LAND_SETTINGS.find("[kr.morning").expect("kr group");
        let old_cache = format!(
            "{}{}",
            &BUNDLED_LAND_SETTINGS[..kr_start],
            painterly
                .replace("[painterly.", "[kr.")
                .replacen("[kr.night]\nglobal_lighting = ", "[kr.night]\nglobal_lighting = 0.125\n# ", 1)
        )
        .replacen("default_preset = \"classic.morning\"", "default_preset = \"kr.night\"", 1);

        let migrated = migrate_cached_kr_to_painterly(&old_cache).expect("migrated");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &migrated, &bundled).expect("lenient load");

        assert_eq!(load.warnings, ["land.toml: missing key `kr` filled from the default"]);
        assert_eq!(load.value.painterly.night.global_lighting, Some(0.125));
        assert_eq!(load.value.kr.night.client_lighting, bundled.kr.night.client_lighting);
        assert_eq!(load.value.default_preset, "kr.night");
        assert!(migrate_cached_kr_to_painterly(BUNDLED_LAND_SETTINGS).is_none());
    }

    /// Every style dims by the light levels ServUO sends: KR-like and Enhanced through the client composite at the
    /// client's night map, UOD-Painterly through the same composite without the night map's blue (strength 0, its own
    /// colour), and Classic by the Classic client's rule, with no night map. Classic and UOD-Painterly keep their
    /// afternoon's scene multiplier at night and in caves: the light level alone dims them.
    #[test]
    fn bundled_presets_dim_every_style_by_the_light_level() {
        const DAY: u32 = 0;
        const NIGHT: u32 = 12;
        const DUNGEON: u32 = 26;
        const PAINTERLY_STRENGTH: f32 = MIN_NIGHT_OVERLAY_STRENGTH;
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let presets = parse(text).expect("bundled");
            validate_preset_lighting(&presets).unwrap_or_else(|error| panic!("{name}: {error}"));
            for (group, strength) in [
                (&presets.kr, Some(CLIENT_NIGHT_OVERLAY_STRENGTH)),
                (&presets.enhanced, Some(CLIENT_NIGHT_OVERLAY_STRENGTH)),
                (&presets.painterly, Some(PAINTERLY_STRENGTH)),
                (&presets.classic, None),
            ] {
                for (slot, level) in
                    [(&group.morning, DAY), (&group.afternoon, DAY), (&group.night, NIGHT), (&group.cave, DUNGEON)]
                {
                    let expected = ClientNightLighting {
                        light_level: level,
                        overlay_strength: strength,
                        overlay_color: strength.map(|_| NIGHT_MAP_MEAN),
                    };
                    assert_eq!(slot.client_lighting, Some(expected), "{name}");
                }
            }
            for group in [&presets.classic, &presets.painterly] {
                for slot in [&group.night, &group.cave] {
                    assert_eq!(slot.global_lighting, group.afternoon.global_lighting, "{name}");
                }
            }
        }
    }

    /// A Classic `client_lighting` with the night overlay controls, or another style's without them, is refused in a
    /// hand-written file and fixed in a cached one.
    #[test]
    fn the_night_overlay_controls_are_every_style_s_but_classic_s() {
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut presets = clone_presets(&bundled);
        presets.classic.night.client_lighting.as_mut().unwrap().overlay_strength = Some(CLIENT_NIGHT_OVERLAY_STRENGTH);
        presets.painterly.cave.client_lighting.as_mut().unwrap().overlay_color = None;
        let error = validate_preset_lighting(&presets).expect_err("refused").to_string();
        assert!(error.contains("`classic.night.client_lighting`: `overlay_strength` is not a setting there"), "{error}");
        assert!(error.contains("`painterly.cave.client_lighting`: missing `overlay_color`"), "{error}");

        let warnings = normalize_cached_preset_lighting(&mut presets, &bundled, "land.toml");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert_eq!(presets.classic.night.client_lighting, bundled.classic.night.client_lighting);
        assert_eq!(presets.painterly.cave.client_lighting, bundled.painterly.cave.client_lighting);
        validate_preset_lighting(&presets).expect("normalized");
    }

    /// A cached land.toml from before Classic and UOD-Painterly dimmed by the light level: their `client_lighting` is
    /// filled from the defaults, and their own `global_lighting` stays.
    #[test]
    fn cached_classic_and_painterly_presets_take_the_default_light_levels() {
        const OLD_NIGHT_GLOBAL_LIGHTING: f32 = 0.82;
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut old = clone_presets(&bundled);
        old.classic.night.client_lighting = None;
        old.classic.night.global_lighting = Some(OLD_NIGHT_GLOBAL_LIGHTING);
        old.painterly.cave.client_lighting = None;
        let text = toml::to_string_pretty(&old).expect("serialize");
        let mut load = uocf::utils::config_toml::parse_app_state("land.toml", &text, &bundled).expect("lenient load");
        assert_eq!(load.warnings.len(), 2, "{:?}", load.warnings);
        assert!(normalize_cached_preset_lighting(&mut load.value, &bundled, "land.toml").is_empty());
        assert_eq!(load.value.classic.night.client_lighting, bundled.classic.night.client_lighting);
        assert_eq!(load.value.classic.night.global_lighting, Some(OLD_NIGHT_GLOBAL_LIGHTING));
        assert_eq!(load.value.painterly.cave.client_lighting, bundled.painterly.cave.client_lighting);
        validate_preset_lighting(&load.value).expect("complete");
    }

    /// KR-like, Enhanced and UOD-Painterly each have one `local_lights` table, the light sprites at their own
    /// intensity, centred on their items, in both bundled files; Classic has none. UOD-Painterly's sprites light the
    /// ground at 0.85, where they match the mean brightness its light.mul decals gave the lit ground.
    #[test]
    fn bundled_presets_give_the_light_sprite_styles_their_local_lights() {
        use crate::render::lighting::static_lights::ClientLocalLightSource;
        use crate::render::terrain::mesh_material::NEUTRAL_LOCAL_LIGHT_INTENSITY;
        const PAINTERLY_LIGHT_SPRITES_INTENSITY: f32 = 0.85;
        let expected = ClientLocalLights {
            source: ClientLocalLightSource::LightSprites,
            light_sprites_intensity: NEUTRAL_LOCAL_LIGHT_INTENSITY,
            light_mul_intensity: NEUTRAL_LOCAL_LIGHT_INTENSITY,
            centre_on_items: true,
        };
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let presets = parse(text).expect("bundled");
            for (group, slots) in preset_groups(&presets) {
                let expected = match group {
                    PAINTERLY_PRESET_GROUP => {
                        ClientLocalLights { light_sprites_intensity: PAINTERLY_LIGHT_SPRITES_INTENSITY, ..expected }
                    }
                    _ => expected,
                };
                let local_lights = preset_group_draws_light_sprites(group).then_some(expected);
                assert_eq!(slots.local_lights, local_lights, "{name} {group}");
            }
        }
    }

    /// The land texture variation is a style setting of KR-like, Enhanced and UOD-Painterly, on in every bundled
    /// preset and so in the shaders' flag at each of their slots; Classic has none.
    #[test]
    fn bundled_presets_turn_the_land_texture_variation_on_in_every_style_but_classic() {
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let mut presets = parse(text).expect("bundled");
            for (group, slots) in preset_groups(&presets) {
                let expected = preset_group_has_land_texture_variation(group).then_some(true);
                assert_eq!(slots.land_texture_variation, expected, "{name} {group}");
            }
            assert!(!preset_group_has_land_texture_variation(CLASSIC_PRESET_GROUP));
            for (group, period, _) in preset_slots(&clone_presets(&presets)) {
                presets.default_preset = format!("{group}.{period}");
                let state = uniform_state_from_presets(&presets);
                let expected = u32::from(preset_group_has_land_texture_variation(group));
                assert_eq!(state.effects.land_texture_variation, expected, "{name} {group}.{period}");
            }
        }
    }

    /// A hand-written file must give every style but Classic its land texture variation, as a boolean, and Classic
    /// none.
    #[test]
    fn hand_written_land_texture_variation_is_strict() {
        const BUNDLED_KR_LINE: &str = "[kr]\nland_texture_variation = true\n";
        let not_bool = BUNDLED_FACTORY_PRESETS.replacen(BUNDLED_KR_LINE, "[kr]\nland_texture_variation = 1\n", 1);
        let error = parse(&not_bool).err().expect("not a boolean").to_string();
        assert!(error.contains("invalid type: integer `1`, expected a boolean"), "{error}");

        let mut presets = parse(BUNDLED_FACTORY_PRESETS).expect("bundled");
        presets.classic.land_texture_variation = Some(true);
        presets.kr.land_texture_variation = None;
        let error = validate_preset_lighting(&presets).expect_err("misplaced variation").to_string();
        for expected in ["`classic.land_texture_variation` is not a setting there", "missing `kr.land_texture_variation`"] {
            assert!(error.contains(expected), "{error}");
        }
    }

    /// A cache from before the land texture variation takes the default, on, with a warning; one with it in Classic
    /// loses it; a style's choice is written and read back, and Reset to Factory restores the style's default. A cache
    /// the app wrote with the variation off, the default before, keeps it off: the lenient load fills only what a file
    /// lacks.
    #[test]
    fn cached_land_texture_variation_is_filled_kept_or_dropped() {
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut older: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        older[KR_PRESET_GROUP].as_table_mut().expect("kr").remove("land_texture_variation");
        let older = toml::to_string(&older).expect("serialize");
        let mut load = uocf::utils::config_toml::parse_app_state("land.toml", &older, &bundled).expect("lenient load");
        load.warnings.extend(normalize_cached_preset_lighting(&mut load.value, &bundled, "land.toml"));
        assert_eq!(load.warnings, ["land.toml: missing key `kr.land_texture_variation` filled from the default"]);
        assert_eq!(load.value.kr.land_texture_variation, Some(true));

        let mut cached = clone_presets(&bundled);
        cached.classic.land_texture_variation = Some(true);
        let warnings = normalize_cached_preset_lighting(&mut cached, &bundled, "land.toml");
        assert_eq!(warnings, ["land.toml: `classic.land_texture_variation` dropped: Classic draws no KR or Enhanced materials"]);
        assert_eq!(cached.classic.land_texture_variation, None);

        let mut on_painterly = clone_presets(&bundled);
        on_painterly.default_preset = "painterly.cave".to_string();
        let mut state = uniform_state_from_presets(&on_painterly);
        assert_eq!(state.effects.land_texture_variation, 1);
        state.land_texture_variation = Some(false);
        state.sync_land_texture_variation();
        assert_eq!(state.effects.land_texture_variation, 0);
        let written = toml::to_string_pretty(&build_save_presets(&state, &bundled)).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        let mut saved = load.value;
        assert!(normalize_cached_preset_lighting(&mut saved, &bundled, "land.toml").is_empty());
        assert_eq!(saved.painterly.land_texture_variation, Some(false));
        assert_eq!(saved.kr.land_texture_variation, Some(true));
        assert_eq!(saved.classic.land_texture_variation, None);
        // The slot's effects keep no flag of their own: the style's setting is the one source.
        assert_eq!(saved.painterly.cave.effects.land_texture_variation, 0);

        assert!(reset_preset_to_factory(&mut saved, &bundled, "painterly.morning"));
        assert_eq!(saved.painterly.land_texture_variation, Some(true));
    }

    /// Every style ships with the mobiles' sharpening at the file's strengths; a cache from before it gets them, with a
    /// warning, one out of range is clamped, and a style's multiplier is written and read back and reaches the shaders'
    /// uniform.
    #[test]
    fn mobile_sharpening_ships_as_listed_and_is_filled_clamped_and_kept() {
        use crate::render::terrain::mesh_material::MOBILE_SHARPENING_AS_LISTED;
        const STRENGTH: f32 = 0.4;
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let presets = parse(text).expect("bundled");
            for (group, slots) in preset_groups(&presets) {
                assert_eq!(slots.mobile_sharpening, MOBILE_SHARPENING_AS_LISTED, "{name} {group}");
            }
        }

        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut older: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        older[ENHANCED_PRESET_GROUP].as_table_mut().expect("enhanced").remove("mobile_sharpening");
        let older = toml::to_string(&older).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &older, &bundled).expect("lenient load");
        assert_eq!(load.warnings, ["land.toml: missing key `enhanced.mobile_sharpening` filled from the default"]);
        assert_eq!(load.value.enhanced.mobile_sharpening, MOBILE_SHARPENING_AS_LISTED);

        let mut cached = clone_presets(&bundled);
        cached.kr.mobile_sharpening = *MOBILE_SHARPENING_RANGE.end() * 2.0;
        assert_eq!(normalize_cached_preset_lighting(&mut cached, &bundled, "land.toml").len(), 1);
        assert_eq!(cached.kr.mobile_sharpening, *MOBILE_SHARPENING_RANGE.end());

        let mut on_enhanced = clone_presets(&bundled);
        on_enhanced.default_preset = "enhanced.night".to_string();
        let mut state = uniform_state_from_presets(&on_enhanced);
        state.mobile_sharpening = STRENGTH;
        state.sync_mobile_sharpening();
        assert_eq!(state.effects.mobile_sharpening, STRENGTH);
        let written = toml::to_string_pretty(&build_save_presets(&state, &bundled)).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.enhanced.mobile_sharpening, STRENGTH);
        assert_eq!(load.value.classic.mobile_sharpening, MOBILE_SHARPENING_AS_LISTED);
        let mut saved = load.value;
        saved.default_preset = "enhanced.morning".to_string();
        assert_eq!(uniform_state_from_presets(&saved).effects.mobile_sharpening, STRENGTH);
    }

    /// Classic, Enhanced and KR-like ship with the open sun under a cover and UOD-Painterly with less; a cache from
    /// before it gets the defaults, with a warning, one out of range is clamped, and a style's share is written and read
    /// back and reaches the shaders' uniform.
    #[test]
    fn covered_sun_ships_per_style_and_is_filled_clamped_and_kept() {
        use crate::render::terrain::mesh_material::{covered_sun_cut, COVERED_SUN_FULL};
        const SHARE: f32 = 0.25;
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let presets = parse(text).expect("bundled");
            for (group, slots) in preset_groups(&presets) {
                let open_sun = group != PAINTERLY_PRESET_GROUP;
                assert_eq!(slots.covered_sun == COVERED_SUN_FULL, open_sun, "{name} {group}");
                assert!(COVERED_SUN_RANGE.contains(&slots.covered_sun), "{name} {group}");
            }
        }

        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut older: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        older[PAINTERLY_PRESET_GROUP].as_table_mut().expect("painterly").remove("covered_sun");
        let older = toml::to_string(&older).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &older, &bundled).expect("lenient load");
        assert_eq!(load.warnings, ["land.toml: missing key `painterly.covered_sun` filled from the default"]);
        assert_eq!(load.value.painterly.covered_sun, bundled.painterly.covered_sun);

        let mut cached = clone_presets(&bundled);
        cached.kr.covered_sun = *COVERED_SUN_RANGE.end() * 2.0;
        assert_eq!(normalize_cached_preset_lighting(&mut cached, &bundled, "land.toml").len(), 1);
        assert_eq!(cached.kr.covered_sun, *COVERED_SUN_RANGE.end());

        let mut on_enhanced = clone_presets(&bundled);
        on_enhanced.default_preset = "enhanced.night".to_string();
        let mut state = uniform_state_from_presets(&on_enhanced);
        assert_eq!(state.effects.covered_sun_cut, 0.0);
        state.covered_sun = SHARE;
        state.sync_covered_sun();
        assert_eq!(state.effects.covered_sun_cut, covered_sun_cut(SHARE));
        let written = toml::to_string_pretty(&build_save_presets(&state, &bundled)).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.enhanced.covered_sun, SHARE);
        assert_eq!(load.value.classic.covered_sun, COVERED_SUN_FULL);
        let mut saved = load.value;
        saved.default_preset = "enhanced.morning".to_string();
        assert_eq!(uniform_state_from_presets(&saved).effects.covered_sun_cut, covered_sun_cut(SHARE));
    }

    /// Every style has its light cover, Dynamapper's rule by default, in both bundled files.
    #[test]
    fn bundled_presets_give_every_style_the_uod_light_cover() {
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let presets = parse(text).expect("bundled");
            for (group, slots) in preset_groups(&presets) {
                assert_eq!(slots.light_cover, LightCover::Uod, "{name} {group}");
            }
        }
    }

    /// A hand-written file must give every style a known light cover; a cached land.toml takes the default for a
    /// missing or unknown one, with a warning.
    #[test]
    fn hand_written_light_cover_is_strict_and_cached_is_filled() {
        const BUNDLED_LIGHT_COVER_LINE: &str = "[classic]\nlight_cover = \"uod\"\n";
        assert!(BUNDLED_FACTORY_PRESETS.contains(BUNDLED_LIGHT_COVER_LINE));
        let missing = BUNDLED_FACTORY_PRESETS.replacen(BUNDLED_LIGHT_COVER_LINE, "[classic]\n", 1);
        let error = parse(&missing).err().expect("missing light cover").to_string();
        assert!(error.contains("missing field `light_cover`"), "{error}");
        let unknown = BUNDLED_FACTORY_PRESETS.replacen(BUNDLED_LIGHT_COVER_LINE, "[classic]\nlight_cover = \"none\"\n", 1);
        let error = parse(&unknown).err().expect("unknown light cover").to_string();
        assert!(error.contains("unknown variant `none`, expected one of `uod`, `classicuo`, `clients`"), "{error}");
        let clients =
            BUNDLED_FACTORY_PRESETS.replacen(BUNDLED_LIGHT_COVER_LINE, "[classic]\nlight_cover = \"clients\"\n", 1);
        assert_eq!(parse(&clients).expect("clients").classic.light_cover, LightCover::Clients);

        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut older: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        older[KR_PRESET_GROUP].as_table_mut().expect("group").remove("light_cover");
        older[ENHANCED_PRESET_GROUP]
            .as_table_mut()
            .expect("group")
            .insert("light_cover".to_string(), toml::Value::String("roofs".to_string()));
        older[CLASSIC_PRESET_GROUP]
            .as_table_mut()
            .expect("group")
            .insert("light_cover".to_string(), toml::Value::String("clients".to_string()));
        let older = toml::to_string(&older).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &older, &bundled).expect("lenient load");
        assert_eq!(load.warnings.len(), 2, "{:?}", load.warnings);
        assert!(load.warnings.contains(&"land.toml: missing key `kr.light_cover` filled from the default".to_string()));
        assert!(load.warnings.iter().any(|warning| warning.starts_with(
            "land.toml: invalid value \"roofs\" of key `enhanced.light_cover` reset to the default"
        )), "{:?}", load.warnings);
        assert_eq!(load.value.kr.light_cover, LightCover::Uod);
        assert_eq!(load.value.enhanced.light_cover, LightCover::Uod);
        assert_eq!(load.value.classic.light_cover, LightCover::Clients);
    }

    /// KR-like and UOD-Painterly alone choose their player floor rule, the KR client's in both bundled files; a
    /// hand-written file must give it to both and to no other style; a cached land.toml fills or drops it; the choice
    /// is stored in, read from and reset in its style.
    #[test]
    fn player_floor_rule_is_kr_likes_and_painterlys_alone() {
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let presets = parse(text).expect("bundled");
            for (group, slots) in preset_groups(&presets) {
                let expected = preset_group_has_player_floor_rule(group).then_some(PlayerFloorRule::Kr);
                assert_eq!(slots.player_floor_rule, expected, "{name} {group}");
            }
        }

        let mut presets = parse(BUNDLED_FACTORY_PRESETS).expect("bundled");
        presets.enhanced.player_floor_rule = Some(PlayerFloorRule::Kr);
        presets.kr.player_floor_rule = None;
        presets.painterly.player_floor_rule = None;
        let error = validate_preset_lighting(&presets).expect_err("misplaced rule").to_string();
        for expected in [
            "`enhanced.player_floor_rule` is not a setting there",
            "missing `kr.player_floor_rule`",
            "missing `painterly.player_floor_rule`",
        ] {
            assert!(error.contains(expected), "{error}");
        }

        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut cached = clone_presets(&bundled);
        cached.kr.player_floor_rule = None;
        cached.classic.player_floor_rule = Some(PlayerFloorRule::ClassicUo);
        let warnings = normalize_cached_preset_lighting(&mut cached, &bundled, "land.toml");
        assert_eq!(warnings, [
            "land.toml: `classic.player_floor_rule` dropped: only KR-like and UOD-Painterly choose it",
            "land.toml: missing key `kr.player_floor_rule` filled from the default",
        ]);
        assert_eq!((cached.kr.player_floor_rule, cached.classic.player_floor_rule), (Some(PlayerFloorRule::Kr), None));

        let mut on_kr = clone_presets(&bundled);
        on_kr.default_preset = "kr.night".to_string();
        let mut state = uniform_state_from_presets(&on_kr);
        assert_eq!(state.effective_player_floor_rule(), PlayerFloorRule::Kr);
        state.player_floor_rule = Some(PlayerFloorRule::ClassicUo);
        let mut saved = build_save_presets(&state, &bundled);
        assert_eq!(saved.kr.player_floor_rule, Some(PlayerFloorRule::ClassicUo));
        assert!(reset_preset_to_factory(&mut saved, &bundled, "kr.morning"));
        assert_eq!(saved.kr.player_floor_rule, Some(PlayerFloorRule::Kr));

        on_kr.default_preset = "painterly.night".to_string();
        let mut state = uniform_state_from_presets(&on_kr);
        assert_eq!(state.effective_player_floor_rule(), PlayerFloorRule::Kr);
        state.player_floor_rule = Some(PlayerFloorRule::ClassicUo);
        let saved = build_save_presets(&state, &bundled);
        assert_eq!(
            (saved.painterly.player_floor_rule, saved.kr.player_floor_rule),
            (Some(PlayerFloorRule::ClassicUo), Some(PlayerFloorRule::Kr))
        );

        on_kr.default_preset = "enhanced.night".to_string();
        let state = uniform_state_from_presets(&on_kr);
        assert_eq!((state.player_floor_rule, state.effective_player_floor_rule()), (None, PlayerFloorRule::ClassicUo));
    }

    /// A hand-written file must give KR-like, Enhanced and UOD-Painterly their local lights, complete and in range,
    /// and Classic none; the former per-slot source is an unknown key there.
    #[test]
    fn hand_written_local_lights_are_strict() {
        const BUNDLED_SOURCE_LINE: &str = "source = \"light_sprites\"\n";
        let unknown = BUNDLED_FACTORY_PRESETS.replacen(BUNDLED_SOURCE_LINE, "source = \"sprites\"\n", 1);
        let error = parse(&unknown).err().expect("unknown source").to_string();
        assert!(error.contains("unknown variant `sprites`, expected `light_sprites` or `light_mul`"), "{error}");
        let missing = BUNDLED_FACTORY_PRESETS.replacen("light_mul_intensity = 1.0\n", "", 1);
        let error = parse(&missing).err().expect("missing intensity").to_string();
        assert!(error.contains("missing field `light_mul_intensity`"), "{error}");
        let no_centring = BUNDLED_FACTORY_PRESETS.replacen("centre_on_items = true\n", "", 1);
        let error = parse(&no_centring).err().expect("missing centring").to_string();
        assert!(error.contains("missing field `centre_on_items`"), "{error}");
        let per_slot = BUNDLED_FACTORY_PRESETS
            .replacen("[kr.night.effects]\n", "local_light_source = \"light_mul\"\n[kr.night.effects]\n", 1);
        let error = parse(&per_slot).err().expect("per-slot source").to_string();
        assert!(error.contains("unknown field `local_light_source`"), "{error}");

        let mut presets = parse(BUNDLED_FACTORY_PRESETS).expect("bundled");
        presets.classic.local_lights = presets.kr.local_lights;
        presets.enhanced.local_lights = None;
        presets.kr.local_lights.as_mut().unwrap().light_mul_intensity = LOCAL_LIGHT_INTENSITY_RANGE.end() + 1.0;
        let error = validate_preset_lighting(&presets).expect_err("misplaced local lights").to_string();
        for expected in [
            "`classic.local_lights` is not a setting there",
            "missing `enhanced.local_lights`",
            "`kr.local_lights`: light_mul_intensity 5 is outside 0..=4",
        ] {
            assert!(error.contains(expected), "{error}");
        }
    }

    /// A cache from before the local lights were a per-style setting keeps a source in every client-lit slot: each is
    /// dropped with a warning and the style takes the defaults; one from before the centring takes it on. A cache's misplaced or out-of-range local lights are
    /// dropped or clamped, and a pick of light.mul with its intensities is written and read back.
    #[test]
    fn cached_local_lights_drop_the_per_slot_source_and_fill_clamp_or_drop_the_style_setting() {
        use crate::render::lighting::static_lights::ClientLocalLightSource;
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut older: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        for group in [ENHANCED_PRESET_GROUP, KR_PRESET_GROUP] {
            let group_table = older[group].as_table_mut().expect("group");
            group_table.remove("local_lights");
            for period in PRESET_PERIODS {
                let lighting = group_table[period]["client_lighting"].as_table_mut().expect("client lighting");
                lighting.insert("local_light_source".to_string(), toml::Value::String("light_mul".to_string()));
            }
        }
        let older = toml::to_string(&older).expect("serialize");
        let mut load = uocf::utils::config_toml::parse_app_state("land.toml", &older, &bundled).expect("lenient load");
        let mut dropped = Vec::new();
        for group in [ENHANCED_PRESET_GROUP, KR_PRESET_GROUP] {
            for period in PRESET_PERIODS {
                dropped.push(format!("land.toml: unknown key `{group}.{period}.client_lighting.local_light_source` dropped"));
            }
        }
        // The lenient load reports the unknown keys in the table's (alphabetical) order.
        dropped.sort();
        let mut expected: Vec<String> = [ENHANCED_PRESET_GROUP, KR_PRESET_GROUP]
            .into_iter()
            .map(|group| format!("land.toml: missing key `{group}.local_lights` filled from the default"))
            .collect();
        expected.extend(dropped);
        assert_eq!(load.warnings, expected);
        assert!(normalize_cached_preset_lighting(&mut load.value, &bundled, "land.toml").is_empty());
        assert_eq!(load.value.kr.local_lights, bundled.kr.local_lights);
        assert_eq!(load.value.enhanced.local_lights, bundled.enhanced.local_lights);

        // A cache from before the centring takes the bundled default, on, and keeps its other choices.
        let mut before_centring: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        let kr_local_lights = before_centring[KR_PRESET_GROUP]["local_lights"].as_table_mut().expect("local lights");
        kr_local_lights.remove("centre_on_items");
        kr_local_lights.insert("source".to_string(), toml::Value::String("light_mul".to_string()));
        let before_centring = toml::to_string(&before_centring).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &before_centring, &bundled).expect("lenient");
        assert_eq!(load.warnings, ["land.toml: missing key `kr.local_lights.centre_on_items` filled from the default"]);
        let kr_local_lights = load.value.kr.local_lights.expect("kr local lights");
        assert!(kr_local_lights.centre_on_items);
        assert_eq!(kr_local_lights.source, ClientLocalLightSource::LightMul);

        let mut cached = clone_presets(&bundled);
        cached.classic.local_lights = bundled.kr.local_lights;
        cached.enhanced.local_lights.as_mut().unwrap().light_sprites_intensity = -1.0;
        let warnings = normalize_cached_preset_lighting(&mut cached, &bundled, "land.toml");
        assert_eq!(
            warnings,
            [
                "land.toml: `classic.local_lights` dropped: only KR-like, Enhanced and UOD-Painterly choose their \
                 local lights",
                "land.toml: `enhanced.local_lights` clamped: light_sprites_intensity -1 is outside 0..=4",
            ]
        );
        assert_eq!(cached.enhanced.local_lights.map(|local_lights| local_lights.light_sprites_intensity), Some(0.0));
        assert_eq!(cached.classic.local_lights, None);

        const SPRITES_INTENSITY: f32 = 1.5;
        const LIGHT_MUL_INTENSITY: f32 = 0.6;
        let picked = ClientLocalLights {
            source: ClientLocalLightSource::LightMul,
            light_sprites_intensity: SPRITES_INTENSITY,
            light_mul_intensity: LIGHT_MUL_INTENSITY,
            centre_on_items: false,
        };
        let mut on_kr_night = clone_presets(&bundled);
        on_kr_night.default_preset = "kr.night".to_string();
        let mut state = uniform_state_from_presets(&on_kr_night);
        state.local_lights = Some(picked);
        let written = toml::to_string_pretty(&build_save_presets(&state, &bundled)).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &written, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert_eq!(load.value.kr.local_lights, Some(picked));
        assert_eq!(load.value.enhanced.local_lights, bundled.enhanced.local_lights);
        validate_preset_lighting(&load.value).expect("valid");
        let restored = uniform_state_from_presets(&load.value);
        assert_eq!(restored.local_lights, Some(picked));
        assert_eq!(restored.effects.local_light_intensity, LIGHT_MUL_INTENSITY);
    }

    #[test]
    fn hand_written_presets_must_dim_each_group_its_own_way() {
        let mut presets = parse(BUNDLED_FACTORY_PRESETS).expect("bundled");
        presets.kr.night.global_lighting = Some(1.0);
        presets.classic.cave.client_lighting = presets.enhanced.cave.client_lighting;
        presets.enhanced.morning.client_lighting = None;
        presets.painterly.cave.global_lighting = None;
        let error = validate_preset_lighting(&presets).expect_err("mixed dimming").to_string();
        for expected in [
            "`kr.night.global_lighting` is not a setting there",
            "`classic.cave.client_lighting`: `overlay_strength` is not a setting there",
            "missing `enhanced.morning.client_lighting`",
            "missing `painterly.cave.global_lighting`",
        ] {
            assert!(error.contains(expected), "{error}");
        }

        let mut presets = parse(BUNDLED_FACTORY_PRESETS).expect("bundled");
        presets.kr.cave.client_lighting.as_mut().unwrap().light_level = MAX_CLIENT_LIGHT_LEVEL + 1;
        let error = validate_preset_lighting(&presets).expect_err("out of range").to_string();
        assert!(error.contains("`kr.cave.client_lighting`: light_level 31 is above 30"), "{error}");
    }

    #[test]
    fn only_kr_like_has_the_client_shadows_and_draws_them_alone() {
        for (name, text) in [("shader_presets.toml", BUNDLED_FACTORY_PRESETS), ("land.toml", BUNDLED_LAND_SETTINGS)] {
            let presets = parse(text).expect("bundled");
            for (group, slots) in [
                (CLASSIC_PRESET_GROUP, &presets.classic),
                (ENHANCED_PRESET_GROUP, &presets.enhanced),
                (KR_PRESET_GROUP, &presets.kr),
                (PAINTERLY_PRESET_GROUP, &presets.painterly),
            ] {
                for slot in [&slots.morning, &slots.afternoon, &slots.night, &slots.cave] {
                    let expected = preset_group_uses_client_shadows(group).then_some(true);
                    assert_eq!(slot.client_shadows, expected, "{name} {group}");
                }
            }
            // KR-like's client shadow replaces its sprite shadows.
            for slot in [&presets.kr.morning, &presets.kr.afternoon, &presets.kr.night, &presets.kr.cave] {
                let effects = &slot.effects;
                assert_eq!(effects.art_shadow_strength, 0.0, "{name}");
                assert_eq!(effects.art_contact_shadow_strength, 0.0, "{name}");
                assert_eq!(effects.enable_art_projected_shadows, 0, "{name}");
                assert_eq!(effects.art_projected_shadow_strength, 0.0, "{name}");
            }
        }

        let mut presets = parse(BUNDLED_FACTORY_PRESETS).expect("bundled");
        presets.kr.night.client_shadows = None;
        presets.painterly.morning.client_shadows = Some(true);
        let error = validate_preset_lighting(&presets).expect_err("misplaced client shadows").to_string();
        assert!(error.contains("missing `kr.night.client_shadows`"), "{error}");
        assert!(error.contains("`painterly.morning.client_shadows` is not a setting there"), "{error}");

        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut cached = clone_presets(&bundled);
        cached.kr.cave.client_shadows = None;
        cached.classic.night.client_shadows = Some(false);
        let warnings = normalize_cached_preset_lighting(&mut cached, &bundled, "land.toml");
        assert_eq!(
            warnings,
            [
                "land.toml: `classic.night.client_shadows` dropped: only KR-like has the KR client's shadows",
                "land.toml: missing key `kr.cave.client_shadows` filled from the default",
            ]
        );
        assert_eq!(cached.kr.cave.client_shadows, Some(true));
        assert_eq!(cached.classic.night.client_shadows, None);
    }

    #[test]
    fn cached_settings_from_before_the_night_composite_drop_kr_and_enhanced_global_lighting() {
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        // A cache from before: KR-like and Enhanced had a global_lighting and no client_lighting.
        let mut old = clone_presets(&bundled);
        old.kr.night.client_lighting = None;
        old.kr.night.global_lighting = Some(0.5);
        old.enhanced.cave.client_lighting.as_mut().unwrap().overlay_strength = Some(MAX_NIGHT_OVERLAY_STRENGTH * 2.0);
        let text = toml::to_string_pretty(&old).expect("serialize");
        // The lenient merge fills the missing client_lighting and keeps global_lighting, a known key.
        let mut load = uocf::utils::config_toml::parse_app_state("land.toml", &text, &bundled).expect("lenient load");
        assert_eq!(load.warnings, ["land.toml: missing key `kr.night.client_lighting` filled from the default"]);

        let warnings = normalize_cached_preset_lighting(&mut load.value, &bundled, "land.toml");
        assert_eq!(
            warnings,
            [
                "land.toml: `enhanced.cave.client_lighting` fixed: overlay_strength 4 is outside 0..=2",
                "land.toml: `kr.night.global_lighting` dropped: KR-like and Enhanced have no scene multiplier",
            ]
        );
        assert_eq!(load.value.kr.night.global_lighting, None);
        assert_eq!(load.value.kr.night.client_lighting, bundled.kr.night.client_lighting);
        assert_eq!(
            load.value.enhanced.cave.client_lighting.and_then(|lighting| lighting.overlay_strength),
            Some(MAX_NIGHT_OVERLAY_STRENGTH)
        );
        validate_preset_lighting(&load.value).expect("normalized");
        let rewritten = toml::to_string_pretty(&load.value).expect("serialize");
        parse(&rewritten).expect("rewritten file is complete");
    }

    /// A cached file in the format before the KR tonemap gain was removed: every slot has `kr_tonemap_params` with
    /// `gain`, except `painterly.night`, left unset, and four-value grade colours and gloom parameters.
    fn cache_with_retired_lighting(gain: f64) -> toml::Table {
        let mut table: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        for group in PRESET_GROUPS {
            for period in PRESET_PERIODS {
                let lighting = table[group][period]["lighting"].as_table_mut().expect("lighting");
                let unset = group == PAINTERLY_PRESET_GROUP && period == "night";
                let x = if unset { 0.0 } else { gain };
                lighting.insert(RETIRED_KR_TONEMAP_KEY.to_string(), toml::Value::try_from([x, 0.0, 0.0, 0.0]).unwrap());
                for key in RETIRED_FOURTH_COMPONENT_KEYS {
                    lighting[key].as_array_mut().expect("array").push(toml::Value::Float(0.0));
                }
            }
        }
        table
    }

    #[test]
    fn cached_kr_tonemap_gain_folds_into_the_exposure_where_it_acted() {
        const GAIN: f64 = 0.5;
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let old = cache_with_retired_lighting(GAIN);
        let migrated = migrate_cached_retired_lighting(&toml::to_string(&old).unwrap(), &bundled).expect("migrated");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &migrated, &bundled).expect("lenient load");
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
        assert!(migrate_cached_retired_lighting(&migrated, &bundled).is_none(), "the fold applies once");
        assert!(migrate_cached_retired_lighting(BUNDLED_LAND_SETTINGS, &bundled).is_none());
        assert_eq!(bundled.painterly.morning.lighting.tone_curve, TONE_CURVE_PROFILE, "the fold is exercised");

        for group in PRESET_GROUPS {
            for period in PRESET_PERIODS {
                let key = format!("{group}.{period}");
                let before = get_preset_slot(&bundled, &key).unwrap();
                let after = get_preset_slot(&load.value, &key).unwrap();
                let acted = KR_PROFILE_PRESET_GROUPS.contains(&group) && before.lighting.tone_curve == TONE_CURVE_PROFILE;
                let gain = match (acted, key.as_str()) {
                    (false, _) => 1.0,
                    (true, "painterly.night") => RETIRED_KR_TONEMAP_DEFAULT_GAIN,
                    (true, _) => GAIN,
                };
                assert_eq!(after.lighting.exposure, (f64::from(before.lighting.exposure) * gain) as f32, "{key}");
                assert_eq!(after.lighting.grade_warm_color, before.lighting.grade_warm_color, "{key}");
                assert_eq!(after.lighting.grade_cool_color, before.lighting.grade_cool_color, "{key}");
                assert_eq!(after.lighting.gloom_params, before.lighting.gloom_params, "{key}");
            }
        }
    }

    #[test]
    fn cached_tone_curve_left_unset_takes_the_default_curve_for_the_fold() {
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut old = cache_with_retired_lighting(RETIRED_KR_TONEMAP_DEFAULT_GAIN);
        for group in KR_PROFILE_PRESET_GROUPS {
            old[group]["morning"]["lighting"].as_table_mut().unwrap().remove("tone_curve");
        }
        let migrated = migrate_cached_retired_lighting(&toml::to_string(&old).unwrap(), &bundled).expect("migrated");
        let migrated: toml::Table = toml::from_str(&migrated).unwrap();
        let exposure = |table: &toml::Table, group: &str| table[group]["morning"]["lighting"]["exposure"].as_float().unwrap();
        assert_eq!(
            exposure(&migrated, PAINTERLY_PRESET_GROUP),
            exposure(&old, PAINTERLY_PRESET_GROUP) * RETIRED_KR_TONEMAP_DEFAULT_GAIN
        );
        assert_eq!(exposure(&migrated, KR_PRESET_GROUP), exposure(&old, KR_PRESET_GROUP));
    }

    /// The KR and Enhanced clients' terrain light, grey = (N.D + 1) / 2 with D = (0, -0.7071, -0.7071) (KR
    /// 0x00c0f3b8, EC 0x00dc18b8). UOTerrain::ComputeVertexNormal (KR 0x004488a0) builds N in x = cell column,
    /// y = -z * 0.12856454 (height negated) and z = -cell row, so flat ground has N = (0, -1, 0) and D points
    /// towards the light: up and to increasing rows. In our axes (y up, +z south) that is (0, 0.7071, 0.7071):
    /// from the south at 45 degrees.
    const CLIENT_SUN: SunAngles = SunAngles { azimuth_degrees: 180.0, elevation_degrees: 45.0 };
    const SUN_DIRECTION_TOLERANCE: f32 = 1e-6;

    #[test]
    fn default_sun_is_the_former_baked_light() {
        assert_eq!(
            SunAngles::default().light_direction(),
            crate::render::terrain::mesh_material::BAKED_GLOBAL_LIGHT.normalize()
        );
    }

    #[test]
    fn client_sun_shines_from_the_south_at_45_degrees() {
        let towards_light = Vec3::new(0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
        let direction = CLIENT_SUN.light_direction();
        assert!(direction.abs_diff_eq(towards_light, SUN_DIRECTION_TOLERANCE), "{direction}");
    }

    #[test]
    fn bundled_presets_keep_the_baked_sun_but_kr_like_and_enhanced_take_the_client_sun() {
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for (group, expected) in [
                (&presets.classic, SunAngles::default()),
                (&presets.enhanced, CLIENT_SUN),
                (&presets.kr, CLIENT_SUN),
                (&presets.painterly, SunAngles::default()),
            ] {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    assert_eq!(slot.sun, expected);
                }
            }
        }
    }

    /// The land takes the KR client's filter in KR-like alone.
    #[test]
    fn only_kr_like_takes_the_client_texture_filter_on_the_land() {
        use crate::render::terrain::mesh_material::{
            TEXTURE_FILTER_CLIENT_BILINEAR, TEXTURE_FILTER_PIXEL_ART,
        };
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for (group, expected) in [
                (&presets.classic, TEXTURE_FILTER_PIXEL_ART),
                (&presets.enhanced, TEXTURE_FILTER_PIXEL_ART),
                (&presets.kr, TEXTURE_FILTER_CLIENT_BILINEAR),
                (&presets.painterly, TEXTURE_FILTER_PIXEL_ART),
            ] {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    assert_eq!(slot.effects.texture_filter, expected);
                }
            }
        }
    }

    /// The art (statics, ground-drawn art, mobiles) takes the KR client's filter in KR-like and, by the user's choice
    /// (2026-12-12), in UOD-Painterly; Classic and Enhanced keep pixel art.
    #[test]
    fn kr_like_and_painterly_alone_take_the_client_texture_filter_on_the_art() {
        use crate::render::terrain::mesh_material::{
            TEXTURE_FILTER_CLIENT_BILINEAR, TEXTURE_FILTER_PIXEL_ART,
        };
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for (group, expected) in [
                (&presets.classic, TEXTURE_FILTER_PIXEL_ART),
                (&presets.enhanced, TEXTURE_FILTER_PIXEL_ART),
                (&presets.kr, TEXTURE_FILTER_CLIENT_BILINEAR),
                (&presets.painterly, TEXTURE_FILTER_CLIENT_BILINEAR),
            ] {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    assert_eq!(slot.effects.art_texture_filter, expected);
                }
            }
        }
    }

    /// A cache from before the art's own filter takes each slot's bundled one, with a warning, so a saved UOD-Painterly
    /// samples its art with the KR client's filter at once; no migration copies the land's filter over.
    #[test]
    fn cached_art_texture_filter_is_filled_from_the_bundled_presets() {
        use crate::render::terrain::mesh_material::{
            TEXTURE_FILTER_CLIENT_BILINEAR, TEXTURE_FILTER_PIXEL_ART,
        };
        const ART_TEXTURE_FILTER_KEY: &str = "art_texture_filter";
        let bundled = parse(BUNDLED_LAND_SETTINGS).expect("bundled");
        let mut older: toml::Table = toml::from_str(BUNDLED_LAND_SETTINGS).expect("bundled");
        for group in PRESET_GROUPS {
            for period in PRESET_PERIODS {
                let effects = older[group][period]["effects"].as_table_mut().expect("effects");
                assert!(effects.remove(ART_TEXTURE_FILTER_KEY).is_some(), "{group}.{period}");
            }
        }
        let older = toml::to_string(&older).expect("serialize");
        let load = uocf::utils::config_toml::parse_app_state("land.toml", &older, &bundled).expect("lenient load");
        assert_eq!(load.warnings.len(), PRESET_GROUPS.len() * PRESET_PERIODS.len(), "{:?}", load.warnings);
        assert!(load.warnings.iter().any(|warning| warning
            == "land.toml: missing key `painterly.morning.effects.art_texture_filter` filled from the default"));
        assert_eq!(load.value.painterly.morning.effects.texture_filter, TEXTURE_FILTER_PIXEL_ART);
        assert_eq!(load.value.painterly.morning.effects.art_texture_filter, TEXTURE_FILTER_CLIENT_BILINEAR);
        assert_eq!(load.value.classic.night.effects.art_texture_filter, TEXTURE_FILTER_PIXEL_ART);
    }

    /// The client grunge at strength 1 is the KR client's multiply: on in KR-like, off elsewhere, and at the client's
    /// strength wherever it is switched on.
    #[test]
    fn only_kr_like_has_the_client_grunge_on() {
        const CLIENT_GRUNGE_FULL_STRENGTH: f32 = 1.0;
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for (group, expected) in
                [(&presets.classic, 0), (&presets.enhanced, 0), (&presets.kr, 1), (&presets.painterly, 0)]
            {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    assert_eq!(slot.effects.enable_client_grunge, expected);
                    assert_eq!(slot.effects.client_grunge_strength, CLIENT_GRUNGE_FULL_STRENGTH);
                }
            }
        }
    }

    /// The chroma knee replaces KR-like's lower saturation: every other style keeps it off (knee 1, slope 1), and
    /// KR-like keeps saturation at 1 so the two do not compound.
    /// The drifting fog is UOD-Painterly's alone (the KR client draws none; its moving cloud look is the night map),
    /// and every slot of every style shares one cloud shape, the pass's defaults, so turning it on looks alike.
    #[test]
    fn only_uod_painterly_has_the_fog_on_and_every_slot_shares_its_clouds() {
        use crate::render::postprocess::fog_pass::{
            FOG_DEFAULT_COVERAGE, FOG_DEFAULT_DRIFT_TILES_PER_SECOND, FOG_DEFAULT_SCALE_TILES,
            FOG_DEFAULT_WIND_BEARING_DEGREES,
        };
        let clouds = Vec4::new(
            FOG_DEFAULT_SCALE_TILES,
            FOG_DEFAULT_COVERAGE,
            FOG_DEFAULT_WIND_BEARING_DEGREES,
            FOG_DEFAULT_DRIFT_TILES_PER_SECOND,
        );
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for (group, fog_on) in
                [(&presets.classic, 0), (&presets.enhanced, 0), (&presets.kr, 0), (&presets.painterly, 1)]
            {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    assert_eq!(slot.lighting.enable_fog, fog_on);
                    assert_eq!(slot.lighting.fog_clouds, clouds);
                    assert!(slot.lighting.fog_tint.w > 0.0, "a fog turned on shows");
                }
            }
        }
    }

    #[test]
    fn only_kr_like_has_the_chroma_knee_on() {
        use crate::render::terrain::mesh_material::CHROMA_KNEE_OFF;
        const NEUTRAL_SLOPE: f32 = 1.0;
        const NEUTRAL_SATURATION: f32 = 1.0;
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for (group, knee_on) in
                [(&presets.classic, false), (&presets.enhanced, false), (&presets.kr, true), (&presets.painterly, false)]
            {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    let lighting = &slot.lighting;
                    if knee_on {
                        assert!(lighting.grade_chroma_knee < CHROMA_KNEE_OFF);
                        assert_eq!(lighting.grade_extra.y, NEUTRAL_SATURATION);
                    } else {
                        assert_eq!(lighting.grade_chroma_knee, CHROMA_KNEE_OFF);
                        assert_eq!(lighting.grade_chroma_slope, NEUTRAL_SLOPE);
                    }
                }
            }
        }
    }

    #[test]
    fn bundled_blur_radius_is_on_the_slider_from_the_shader_floor() {
        use crate::render::terrain::mesh_material::{BLUR_RADIUS_MAX_PIXELS, BLUR_RADIUS_MIN_PIXELS};
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for group in [&presets.classic, &presets.enhanced, &presets.kr, &presets.painterly] {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    let radius = slot.effects.blur_radius;
                    assert!((BLUR_RADIUS_MIN_PIXELS..=BLUR_RADIUS_MAX_PIXELS).contains(&radius), "{radius}");
                }
            }
        }
    }

    /// UOD-Painterly's shadow strengths and day headroom reserves before Sun Strength reached them (2026-11-25), slot by
    /// slot (morning, afternoon, night, cave): the shadows' alpha, then a fixed ceiling of 1 - reserve.
    const PAINTERLY_FORMER_SHADOW_ALPHAS: [f32; 4] = [0.22, 0.24, 0.18, 0.16];
    const PAINTERLY_FORMER_HEADROOM_RESERVES: [f32; 4] = [0.15, 0.15, 0.18, 0.2];
    /// The presets' values are written to four significant digits.
    const PRESET_VALUE_TOLERANCE: f32 = 5e-4;

    /// The shadows darken with the sun's share of the ground's light (art/projected_shadow.wesl), and the headroom
    /// ceiling rises with a sun above 1 (land/shading.wesl): UOD-Painterly's strengths and reserves are re-expressed so
    /// that at their own sun the shadows and the land look as they did.
    #[test]
    fn painterly_shadows_and_headroom_look_as_before_at_their_own_sun() {
        let projected_shadow = include_str!("../../assets/shaders/world/art/projected_shadow.wesl");
        let land_shading = include_str!("../../assets/shaders/world/land/shading.wesl");
        let reference_sun =
            crate::util_lib::wesl_source::wesl_f32_const(land_shading, "LAND_HEADROOM_REFERENCE_SUN");
        assert!(crate::util_lib::wesl_source::wesl_fn_body(projected_shadow, "projected_shadow_sun_share")
            .contains("sun / max(max(ambient_strength, 0.0) + sun,"), "the share this test mirrors");
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            let group = &presets.painterly;
            let slots = [&group.morning, &group.afternoon, &group.night, &group.cave];
            for ((slot, former_alpha), former_reserve) in
                slots.into_iter().zip(PAINTERLY_FORMER_SHADOW_ALPHAS).zip(PAINTERLY_FORMER_HEADROOM_RESERVES)
            {
                let sun = slot.land_lighting.diffuse_strength * slot.sun.light_direction().normalize().y;
                let share = sun / (slot.lighting.ambient_strength + sun);
                let alpha = slot.effects.art_projected_shadow_strength * share;
                assert!((alpha - former_alpha).abs() < PRESET_VALUE_TOLERANCE, "{alpha}, formerly {former_alpha}");

                let reserve = slot.lighting.grade_params.y;
                let ceiling = (1.0 - reserve) * (slot.land_lighting.diffuse_strength / reference_sun).max(1.0);
                assert!((ceiling - (1.0 - former_reserve)).abs() < PRESET_VALUE_TOLERANCE,
                    "{ceiling}, formerly {}", 1.0 - former_reserve);
            }
        }
    }

    /// Without Fake Normals, Shadow Shape and Light Catch keep their former amount up to a knee (art/shading.wesl,
    /// `art_plain_amount`): every preset without Fake Normals lies below it, so it looks as before.
    #[test]
    fn classic_art_strengths_lie_below_the_plain_knee() {
        let art_shading = include_str!("../../assets/shaders/world/art/shading.wesl");
        let knee = crate::util_lib::wesl_source::wesl_f32_const(art_shading, "ART_PLAIN_KNEE");
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            for group in [&presets.classic, &presets.enhanced, &presets.kr, &presets.painterly] {
                for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                    let effects = &slot.effects;
                    if effects.enable_art_fake_normals == 0 {
                        assert!(effects.art_shadow_strength <= knee && effects.art_highlight_strength <= knee,
                            "{} {}", effects.art_shadow_strength, effects.art_highlight_strength);
                    }
                }
            }
        }
    }

    /// Enhanced's per-pixel land light is a plain Lambert (shade_mode1_enhanced_fragment): only KR shading reads the
    /// wrap, N.L * (1 - wrap) + wrap, so Enhanced keeps it at its neutral value, as it does the rim colour and the
    /// headroom reserve, which only KR shading reads too.
    const ENHANCED_UNREAD_DIFFUSE_WRAP: f32 = 0.0;
    const ENHANCED_UNREAD_RIM_COLOR: Vec3 = Vec3::ONE;
    const ENHANCED_UNREAD_HEADROOM_RESERVE: f32 = 0.0;
    const CLIENT_DIFFUSE_STRENGTH: f32 = 1.0;

    #[test]
    fn enhanced_leaves_off_the_terms_and_static_shadows_the_client_lacks() {
        use crate::render::terrain::mesh_material::{
            TERRAIN_SHADING_CLIENT_PER_VERTEX, TONE_CURVE_IDENTITY,
        };
        for text in [BUNDLED_FACTORY_PRESETS, BUNDLED_LAND_SETTINGS] {
            let presets = parse(text).expect("bundled");
            let group = &presets.enhanced;
            for slot in [&group.morning, &group.afternoon, &group.night, &group.cave] {
                let effects = &slot.effects;
                assert_eq!(effects.enable_grunge, 0);
                assert_eq!(effects.light_decal_intensity, 0.0);
                assert_eq!(effects.static_light_decal_visibility, 0.0);
                assert_eq!(effects.art_highlight_strength, 0.0);
                assert_eq!(effects.art_depth_tint_strength, 0.0);
                // The Enhanced client draws no shadow for statics, items or foliage; only mobiles get one.
                assert_eq!(effects.art_shadow_strength, 0.0);
                assert_eq!(effects.art_contact_shadow_strength, 0.0);
                assert_eq!(effects.enable_art_projected_shadows, 0);
                assert_eq!(effects.art_projected_shadow_strength, 0.0);

                let lighting = &slot.lighting;
                assert_eq!(lighting.enable_grading, 0);
                assert_eq!(lighting.enable_gloom, 0);
                assert_eq!(lighting.enable_fog, 0);
                assert_eq!(lighting.tone_curve, TONE_CURVE_IDENTITY);
                assert_eq!(lighting.light_color, Vec3::ONE);
                assert_eq!(lighting.ambient_strength, 0.0);

                let land = &slot.land_lighting;
                // Both clients shade the terrain with the same per-vertex code.
                assert_eq!(land.terrain_shading_model, TERRAIN_SHADING_CLIENT_PER_VERTEX);
                assert_eq!(land.enable_bent, 0);
                assert_eq!(land.specular_strength, 0.0);
                assert_eq!(land.rim_strength, 0.0);
                assert_eq!(land.fill_strength, 0.0);
                assert_eq!(land.sharpness_mix, 0.0);
                assert_eq!(land.diffuse_wrap, ENHANCED_UNREAD_DIFFUSE_WRAP);
                assert_eq!(land.rim_color.truncate(), ENHANCED_UNREAD_RIM_COLOR);
                assert_eq!(lighting.grade_params.y, ENHANCED_UNREAD_HEADROOM_RESERVE);
                assert_eq!(land.diffuse_strength, CLIENT_DIFFUSE_STRENGTH);
            }
        }
    }
}
