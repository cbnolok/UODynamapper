//! Reading the workspace's TOML configuration files.
//!
//! - Hand-written files (settings bundled with an app, profiles, tool configs) are read with [`parse_strict`]: their
//!   structs use `#[serde(deny_unknown_fields)]`, so an unknown key is an error, and a missing required key is an
//!   error. The message names the file, the line and column, the key and the allowed keys.
//! - Files an app writes itself, which a user may still edit by hand (session state, a GUI's remembered settings), are
//!   read with [`parse_app_state`]: a key missing from the file is filled from the defaults, an unknown key is dropped
//!   and a key with a value the struct rejects takes its default, each with a warning, so an older or newer build's
//!   file still loads with every other key as saved. The app rewrites the file complete on its next save.
//!
//! Neither lets a non-finite float (`nan`, `inf`, `-inf`, which TOML accepts) reach the struct: no configuration has
//! a use for one, and a NaN never equals itself, so a struct holding one never compares equal even to an unchanged
//! copy. [`parse_strict`] refuses the file, naming the key; [`parse_app_state`] resets the key, or the array that
//! holds the float, to its default. A finite number too large for an `f32` field (`1e39`) still becomes an infinity
//! there: the check reads the numbers as TOML holds them, as `f64`.

use color_eyre::eyre;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Why a non-finite float is refused or reset.
const FINITE_NUMBER_NEEDED: &str = "a finite number is needed";

/// Parses a hand-written TOML file. Errors start with `file_name`. A non-finite float anywhere in the file is an
/// error that names its key path, dotted, with the index inside an array (`layers[1].opacity`).
pub fn parse_strict<T: DeserializeOwned>(file_name: &str, text: &str) -> eyre::Result<T> {
    let value = parse_toml(file_name, text)?;
    // Deserializing `T` from a table would lose the line and column of its errors, so the floats are checked on a
    // second parse of the text, which succeeds once the first one has.
    let table: toml::Table = parse_toml(file_name, text)?;
    if let Some((path, float)) = non_finite_in(&table, "") {
        eyre::bail!("{file_name}: invalid value {float} of key `{path}` ({FINITE_NUMBER_NEEDED})");
    }
    Ok(value)
}

fn parse_toml<T: DeserializeOwned>(file_name: &str, text: &str) -> eyre::Result<T> {
    toml::from_str(text).map_err(|error| eyre::eyre!("{file_name}: {}", error.to_string().trim_end()))
}

/// An app-written file as read, and what was repaired.
#[derive(Debug)]
pub struct AppStateLoad<T> {
    pub value: T,
    /// One line per filled or dropped key. Non-empty means the file should be rewritten.
    pub warnings: Vec<String>,
}

/// Parses a file the app writes itself. Keys missing from the file take their value from `defaults`, unknown keys
/// are dropped, and a key whose value the struct rejects (an unknown enum variant, a value of the wrong type) or that
/// holds a non-finite float takes its default alone; each is reported in [`AppStateLoad::warnings`]. Arrays are taken
/// whole, so a non-finite float inside one resets the whole array; one under a key without a default is dropped.
///
/// Errors (invalid TOML, values that are valid one by one but not together, `defaults` that hold a non-finite float)
/// start with `file_name`; the caller falls back to its defaults.
pub fn parse_app_state<T>(file_name: &str, text: &str, defaults: &T) -> eyre::Result<AppStateLoad<T>>
where
    T: Serialize + DeserializeOwned,
{
    let file: toml::Table = parse_toml(file_name, text)?;
    let defaults = toml::Table::try_from(defaults)
        .map_err(|error| eyre::eyre!("{file_name}: cannot serialize the defaults: {error}"))?;
    // A file value is reset to its default, so the defaults must hold no value a file may not.
    if let Some((path, float)) = non_finite_in(&defaults, "") {
        eyre::bail!(
            "{file_name}: the defaults hold the invalid value {float} of key `{path}` ({FINITE_NUMBER_NEEDED})"
        );
    }

    let mut warnings = Vec::new();
    let mut extras = Vec::new();
    let merged = merge(file, &defaults, &[], &mut warnings, &mut extras);

    let mut accepted = without(&merged, &extras);
    // A value the struct rejects (an enum variant only another build knows, a value of the wrong type) resets its own
    // key to the default; every other key keeps the file's value. Each changed key is tried alone among the defaults.
    if T::deserialize(accepted.clone()).is_err() {
        let mut changed = Vec::new();
        changed_values(&accepted, &defaults, &[], &mut changed);
        for (path, value, default) in changed {
            let mut candidate = defaults.clone();
            insert(&mut candidate, &path, value.clone());
            if let Err(error) = T::deserialize(candidate) {
                let reason = error.to_string().trim_end().replace('\n', " ");
                warnings.push(format!("invalid value {value} of key `{}` reset to the default ({reason})", path.join(".")));
                insert(&mut accepted, &path, default);
            }
        }
    }
    // A non-finite float the struct takes resets its own key to the default, or the whole array that holds it; one
    // under a key of another type was reset above, with the struct's reason. The defaults hold none, so each one
    // differs from its default.
    let mut changed = Vec::new();
    changed_values(&accepted, &defaults, &[], &mut changed);
    for (path, value, default) in changed {
        if non_finite(&value, String::new()).is_some() {
            warnings.push(format!(
                "invalid value {value} of key `{}` reset to the default ({FINITE_NUMBER_NEEDED})",
                path.join(".")
            ));
            insert(&mut accepted, &path, default);
        }
    }

    // Keys the defaults do not serialize: unknown keys, or optional keys whose default is unset. Keep each one the
    // struct accepts, unless it holds a non-finite float.
    for (path, value) in &extras {
        let mut candidate = accepted.clone();
        insert(&mut candidate, path, value.clone());
        if deserialize::<T>(file_name, candidate.clone()).is_err() {
            warnings.push(format!("unknown key `{}` dropped", path.join(".")));
        } else if non_finite(value, String::new()).is_some() {
            warnings.push(format!(
                "invalid value {value} of key `{}` dropped ({FINITE_NUMBER_NEEDED})",
                path.join(".")
            ));
        } else {
            accepted = candidate;
        }
    }

    let value = deserialize(file_name, accepted)?;
    let warnings = warnings.into_iter().map(|warning| format!("{file_name}: {warning}")).collect();
    Ok(AppStateLoad { value, warnings })
}

fn deserialize<T: DeserializeOwned>(file_name: &str, table: toml::Table) -> eyre::Result<T> {
    T::deserialize(table).map_err(|error| eyre::eyre!("{file_name}: {}", error.to_string().trim_end()))
}

type KeyPath = Vec<String>;

/// The file's table with every key it lacks taken from `defaults`; tables merge recursively, other values (arrays
/// included) are taken whole. Keys only the file has are moved to `extras`.
fn merge(
    mut file: toml::Table,
    defaults: &toml::Table,
    path: &[String],
    warnings: &mut Vec<String>,
    extras: &mut Vec<(KeyPath, toml::Value)>,
) -> toml::Table {
    let mut merged = toml::Table::new();
    for (key, default) in defaults {
        let key_path = [path, &[key.clone()]].concat();
        let value = match (file.remove(key), default) {
            (Some(toml::Value::Table(table)), toml::Value::Table(default)) => {
                toml::Value::Table(merge(table, default, &key_path, warnings, extras))
            }
            (Some(value), _) => value,
            (None, default) => {
                warnings.push(format!("missing key `{}` filled from the default", key_path.join(".")));
                default.clone()
            }
        };
        merged.insert(key.clone(), value);
    }
    for (key, value) in file {
        extras.push(([path, &[key]].concat(), value));
    }
    merged
}

/// Each value of `table` that differs from its default, with its key path and the default; tables that have a default
/// table are walked, other values (arrays included) are taken whole, as `merge` takes them. Keys without a default
/// are skipped.
fn changed_values(
    table: &toml::Table,
    defaults: &toml::Table,
    path: &[String],
    changed: &mut Vec<(KeyPath, toml::Value, toml::Value)>,
) {
    for (key, value) in table {
        let Some(default) = defaults.get(key) else {
            continue;
        };
        let key_path = [path, &[key.clone()]].concat();
        match (value, default) {
            (toml::Value::Table(table), toml::Value::Table(defaults)) => {
                changed_values(table, defaults, &key_path, changed);
            }
            _ if value != default => changed.push((key_path, value.clone(), default.clone())),
            _ => {}
        }
    }
}

/// The key path and value of the first non-finite float in `table`, whose own key path is `path` (empty at the top),
/// nested tables, inline tables and arrays included.
fn non_finite_in<'a>(table: &'a toml::Table, path: &str) -> Option<(String, &'a toml::Value)> {
    table.iter().find_map(|(key, value)| {
        let key_path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
        non_finite(value, key_path)
    })
}

/// [`non_finite_in`] for one value at `path`; the elements of an array are at `path[index]`.
fn non_finite(value: &toml::Value, path: String) -> Option<(String, &toml::Value)> {
    match value {
        toml::Value::Float(float) if !float.is_finite() => Some((path, value)),
        toml::Value::Table(table) => non_finite_in(table, &path),
        toml::Value::Array(array) => {
            array.iter().enumerate().find_map(|(index, value)| non_finite(value, format!("{path}[{index}]")))
        }
        _ => None,
    }
}

fn without(table: &toml::Table, extras: &[(KeyPath, toml::Value)]) -> toml::Table {
    let mut table = table.clone();
    for (path, _) in extras {
        if let Some((key, parents)) = path.split_last() {
            if let Some(parent) = table_at(&mut table, parents) {
                parent.remove(key);
            }
        }
    }
    table
}

fn insert(table: &mut toml::Table, path: &[String], value: toml::Value) {
    if let Some((key, parents)) = path.split_last() {
        if let Some(parent) = table_at(table, parents) {
            parent.insert(key.clone(), value);
        }
    }
}

fn table_at<'a>(table: &'a mut toml::Table, path: &[String]) -> Option<&'a mut toml::Table> {
    path.iter().try_fold(table, |table, key| table.get_mut(key)?.as_table_mut())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct State {
        zoom: f32,
        window: Window,
        last_path: Option<String>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Window {
        width: u32,
        height: u32,
    }

    const DEFAULT_ZOOM: f32 = 1.0;
    const DEFAULT_WIDTH: u32 = 800;
    const DEFAULT_HEIGHT: u32 = 600;

    fn defaults() -> State {
        State { zoom: DEFAULT_ZOOM, window: Window { width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT }, last_path: None }
    }

    #[test]
    fn strict_errors_name_the_file_the_position_and_the_allowed_keys() {
        let error = parse_strict::<Window>("window.toml", "width = 1\nheight = 2\ndepth = 3\n")
            .expect_err("unknown key")
            .to_string();
        assert!(error.starts_with("window.toml: TOML parse error at line 3, column 1"), "{error}");
        assert!(error.contains("unknown field `depth`, expected `width` or `height`"), "{error}");

        let error = parse_strict::<Window>("window.toml", "width = 1\n").expect_err("missing key").to_string();
        assert!(error.contains("missing field `height`"), "{error}");
    }

    #[test]
    fn app_state_fills_missing_keys_from_the_defaults() {
        let load = parse_app_state("state.toml", "zoom = 2.0\n[window]\nwidth = 1024\n", &defaults()).expect("load");
        assert_eq!(
            load.value,
            State { zoom: 2.0, window: Window { width: 1024, height: DEFAULT_HEIGHT }, last_path: None }
        );
        assert_eq!(load.warnings, ["state.toml: missing key `window.height` filled from the default"]);
    }

    #[test]
    fn app_state_drops_unknown_keys_and_keeps_optional_ones() {
        let text = "zoom = 2.0\nretired = true\nlast_path = \"a\"\n[window]\nwidth = 1\nheight = 2\nmaximized = true\n";
        let load = parse_app_state("state.toml", text, &defaults()).expect("load");
        assert_eq!(
            load.value,
            State { zoom: 2.0, window: Window { width: 1, height: 2 }, last_path: Some("a".into()) }
        );
        assert_eq!(
            load.warnings,
            ["state.toml: unknown key `window.maximized` dropped", "state.toml: unknown key `retired` dropped"]
        );
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Picks {
        source: Source,
        vsync: bool,
        window: Window,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Source {
        Classic,
        Enhanced,
    }

    #[test]
    fn app_state_resets_only_the_keys_with_invalid_values() {
        let defaults = Picks {
            source: Source::Classic,
            vsync: false,
            window: Window { width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT },
        };
        // An enum variant only another build knows, and a value of the wrong type, next to valid saved values.
        let text = "source = \"kingdom\"\nvsync = true\n[window]\nwidth = \"wide\"\nheight = 2\n";
        let load = parse_app_state("picks.toml", text, &defaults).expect("load");
        assert_eq!(
            load.value,
            Picks { source: Source::Classic, vsync: true, window: Window { width: DEFAULT_WIDTH, height: 2 } }
        );
        assert_eq!(load.warnings.len(), 2, "{:?}", load.warnings);
        assert!(load.warnings[0].starts_with("picks.toml: invalid value \"kingdom\" of key `source` reset"), "{:?}", load.warnings);
        assert!(load.warnings[0].contains("unknown variant `kingdom`"), "{:?}", load.warnings);
        assert!(load.warnings[1].starts_with("picks.toml: invalid value \"wide\" of key `window.width` reset"), "{:?}", load.warnings);

        let valid = "source = \"enhanced\"\nvsync = true\n[window]\nwidth = 1\nheight = 2\n";
        let load = parse_app_state("picks.toml", valid, &defaults).expect("load");
        assert_eq!(load.value, Picks { source: Source::Enhanced, vsync: true, window: Window { width: 1, height: 2 } });
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);
    }

    #[test]
    fn app_state_resets_a_value_of_the_wrong_type_and_rejects_invalid_toml() {
        let load = parse_app_state("state.toml", "zoom = \"big\"\n[window]\nwidth = 1\nheight = 2\n", &defaults())
            .expect("load");
        assert_eq!(load.value, State { zoom: DEFAULT_ZOOM, window: Window { width: 1, height: 2 }, last_path: None });
        assert_eq!(load.warnings.len(), 1, "{:?}", load.warnings);
        let error = parse_app_state("state.toml", "zoom = \n", &defaults()).expect_err("invalid TOML").to_string();
        assert!(error.starts_with("state.toml: "), "{error}");
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Look {
        view: View,
        layers: Vec<Layer>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct View {
        zoom: f32,
        scale: f32,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Layer {
        opacity: f32,
    }

    /// The spellings of a non-finite float TOML accepts.
    const NON_FINITE: [&str; 3] = ["nan", "inf", "-inf"];
    const DEFAULT_SCALE: f32 = 1.0;
    const DEFAULT_OPACITY: f32 = 1.0;

    fn look_defaults() -> Look {
        let view = View { zoom: DEFAULT_ZOOM, scale: DEFAULT_SCALE };
        Look { view, layers: vec![Layer { opacity: DEFAULT_OPACITY }] }
    }

    /// A file with `scale` under `[view]`, next to a zoom of 2, and a `[[layers]]` table per opacity.
    fn look_text(scale: &str, opacities: &[&str]) -> String {
        let layers: String = opacities.iter().map(|opacity| format!("[[layers]]\nopacity = {opacity}\n")).collect();
        format!("[view]\nzoom = 2.0\nscale = {scale}\n{layers}")
    }

    #[test]
    fn strict_refuses_non_finite_floats_naming_the_key_path() {
        let look: Look = parse_strict("look.toml", &look_text("3.0", &["1.0", "0.5"])).expect("ordinary file");
        let layers = vec![Layer { opacity: 1.0 }, Layer { opacity: 0.5 }];
        assert_eq!(look, Look { view: View { zoom: 2.0, scale: 3.0 }, layers });

        for float in NON_FINITE {
            let error = parse_strict::<Look>("look.toml", &look_text(float, &["1.0"])).expect_err(float).to_string();
            assert_eq!(error, format!("look.toml: invalid value {float} of key `view.scale` ({FINITE_NUMBER_NEEDED})"));
            let error =
                parse_strict::<Look>("look.toml", &look_text("1.0", &["1.0", float])).expect_err(float).to_string();
            assert_eq!(
                error,
                format!("look.toml: invalid value {float} of key `layers[1].opacity` ({FINITE_NUMBER_NEEDED})")
            );
        }
    }

    #[test]
    fn app_state_resets_only_the_non_finite_key() {
        let defaults = look_defaults();
        let load = parse_app_state("look.toml", &look_text("3.0", &["0.5", "1.0"]), &defaults).expect("load");
        let layers = vec![Layer { opacity: 0.5 }, Layer { opacity: 1.0 }];
        assert_eq!(load.value, Look { view: View { zoom: 2.0, scale: 3.0 }, layers });
        assert!(load.warnings.is_empty(), "{:?}", load.warnings);

        for float in NON_FINITE {
            // The zoom, edited in the same table, keeps the file's value.
            let load = parse_app_state("look.toml", &look_text(float, &["0.5"]), &defaults).expect("load");
            let view = View { zoom: 2.0, scale: DEFAULT_SCALE };
            assert_eq!(load.value, Look { view, layers: vec![Layer { opacity: 0.5 }] });
            let reset = format!("invalid value {float} of key `view.scale` reset to the default ({FINITE_NUMBER_NEEDED})");
            assert_eq!(load.warnings, [format!("look.toml: {reset}")]);

            // An array is taken whole.
            let load = parse_app_state("look.toml", &look_text("3.0", &["0.5", float]), &defaults).expect("load");
            assert_eq!(load.value, Look { view: View { zoom: 2.0, scale: 3.0 }, layers: look_defaults().layers });
            assert_eq!(load.warnings.len(), 1, "{:?}", load.warnings);
            let reset = format!("of key `layers` reset to the default ({FINITE_NUMBER_NEEDED})");
            let warning = &load.warnings[0];
            assert!(warning.starts_with("look.toml: invalid value [") && warning.ends_with(&reset), "{warning}");
        }
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Lens {
        zoom: f32,
        focus: Option<f32>,
        name: String,
    }

    #[test]
    fn app_state_gives_each_non_finite_value_the_reason_its_key_has() {
        let defaults = Lens { zoom: DEFAULT_ZOOM, focus: None, name: "lens".into() };
        for float in NON_FINITE {
            // A float key, an optional float key without a default, a string key and an unknown key.
            let text = format!("zoom = {float}\nfocus = {float}\nname = {float}\nretired = {float}\n");
            let load = parse_app_state("lens.toml", &text, &defaults).expect("load");
            assert_eq!(load.value, Lens { zoom: DEFAULT_ZOOM, focus: None, name: "lens".into() });
            assert_eq!(load.warnings.len(), 4, "{:?}", load.warnings);
            let name = &load.warnings[0];
            assert!(name.starts_with(&format!("lens.toml: invalid value {float} of key `name` reset")), "{name}");
            assert!(name.contains("expected a string") && !name.contains(FINITE_NUMBER_NEEDED), "{name}");
            let zoom = format!("invalid value {float} of key `zoom` reset to the default ({FINITE_NUMBER_NEEDED})");
            let focus = format!("invalid value {float} of key `focus` dropped ({FINITE_NUMBER_NEEDED})");
            let unknown = "unknown key `retired` dropped".to_string();
            let rest = [zoom, focus, unknown].map(|warning| format!("lens.toml: {warning}"));
            assert_eq!(load.warnings[1..], rest);
        }
    }

    #[test]
    fn app_state_refuses_non_finite_defaults() {
        let mut defaults = look_defaults();
        defaults.view.scale = f32::NAN;
        let error =
            parse_app_state("look.toml", &look_text("1.0", &["1.0"]), &defaults).expect_err("NaN default").to_string();
        assert!(error.starts_with("look.toml: the defaults hold the invalid value nan of key `view.scale`"), "{error}");
    }
}
