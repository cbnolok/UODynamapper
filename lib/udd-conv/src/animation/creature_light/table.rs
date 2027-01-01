//! `MobileCreatureLight.kdl`: which bodies of the Enhanced package get the light painted into their frames evened
//! ([`super`]) at pack time, and how. The file's own header documents the syntax:
//!
//! ```kdl
//! default light=true fill=true darken=true
//! body 231 fill=false // Cow
//! body 15 light=false // Fire Elemental
//! ```
//!
//! `body` takes the in-game (server) body id. The packer follows it to the stored frames the client draws for it, as
//! it does for `MobileFrameFilters.kdl` ([`crate::animation::frame_filter_table`]); every body that shares them shows
//! the same picture. What a `body` entry does not name comes from the `default`.
//!
//! The frames of people and worn items ([`PEOPLE_SEQUENCES`]) are left as they are without being listed; only an
//! entry with `light=true` evens them.
//!
//! The file is read strictly: an unknown node, property or value, a `default` that is missing, incomplete or given
//! twice, a `body` that names nothing and a body listed twice are errors naming the line. Two bodies that share their
//! stored frames and get different things are an error when the packer resolves them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};

use color_eyre::eyre::{self, WrapErr};
use knuffel::ast::{Literal, Node, Value};
use knuffel::span::LineSpan;
use log::{info, warn};
use udd_assets::mobile_anim_ec::MobileAnimEcBodyRecord;
use uocf::utils::bundled_files;
use uot_kdl::strict::{error_at, in_file, property, required_property, value_u16, NodeSchema};

use crate::animation::frame_filter_table::line_of;
use crate::conversion_tables::MOBILE_CREATURE_LIGHT_KDL;

pub const MOBILE_CREATURE_LIGHT_FILE_NAME: &str = "MobileCreatureLight.kdl";
const DEFAULT_NODE: &str = "default";
const BODY_NODE: &str = "body";
const LIGHT_PROPERTY: &str = "light";
const FILL_PROPERTY: &str = "fill";
const DARKEN_PROPERTY: &str = "darken";

const MOBILE_CREATURE_LIGHT_SCHEMA: &[NodeSchema] = &[
    NodeSchema::leaf(DEFAULT_NODE, &[LIGHT_PROPERTY, FILL_PROPERTY, DARKEN_PROPERTY]),
    NodeSchema::leaf(BODY_NODE, &[LIGHT_PROPERTY, FILL_PROPERTY, DARKEN_PROPERTY]),
];

/// Stored `AnimationSequence` id of humans, elves and all they wear or hold.
const HUMAN_SEQUENCE: u32 = 400;
/// Stored `AnimationSequence` id of gargoyles and all they wear or hold.
const GARGOYLE_SEQUENCE: u32 = 666;
/// The sequences whose frames are left as they are. The client puts a person together from a body and the items worn
/// on it, each with frames of its own (an item goes on a body only when their stored sequences are equal). Evened one
/// by one, by its own mean lightness, each layer would change by another amount, and skin, hair and clothes would no
/// longer match.
const PEOPLE_SEQUENCES: [u32; 2] = [HUMAN_SEQUENCE, GARGOYLE_SEQUENCE];

/// What the frames of an evened body get beside the evening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreatureLightChoice {
    /// White burnt in all three channels, which has no colour left, takes the colour of the body.
    pub fill: bool,
    /// A bright body is darkened.
    pub darken: bool,
}

/// Where the table comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CreatureLightOptions {
    /// The MobileCreatureLight.kdl to read; when unset, the copy shipped with the tools
    /// ([`MOBILE_CREATURE_LIGHT_KDL`]).
    #[serde(with = "crate::runtime_jobs::native_path::option")]
    pub table_path: Option<PathBuf>,
}

/// The `default` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DefaultCreatureLight {
    /// The frames are evened at all.
    light: bool,
    fill: bool,
    darken: bool,
}

/// A `body` entry; a `None` value comes from the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BodyCreatureLight {
    /// In-game (server) body id.
    body: u16,
    light: Option<bool>,
    fill: Option<bool>,
    darken: Option<bool>,
    /// 1-based line of the entry, for messages.
    line: usize,
}

/// The file's entries.
#[derive(Debug, Clone, PartialEq)]
pub struct MobileCreatureLight {
    source_name: String,
    default: DefaultCreatureLight,
    bodies: Vec<BodyCreatureLight>,
}

/// What the frames of each `AnimationFrame` body get.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedCreatureLight {
    default: Option<CreatureLightChoice>,
    /// The frames bodies of [`PEOPLE_SEQUENCES`].
    people: BTreeSet<u32>,
    /// The frames bodies a `body` entry reached, with the entry and what they get.
    by_frames: BTreeMap<u32, (BodyCreatureLight, Option<CreatureLightChoice>)>,
    /// One line per `body` entry that does nothing.
    pub warnings: Vec<String>,
}

impl DefaultCreatureLight {
    /// What a body without an entry gets.
    fn choice(self) -> Option<CreatureLightChoice> {
        self.light.then_some(CreatureLightChoice { fill: self.fill, darken: self.darken })
    }
}

impl BodyCreatureLight {
    /// The entry's values over the default's.
    fn over(self, default: DefaultCreatureLight) -> DefaultCreatureLight {
        DefaultCreatureLight {
            light: self.light.unwrap_or(default.light),
            fill: self.fill.unwrap_or(default.fill),
            darken: self.darken.unwrap_or(default.darken),
        }
    }
}

/// A choice as the file writes it.
struct Written(Option<CreatureLightChoice>);

impl Display for Written {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            Some(CreatureLightChoice { fill, darken }) => write!(formatter,
                "{LIGHT_PROPERTY}=true {FILL_PROPERTY}={fill} {DARKEN_PROPERTY}={darken}"),
            None => write!(formatter, "{LIGHT_PROPERTY}=false"),
        }
    }
}

impl ResolvedCreatureLight {
    /// What the frames of `AnimationFrame` body `frames_body` get; `None`: they stay as they are.
    pub fn choice_for(&self, frames_body: u32) -> Option<CreatureLightChoice> {
        match self.by_frames.get(&frames_body) {
            Some(&(_, choice)) => choice,
            None if self.people.contains(&frames_body) => None,
            None => self.default,
        }
    }

    /// Logs the default, the frames left out as people, each frames body an entry reached and the warnings.
    pub fn log(&self) {
        let left_out = self.people.iter().filter(|&&frames_body| self.choice_for(frames_body).is_none()).count();
        info!("Mobile creature light: default {}; the frames of {left_out} bodies of people and worn items stay as \
            they are", Written(self.default));
        for (frames_body, &(entry, choice)) in &self.by_frames {
            info!("  body {} (line {}): {} on AnimationFrame body {frames_body}", entry.body, entry.line,
                Written(choice));
        }
        for warning in &self.warnings {
            warn!("{warning}");
        }
    }
}

/// Reads the MobileCreatureLight.kdl at `given`, else the copy shipped with the tools; gives its path too.
pub fn load_mobile_creature_light(given: Option<&Path>) -> eyre::Result<(PathBuf, MobileCreatureLight)> {
    let path = bundled_files::resolve(given, MOBILE_CREATURE_LIGHT_KDL)?;
    let table = MobileCreatureLight::load(&path)?;
    Ok((path, table))
}

/// Reads the table of `options`, resolves it over the package's body records and logs what came of it.
pub fn resolve_creature_light(
    options: &CreatureLightOptions,
    bodies: &[MobileAnimEcBodyRecord],
) -> eyre::Result<ResolvedCreatureLight> {
    let (path, table) = load_mobile_creature_light(options.table_path.as_deref())?;
    println!("Using mobile creature light: {}", path.display());
    let resolved = table.resolve(bodies)?;
    resolved.log();
    Ok(resolved)
}

impl MobileCreatureLight {
    pub fn load(path: &Path) -> eyre::Result<Self> {
        let text = std::fs::read_to_string(path).wrap_err_with(|| format!("read {}", path.display()))?;
        Self::parse(&path.display().to_string(), &text)
    }

    /// Reads the file strictly (see the module documentation).
    pub fn parse(source_name: &str, text: &str) -> eyre::Result<Self> {
        Self::parse_entries(source_name, text).map_err(|error| in_file(source_name, error))
    }

    fn parse_entries(source_name: &str, text: &str) -> eyre::Result<Self> {
        let document = uot_kdl::parse_ast_line_span(source_name, text)
            .map_err(|error| uot_kdl::strict::describe_error(text, &error))?;
        uot_kdl::strict::check_document(&document, MOBILE_CREATURE_LIGHT_SCHEMA)?;
        let mut default = None::<(DefaultCreatureLight, usize)>;
        let mut bodies = Vec::<BodyCreatureLight>::new();
        for node in &document.nodes {
            let line = line_of(node);
            let name: &str = &node.node_name;
            if name == DEFAULT_NODE {
                let values = default_entry(node)?;
                if let Some((_, first)) = default.replace((values, line)) {
                    return Err(error_at(node.node_name.span(), format!(
                        "`{DEFAULT_NODE}` is already given on line {first}")));
                }
            } else {
                let entry = body_entry(node, line)?;
                if let Some(first) = bodies.iter().find(|first| first.body == entry.body) {
                    return Err(error_at(node.node_name.span(), format!(
                        "`{BODY_NODE}`: body {} is already listed on line {}", entry.body, first.line)));
                }
                bodies.push(entry);
            }
        }
        let Some((default, _)) = default else {
            eyre::bail!("missing `{DEFAULT_NODE} {LIGHT_PROPERTY}=... {FILL_PROPERTY}=... {DARKEN_PROPERTY}=...`");
        };
        Ok(Self { source_name: source_name.to_string(), default, bodies })
    }

    /// What the frames of each body of the package get, `bodies` being its body records: the entries, followed to the
    /// frames body of their records, else nothing for people ([`PEOPLE_SEQUENCES`]), else the default. Two entries
    /// reaching the same frames with different results are an error.
    pub fn resolve(&self, bodies: &[MobileAnimEcBodyRecord]) -> eyre::Result<ResolvedCreatureLight> {
        let frames_body_of = bodies.iter().map(|body| (body.body_id, body.frames_body_id)).collect::<HashMap<_, _>>();
        let people = bodies
            .iter()
            .filter(|body| PEOPLE_SEQUENCES.contains(&body.sequence_stored_id))
            .map(|body| body.frames_body_id)
            .collect::<BTreeSet<_>>();
        let mut by_frames = BTreeMap::<u32, (BodyCreatureLight, Option<CreatureLightChoice>)>::new();
        let mut warnings = Vec::new();
        for entry in &self.bodies {
            let Some(&frames_body) = frames_body_of.get(&u32::from(entry.body)) else {
                warnings.push(format!(
                    "{}: line {}: the Enhanced package has no frames for body {}; the entry does nothing",
                    self.source_name, entry.line, entry.body));
                continue;
            };
            let left_out = entry.light.is_none() && people.contains(&frames_body);
            if left_out {
                warnings.push(format!(
                    "{}: line {}: the frames of body {} are those of people or worn items, which stay as they are; the \
                     entry does nothing without {LIGHT_PROPERTY}=true",
                    self.source_name, entry.line, entry.body));
            }
            let choice = if left_out { None } else { entry.over(self.default).choice() };
            match by_frames.get(&frames_body) {
                Some((first, first_choice)) if *first_choice != choice => eyre::bail!(
                    "{}: line {}: body {} gets {}, but it shares its frames (AnimationFrame body {frames_body}) with \
                     body {} of line {}, which gets {}; give both the same values",
                    self.source_name, entry.line, entry.body, Written(choice), first.body, first.line,
                    Written(*first_choice)),
                Some(_) => {}
                None => {
                    by_frames.insert(frames_body, (*entry, choice));
                }
            }
        }
        Ok(ResolvedCreatureLight { default: self.default.choice(), people, by_frames, warnings })
    }
}

fn default_entry(node: &Node<LineSpan>) -> eyre::Result<DefaultCreatureLight> {
    uot_kdl::strict::arguments::<0>(node)?;
    let value = |name: &str| value_bool(required_property(node, name)?, name);
    Ok(DefaultCreatureLight {
        light: value(LIGHT_PROPERTY)?,
        fill: value(FILL_PROPERTY)?,
        darken: value(DARKEN_PROPERTY)?,
    })
}

fn body_entry(node: &Node<LineSpan>, line: usize) -> eyre::Result<BodyCreatureLight> {
    let [body] = uot_kdl::strict::arguments::<1>(node)?;
    let value = |name: &str| property(node, name).map(|value| value_bool(value, name)).transpose();
    let entry = BodyCreatureLight {
        body: value_u16(body, "body id")?,
        light: value(LIGHT_PROPERTY)?,
        fill: value(FILL_PROPERTY)?,
        darken: value(DARKEN_PROPERTY)?,
        line,
    };
    if entry.light.is_none() && entry.fill.is_none() && entry.darken.is_none() {
        return Err(error_at(node.node_name.span(), format!(
            "`{BODY_NODE}`: give at least one of {LIGHT_PROPERTY}=, {FILL_PROPERTY}= and {DARKEN_PROPERTY}=")));
    }
    Ok(entry)
}

fn value_bool(value: &Value<LineSpan>, field: &str) -> eyre::Result<bool> {
    match &*value.literal {
        Literal::Bool(on) => Ok(*on),
        _ => Err(error_at(value.literal.span(), format!("{field}: expected true or false"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use udd_assets::mobile_anim_ec::{MobileAnimEcPackage, NO_FORCED_HUE};

    const FILE: &str = "MobileCreatureLight.kdl";
    const DEFAULT: &str = "default light=true fill=true darken=true\n";
    /// The default's choice, and the ones of an entry with `fill=false` and of one with `darken=false`.
    const ALL_ON: Option<CreatureLightChoice> = Some(CreatureLightChoice { fill: true, darken: true });
    const UNFILLED: Option<CreatureLightChoice> = Some(CreatureLightChoice { fill: false, darken: true });
    const UNDARKENED: Option<CreatureLightChoice> = Some(CreatureLightChoice { fill: true, darken: false });
    /// Folder of the installed packages, for the test that reads them.
    const PACKAGE_DIR_ENV: &str = "UDD_PACKAGE_DIR";

    fn parse(text: &str) -> eyre::Result<MobileCreatureLight> {
        MobileCreatureLight::parse(FILE, text)
    }

    fn error(text: &str) -> String {
        parse(text).expect_err("error").to_string()
    }

    /// The record of a server body drawn with `sequence` and the frames of `frames_body`.
    fn record(body: u32, frames_body: u32, sequence: u32) -> MobileAnimEcBodyRecord {
        MobileAnimEcBodyRecord {
            body_id: body,
            sequence_id: sequence,
            frames_body_id: frames_body,
            appearance_body_id: frames_body,
            forced_hue: NO_FORCED_HUE,
            flags: 0,
            sequence_stored_id: sequence,
            race: 0,
            gender: 0,
            move_actions: Default::default(),
        }
    }

    /// Creatures 15, 231 and 59, whose frames server body 12 shows too; a human with a tunic, and a gargoyle. Frames
    /// body 949 is shown by wisp 58 and worn by people (item body 950).
    fn records() -> Vec<MobileAnimEcBodyRecord> {
        vec![
            record(12, 59, 12),
            record(15, 15, 15),
            record(58, 949, 58),
            record(59, 59, 59),
            record(231, 231, 231),
            record(400, 400, HUMAN_SEQUENCE),
            record(435, 435, HUMAN_SEQUENCE),
            record(666, 666, GARGOYLE_SEQUENCE),
            record(950, 949, HUMAN_SEQUENCE),
        ]
    }

    #[test]
    fn a_body_takes_from_the_default_what_it_does_not_name() {
        let table = parse(&format!("{DEFAULT}body 231 fill=false // Cow\nbody 59 darken=false\nbody 15 light=false\n"))
            .unwrap();
        let resolved = table.resolve(&records()).unwrap();
        assert_eq!(resolved.choice_for(231), UNFILLED);
        assert_eq!(resolved.choice_for(59), UNDARKENED);
        assert_eq!(resolved.choice_for(15), None);
        assert_eq!(resolved.choice_for(1), ALL_ON);
        assert!(resolved.warnings.is_empty());

        let off = parse("default light=false fill=true darken=false\nbody 231 light=true\nbody 59 fill=false\n")
            .unwrap();
        let resolved = off.resolve(&records()).unwrap();
        assert_eq!(resolved.choice_for(231), UNDARKENED);
        assert_eq!(resolved.choice_for(59), None);
        assert_eq!(resolved.choice_for(1), None);
    }

    #[test]
    fn people_and_worn_items_are_left_out_unless_an_entry_turns_the_light_on() {
        let resolved = parse(DEFAULT).unwrap().resolve(&records()).unwrap();
        for frames_body in [400, 435, 666, 949] {
            assert_eq!(resolved.choice_for(frames_body), None, "{frames_body}");
        }
        assert_eq!(resolved.choice_for(59), ALL_ON);

        let table = parse(&format!("{DEFAULT}body 400 light=true fill=false\nbody 435 darken=false\n")).unwrap();
        let resolved = table.resolve(&records()).unwrap();
        assert_eq!(resolved.choice_for(400), UNFILLED);
        assert_eq!(resolved.choice_for(435), None);
        assert_eq!(resolved.choice_for(666), None);
        assert_eq!(resolved.warnings, [
            "MobileCreatureLight.kdl: line 3: the frames of body 435 are those of people or worn items, which stay as \
             they are; the entry does nothing without light=true"
        ]);
    }

    #[test]
    fn bodies_sharing_their_frames_must_get_the_same() {
        let same = parse(&format!("{DEFAULT}body 12 fill=false\nbody 59 fill=false darken=true\n")).unwrap();
        assert_eq!(same.resolve(&records()).unwrap().choice_for(59), UNFILLED);

        let conflicting = parse(&format!("{DEFAULT}body 12 fill=false\nbody 59 light=false\n")).unwrap();
        assert_eq!(
            conflicting.resolve(&records()).unwrap_err().to_string(),
            "MobileCreatureLight.kdl: line 3: body 59 gets light=false, but it shares its frames (AnimationFrame body \
             59) with body 12 of line 2, which gets light=true fill=false darken=true; give both the same values"
        );
    }

    #[test]
    fn a_body_without_frames_is_a_warning() {
        let resolved = parse(&format!("{DEFAULT}body 9999 light=false\n")).unwrap().resolve(&records()).unwrap();
        assert_eq!(resolved.warnings, [
            "MobileCreatureLight.kdl: line 2: the Enhanced package has no frames for body 9999; the entry does nothing"
        ]);
        assert_eq!(resolved.choice_for(9999), ALL_ON);
    }

    #[test]
    fn unknown_names_and_values_are_errors_with_their_line() {
        assert_eq!(
            error(&format!("{DEFAULT}bodies 12 fill=false\n")),
            "MobileCreatureLight.kdl: line 2, column 1: unknown node `bodies` at the top level: expected `default` or \
             `body`"
        );
        assert_eq!(
            error(&format!("{DEFAULT}body 12 fill=false strength=2\n")),
            "MobileCreatureLight.kdl: line 2, column 20: unknown property `strength` of `body`: expected one of \
             `light`, `fill`, `darken`"
        );
        assert_eq!(
            error(&format!("{DEFAULT}body 12 fill=\"off\"\n")),
            "MobileCreatureLight.kdl: line 2, column 14: fill: expected true or false"
        );
        assert_eq!(
            error(&format!("{DEFAULT}body 12\n")),
            "MobileCreatureLight.kdl: line 2, column 1: `body`: give at least one of light=, fill= and darken="
        );
        assert_eq!(
            error(&format!("{DEFAULT}body 70000 fill=false\n")),
            "MobileCreatureLight.kdl: line 2, column 6: body id: not a u16 (number too large to fit in target type)"
        );
        assert_eq!(
            error(&format!("{DEFAULT}body fill=false\n")),
            "MobileCreatureLight.kdl: line 2, column 1: `body` takes 1 arguments, found 0"
        );
    }

    #[test]
    fn the_default_is_required_once_and_whole_and_bodies_once() {
        assert_eq!(
            error("body 12 fill=false\n"),
            "MobileCreatureLight.kdl: missing `default light=... fill=... darken=...`"
        );
        assert_eq!(
            error("default light=true fill=true\n"),
            "MobileCreatureLight.kdl: line 1, column 1: `default`: missing darken="
        );
        assert_eq!(
            error(&format!("{DEFAULT}{DEFAULT}")),
            "MobileCreatureLight.kdl: line 2, column 1: `default` is already given on line 1"
        );
        assert_eq!(
            error(&format!("{DEFAULT}body 12 fill=false\nbody 12 darken=false\n")),
            "MobileCreatureLight.kdl: line 3, column 1: `body`: body 12 is already listed on line 2"
        );
    }

    #[test]
    fn the_shipped_table_reads() {
        let (path, table) = load_mobile_creature_light(None).unwrap();
        assert_eq!(path, MOBILE_CREATURE_LIGHT_KDL.checkout_dir().join(MOBILE_CREATURE_LIGHT_KDL.relative_path()));
        assert_eq!(table.default.choice(), ALL_ON);
    }

    /// Every body the shipped table lists has frames of its own kind in the real package: no conflict, and no entry
    /// that does nothing.
    #[test]
    #[ignore = "needs the installed package: set UDD_PACKAGE_DIR to the folder with mobile_anim_ec.uddp"]
    fn every_entry_of_the_shipped_table_reaches_frames_of_the_real_package() {
        let dir = PathBuf::from(std::env::var_os(PACKAGE_DIR_ENV).expect("set UDD_PACKAGE_DIR"));
        let package = MobileAnimEcPackage::load(dir.join("mobile_anim_ec.uddp")).unwrap();
        let (_, table) = load_mobile_creature_light(None).unwrap();
        let resolved = table.resolve(package.bodies()).unwrap();
        assert_eq!(resolved.warnings, Vec::<String>::new());
        println!("{} entries on {} frames bodies, {} frames bodies of people and worn items", table.bodies.len(),
            resolved.by_frames.len(), resolved.people.len());
        for (frames_body, (entry, choice)) in &resolved.by_frames {
            println!("  body {} on AnimationFrame body {frames_body}: {}", entry.body, Written(*choice));
        }
    }
}
