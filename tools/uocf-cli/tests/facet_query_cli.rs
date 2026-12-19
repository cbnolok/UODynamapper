//! `uocf-cli facet list-area`, `count-statics` and `find-cells` on a small Classic facet and on the package made of it: the
//! filters, the difs, the relations inside a cell, the edges of the map and the errors.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// Two by two blocks.
const MAP_SIDE: u32 = 16;
const MAP_SIZE: &str = "16x16";
const BLOCK_SIDE: u32 = 8;
const BLOCKS_PER_SIDE: u32 = MAP_SIDE / BLOCK_SIDE;
const BLOCK_CELLS: usize = 64;
const FACET: &str = "0";
const EMPTY_LOOKUP: u32 = u32::MAX;
const RADARCOL_COLORS: usize = 16;

/// `tiledata.mul` with 32-bit flags and 16,384 items: blocks of 32 tiles, each after a 4-byte header.
const TILEDATA_HEADER: usize = 4;
const TILEDATA_BLOCK_TILES: usize = 32;
const TILEDATA_LAND_BLOCKS: usize = 512;
const TILEDATA_ITEM_BLOCKS: usize = 512;
const LAND_TILE_LEN: usize = 26;
const LAND_NAME_OFFSET: usize = 6;
const ITEM_TILE_LEN: usize = 37;
const ITEM_HEIGHT_OFFSET: usize = 16;
const ITEM_NAME_OFFSET: usize = 17;

const BACKGROUND: u32 = 0x1;
const WALL_FLAG: u32 = 0x10;
const IMPASSABLE: u32 = 0x40;
const SURFACE: u32 = 0x200;
const LIGHT_SOURCE: u32 = 0x80_0000;
const ROOF_FLAG: u32 = 0x1000_0000;

const GRASS: u16 = 3;
const DIF_LAND: u16 = 4;
const DIF_LAND_Z: i8 = 12;
const WALL: u16 = 0x10;
const FLOOR: u16 = 0x11;
const ROOF: u16 = 0x12;
const LAMP: u16 = 0x13;
const NODRAW: u16 = 0x14;
/// Graphic, flags, height, name.
const ITEMS: [(u16, u32, u8, &str); 5] = [
    (WALL, WALL_FLAG | IMPASSABLE, 20, "stone wall"),
    (FLOOR, BACKGROUND | SURFACE, 0, "wooden boards"),
    (ROOF, ROOF_FLAG, 3, "Shingles"),
    (LAMP, LIGHT_SOURCE, 10, "lamp post"),
    (NODRAW, 0, 0, "nodraw"),
];

/// Graphic, x, y, z, hue.
type Placed = (u16, u32, u32, i8, u16);
/// The land is at z 0 everywhere.
const STATICS: [Placed; 11] = [
    // The floor cuts the wall at half its height.
    (WALL, 1, 1, 0, 0),
    (FLOOR, 1, 1, 10, 0),
    // The floor lies on the wall's top.
    (WALL, 2, 1, 0, 0),
    (FLOOR, 2, 1, 20, 0),
    (FLOOR, 3, 1, 0, 0),
    (ROOF, 3, 1, 20, 0),
    (NODRAW, 9, 2, 0, 0),
    (LAMP, 9, 3, 5, 0),
    (FLOOR, 8, 8, 0, 0),
    (FLOOR, 8, 8, 0, 0),
    // The last cell of the map, under its land.
    (LAMP, 15, 15, -5, 7),
];
const DIF_STATIC: Placed = (LAMP, 1, 1, 30, 0);
const DIF_BLOCK: u32 = 0;

fn temp_dir(name: &str) -> PathBuf {
    let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let path = std::env::temp_dir().join(format!("uocf-facet-query-{name}-{}-{unique}", std::process::id()));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

fn map_block(land: u16, z: i8) -> Vec<u8> {
    let mut block = 0u32.to_le_bytes().to_vec();
    for _ in 0..BLOCK_CELLS {
        block.extend_from_slice(&land.to_le_bytes());
        block.push(z as u8);
    }
    block
}

fn static_records(statics: &[Placed]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(graphic, x, y, z, hue) in statics {
        bytes.extend_from_slice(&graphic.to_le_bytes());
        bytes.extend_from_slice(&[(x % BLOCK_SIDE) as u8, (y % BLOCK_SIDE) as u8, z as u8]);
        bytes.extend_from_slice(&hue.to_le_bytes());
    }
    bytes
}

fn index_entry(lookup: u32, length: usize) -> Vec<u8> {
    [lookup, length as u32, 0].iter().flat_map(|field| field.to_le_bytes()).collect()
}

fn write_tiledata(path: &Path) {
    let land_block = TILEDATA_HEADER + TILEDATA_BLOCK_TILES * LAND_TILE_LEN;
    let item_block = TILEDATA_HEADER + TILEDATA_BLOCK_TILES * ITEM_TILE_LEN;
    let items_start = TILEDATA_LAND_BLOCKS * land_block;
    let mut bytes = vec![0u8; items_start + TILEDATA_ITEM_BLOCKS * item_block];
    let offset = |id: u16, block: usize, tile: usize| {
        let id = usize::from(id);
        id / TILEDATA_BLOCK_TILES * block + TILEDATA_HEADER + id % TILEDATA_BLOCK_TILES * tile
    };
    let name_at = offset(GRASS, land_block, LAND_TILE_LEN) + LAND_NAME_OFFSET;
    bytes[name_at..][..b"grass".len()].copy_from_slice(b"grass");
    for (graphic, flags, height, name) in ITEMS {
        let start = items_start + offset(graphic, item_block, ITEM_TILE_LEN);
        bytes[start..][..size_of::<u32>()].copy_from_slice(&flags.to_le_bytes());
        bytes[start + ITEM_HEIGHT_OFFSET] = height;
        bytes[start + ITEM_NAME_OFFSET..][..name.len()].copy_from_slice(name.as_bytes());
    }
    fs::write(path, bytes).unwrap();
}

/// A client folder with facet 0 ([`STATICS`] on grass) and `tiledata.mul`, without difs.
fn write_client(dir: &Path) {
    let mut index = Vec::new();
    let mut data = Vec::new();
    for block_x in 0..BLOCKS_PER_SIDE {
        for block_y in 0..BLOCKS_PER_SIDE {
            let in_block = |&(_, x, y, ..): &Placed| (x / BLOCK_SIDE, y / BLOCK_SIDE) == (block_x, block_y);
            let records = static_records(&STATICS.into_iter().filter(in_block).collect::<Vec<_>>());
            index.extend(index_entry(if records.is_empty() { EMPTY_LOOKUP } else { data.len() as u32 }, records.len()));
            data.extend(records);
        }
    }
    let blocks = (BLOCKS_PER_SIDE * BLOCKS_PER_SIDE) as usize;
    fs::write(dir.join("map0.mul"), map_block(GRASS, 0).repeat(blocks)).unwrap();
    fs::write(dir.join("staidx0.mul"), index).unwrap();
    fs::write(dir.join("statics0.mul"), data).unwrap();
    write_tiledata(&dir.join("tiledata.mul"));
}

/// Difs that replace block [`DIF_BLOCK`]: other land, and [`DIF_STATIC`] as its only static.
fn write_difs(dir: &Path) {
    let records = static_records(&[DIF_STATIC]);
    fs::write(dir.join("mapdifl0.mul"), DIF_BLOCK.to_le_bytes()).unwrap();
    fs::write(dir.join("mapdif0.mul"), map_block(DIF_LAND, DIF_LAND_Z)).unwrap();
    fs::write(dir.join("stadifl0.mul"), DIF_BLOCK.to_le_bytes()).unwrap();
    fs::write(dir.join("stadifi0.mul"), index_entry(0, records.len())).unwrap();
    fs::write(dir.join("stadif0.mul"), records).unwrap();
}

fn facet_command(command: &str) -> Command {
    let mut run = Command::new(env!("CARGO_BIN_EXE_uocf-cli"));
    run.args(["facet", command, "--facet", FACET]);
    run
}

fn query(client: &Path, command: &str, args: &[&str]) -> Output {
    facet_command(command).arg("--client-dir").arg(client).args(["--size", MAP_SIZE]).args(args).output().expect("run uocf-cli")
}

fn stderr(run: &Output) -> String {
    String::from_utf8_lossy(&run.stderr).into_owned()
}

fn stdout(run: &Output) -> String {
    assert!(run.status.success(), "{}", stderr(run));
    String::from_utf8(run.stdout.clone()).expect("text")
}

/// The records of a run with `--json`.
fn records(run: &Output) -> Vec<Value> {
    stdout(run).lines().map(|line| serde_json::from_str(line).expect("a JSON object a line")).collect()
}

/// Graphic, x, y and z of each static a run with `--json` printed, in its order.
fn placed(run: &Output) -> Vec<(u16, u32, u32, i64)> {
    let number = |record: &Value, key: &str| record[key].as_i64().expect("a number");
    records(run)
        .iter()
        .map(|record| {
            (number(record, "graphic") as u16, number(record, "x") as u32, number(record, "y") as u32, number(record, "z"))
        })
        .collect()
}

fn assert_fails(run: &Output, texts: &[&str]) {
    let stderr = stderr(run);
    assert!(!run.status.success(), "{stderr}");
    assert!(run.stdout.is_empty(), "nothing on stdout");
    for text in texts {
        assert!(stderr.contains(text), "{text:?} in {stderr}");
    }
}

#[test]
fn list_area_combines_filters() {
    let dir = temp_dir("filters");
    write_client(&dir);
    let list = |args: &[&str]| placed(&query(&dir, "list-area", &[args, &["--json"]].concat()));

    assert_eq!(list(&["--flag", "wall,Impassable"]), [(WALL, 1, 1, 0), (WALL, 2, 1, 0)]);
    assert_eq!(list(&["--flag", "Wall,Roof"]), [], "all the flags");
    assert_eq!(list(&["--without-flag", "Surface,Wall,LightSource", "--not-name", "NoDraw"]), [(ROOF, 3, 1, 20)]);
    assert_eq!(list(&["--name", "shing"]), [(ROOF, 3, 1, 20)]);
    assert_eq!(list(&["--graphic", "0x12..0x13"]), [(ROOF, 3, 1, 20), (LAMP, 9, 3, 5), (LAMP, 15, 15, -5)]);
    assert_eq!(list(&["--graphic", "18,0x14"]), [(ROOF, 3, 1, 20), (NODRAW, 9, 2, 0)]);
    assert_eq!(list(&["--z", "..-1"]), [(LAMP, 15, 15, -5)]);
    assert_eq!(list(&["--z", "-5..5", "--height", "10"]), [(LAMP, 9, 3, 5), (LAMP, 15, 15, -5)]);
    assert_eq!(list(&["--height", "3..", "--z", "20", "--rect", "0,0,7,7"]), [(ROOF, 3, 1, 20)]);

    assert_eq!(list(&["--flag", "LightSource", "--near", "14,14"]), [(LAMP, 15, 15, -5), (LAMP, 9, 3, 5)], "nearest first");
    assert_eq!(list(&["--flag", "LightSource", "--near", "14,14", "--limit", "1"]), [(LAMP, 15, 15, -5)]);
    assert_eq!(list(&["--flag", "Surface", "--one-per", "8"]), [(FLOOR, 1, 1, 10), (FLOOR, 8, 8, 0)]);

    let none = query(&dir, "list-area", &["--graphic", "0x3000"]);
    assert_eq!(stdout(&none), "");
    assert!(stderr(&none).contains("0 statics found"), "{}", stderr(&none));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn list_area_prints_the_tile_and_the_land() {
    let dir = temp_dir("land");
    write_client(&dir);

    let text = stdout(&query(&dir, "list-area", &["--rect", "15,15,15,15", "--land"]));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].starts_with("15,15 land z    0  0x0003 grass"), "{text}");
    assert_eq!(lines[1], "15,15 z   -5 0x0013 h 10 lamp post            LightSource  hue 7  land z 0");

    let json = records(&query(&dir, "list-area", &["--rect", "15,15,15,15", "--land", "--near", "14,12", "--json"]));
    assert_eq!((json[0]["kind"].as_str(), json[0]["land"].as_u64()), (Some("land"), Some(GRASS.into())));
    let lamp = &json[1];
    assert_eq!((lamp["kind"].as_str(), lamp["name"].as_str()), (Some("static"), Some("lamp post")));
    assert_eq!((lamp["height"].as_u64(), lamp["hue"].as_u64(), lamp["land_z"].as_i64()), (Some(10), Some(7), Some(0)));
    assert_eq!((lamp["distance"].as_u64(), &lamp["flags"][0]), (Some(3), &Value::from("LightSource")));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn areas_stop_at_the_edges_of_the_map() {
    let dir = temp_dir("edges");
    write_client(&dir);
    let list = |args: &[&str]| placed(&query(&dir, "list-area", &[args, &["--json"]].concat()));

    assert_eq!(list(&["--rect", "15,15,15,15"]), [(LAMP, 15, 15, -5)]);
    assert_eq!(list(&["--rect", "14,14,14,15"]), []);
    assert_eq!(list(&["--near", "15,15", "--radius", "3"]), [(LAMP, 15, 15, -5)]);
    let cells = |args: &[&str]| stdout(&query(&dir, "list-area", &[args, &["--land", "--graphic", "0x3000"]].concat())).lines().count();
    assert_eq!(cells(&["--near", "0,0", "--radius", "2"]), 9, "clipped to the map");
    assert_eq!(cells(&["--rect", "0,0,15,15"]), (MAP_SIDE * MAP_SIDE) as usize);

    let map = "outside the 16x16 map, whose cells go from 0,0 to 15,15";
    assert_fails(&query(&dir, "list-area", &["--rect", "0,0,16,15"]), &["--rect 0,0,16,15", map]);
    assert_fails(&query(&dir, "count-statics", &["--rect", "0,16,0,16"]), &[map]);
    assert_fails(&query(&dir, "list-area", &["--near", "3,16", "--radius", "1"]), &["--near 3,16", map]);
    assert_fails(&query(&dir, "list-area", &["--rect", "5,5,4,6"]), &["5,5,4,6", "lowest x and y"]);
    assert_fails(&query(&dir, "list-area", &["--rect", "-1,0,4,6"]), &["-1,0,4,6", "not cells of a map"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn difs_apply_when_asked_for() {
    let dir = temp_dir("difs");
    write_client(&dir);
    write_difs(&dir);
    let area = ["--rect", "0,0,7,7", "--json"];

    let base = query(&dir, "list-area", &[&area[..], &["--difs", "ignore"]].concat());
    assert_eq!(placed(&base).len(), 6);
    assert!(stderr(&base).contains("no difs applied"), "{}", stderr(&base));

    let baked = query(&dir, "list-area", &[&area[..], &["--difs", "bake"]].concat());
    assert_eq!(placed(&baked), [(LAMP, 1, 1, 30)]);
    assert_eq!(records(&baked)[0]["land_z"].as_i64(), Some(DIF_LAND_Z.into()));
    assert!(stderr(&baked).contains("map and static difs applied"), "{}", stderr(&baked));

    // Without a client.exe the choice cannot be told: the note names the option.
    let auto = query(&dir, "list-area", &area);
    assert_eq!(placed(&auto), placed(&base));
    assert!(stderr(&auto).contains("--difs bake"), "{}", stderr(&auto));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn count_statics_by_graphic_and_by_square() {
    let dir = temp_dir("count");
    write_client(&dir);

    let counts = records(&query(&dir, "count-statics", &["--json"]));
    let counts: Vec<_> = counts.iter().map(|row| (row["graphic"].as_u64().unwrap() as u16, row["count"].as_u64().unwrap())).collect();
    assert_eq!(counts, [(FLOOR, 5), (WALL, 2), (LAMP, 2), (ROOF, 1), (NODRAW, 1)]);

    let run = query(&dir, "count-statics", &["--rect", "0,0,2,1", "--flag", "Surface"]);
    assert_eq!(stdout(&run), "       2 0x0011 h  0 wooden boards        Background|Surface\n");
    assert!(stderr(&run).contains("2 statics counted, 1 graphics."), "{}", stderr(&run));

    let run = query(&dir, "count-statics", &["--squares", "10", "--limit", "2"]);
    assert_eq!(stdout(&run), "      10 --rect 0,0,9,9\n       1 --rect 10,10,15,15\n", "the last square ends with the map");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn find_cells_relates_the_statics_of_a_cell() {
    let dir = temp_dir("cells");
    write_client(&dir);
    let find = |args: &[&str]| placed(&query(&dir, "find-cells", &[args, &["--json"]].concat()));

    assert_eq!(find(&["--flag", "Wall", "--other-flag", "Surface", "--other-inside"]), [(WALL, 1, 1, 0)], "not at the top");
    assert_eq!(find(&["--flag", "Wall", "--other-flag", "Surface", "--other-dz", "1.."]), [(WALL, 1, 1, 0), (WALL, 2, 1, 0)]);
    assert_eq!(find(&["--flag", "Roof", "--other-flag", "Surface", "--other-dz", "-25..-15"]), [(ROOF, 3, 1, 20)]);
    assert_eq!(find(&["--flag", "Roof", "--other-flag", "Surface", "--other-dz", "1.."]), []);
    assert_eq!(find(&["--land-dz", "1.."]), [(LAMP, 15, 15, -5)]);
    assert_eq!(find(&["--land-dz", "..-20", "--other-name", "boards"]), [(ROOF, 3, 1, 20)], "both relations");
    assert_eq!(find(&["--graphic", "0x11", "--other-graphic", "0x11"]), [(FLOOR, 8, 8, 0); 2], "a static is not its own other");

    let text = stdout(&query(&dir, "find-cells", &["--flag", "Wall", "--other-inside"]));
    assert_eq!(
        text,
        "1,1 z    0 0x0010 h 20 stone wall           Wall|Impassable  land z 0\n    \
         with z   10 0x0011 h  0 wooden boards        Background|Surface  dz +10\n"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_package_answers_as_the_classic_files_do() {
    let dir = temp_dir("package");
    write_client(&dir);
    fs::write(dir.join("radarcol.mul"), vec![0u8; RADARCOL_COLORS * size_of::<u16>()]).unwrap();
    let side = MAP_SIDE.to_string();
    let made = facet_command("from-classic")
        .arg("--client-dir")
        .arg(&dir)
        .args(["--width", &side, "--height", &side, "--output-dir"])
        .arg(dir.join("out"))
        .output()
        .expect("run uocf-cli");
    assert!(made.status.success(), "{}", stderr(&made));
    let package = |command: &str, args: &[&str]| {
        let mut run = facet_command(command);
        run.arg("--uop").arg(dir.join("out/facet0.uop")).args(args);
        run
    };

    let tiledata = dir.join("tiledata.mul").display().to_string();
    for (command, args) in [
        ("list-area", &["--rect", "0,0,15,15", "--land", "--json"][..]),
        ("count-statics", &["--json"]),
        ("find-cells", &["--other-inside", "--json"]),
    ] {
        let run = package(command, &[args, &["--tiledata", &tiledata]].concat()).output().expect("run uocf-cli");
        let mut found = stdout(&run).lines().map(str::to_owned).collect::<Vec<_>>();
        let mut expected = stdout(&query(&dir, command, args)).lines().map(str::to_owned).collect::<Vec<_>>();
        found.sort();
        expected.sort();
        assert_eq!(found, expected, "{command}");
    }
    assert_fails(&package("count-statics", &[]).output().expect("run uocf-cli"), &["--tiledata"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn errors_say_what_is_wrong() {
    let dir = temp_dir("errors");
    write_client(&dir);

    assert_fails(&query(&dir, "list-area", &["--flag", "Roofing"]), &["unknown tile flag \"Roofing\"", "LightSource", "Roof,"]);
    assert_fails(&query(&dir, "list-area", &["--z", "9..3"]), &["9..3"]);
    assert_fails(&query(&dir, "list-area", &[]), &["--rect", "--flag"]);
    assert_fails(&query(&dir, "list-area", &["--land", "--flag", "Roof"]), &["--land needs --rect"]);
    assert_fails(&query(&dir, "find-cells", &["--flag", "Roof"]), &["--other-flag", "--land-dz"]);

    fs::remove_file(dir.join("tiledata.mul")).unwrap();
    assert_fails(&query(&dir, "count-statics", &[]), &["tiledata.mul", "--tiledata"]);
    fs::remove_file(dir.join("statics0.mul")).unwrap();
    assert_fails(&query(&dir, "count-statics", &[]), &["statics0.mul"]);
    fs::remove_file(dir.join("map0.mul")).unwrap();
    assert_fails(&query(&dir, "count-statics", &[]), &["map0"]);
    let _ = fs::remove_dir_all(dir);
}
