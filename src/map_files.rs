//! Parses all game/mod archives into the map-data collections.
//! Port of `packages/clis/parser/game-files/map-files-parser.ts` in truckermudgeon/maps.

use crate::archive::{CombinedEntries, Entries, FileEntry};
use crate::defs::{parse_def_files, DefData, ModelDescriptionPlus, PrefabDescriptionPlus};
use crate::details::{DetailBody, DetailRecord};
use crate::formats::dds::parse_dds;
use crate::formats::ppd::PrefabDescription;
use crate::sector::parse_sector;
use crate::sii::parse_sii_to_json;
use crate::types::*;
use serde_json::{Map as JsonMap, Value};
// Deterministic hashers - see archive.rs.
use rayon::prelude::*;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::collections::hash_map::Entry;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const ETS2_OTHER_ICONS: [&str; 12] = [
    "viewpoint",
    "photo_sight_captured",
    "parking_ico",
    "gas_ico",
    "service_ico",
    "weigh_station_ico",
    "dealer_ico",
    "garage_large_ico",
    "recruitment_ico",
    "city_names_ico",
    "companies_ico",
    "road_numbers_ico",
];

#[derive(Default)]
pub struct SectorMap {
    /// Sorted by uid, one item per uid.
    pub items: Vec<Item>,
    pub nodes: Vec<Node>,
    pub detail: Vec<DetailRecord>,
}

/// A definition written with its token as the first field.
#[derive(serde::Serialize)]
pub struct Described<T> {
    pub token: String,
    #[serde(flatten)]
    pub description: T,
}

#[derive(Default)]
pub struct MapFilesResult {
    pub detail: BTreeMap<&'static str, Vec<DetailRecord>>,
    pub map_name: String,
    pub only_defs: bool,
    pub defs: HashMap<String, Vec<Value>>,
    pub prefab_descriptions: Vec<Described<PrefabDescriptionPlus>>,
    pub model_descriptions: Vec<Described<ModelDescriptionPlus>>,
    pub icons: HashMap<String, Vec<u8>>,
    pub nodes: Vec<Node>,
    pub roads: Vec<Road>,
    pub prefabs: Vec<Prefab>,
    pub models: Vec<Model>,
    pub signs: Vec<Sign>,
    pub triggers: Vec<Trigger>,
    pub map_areas: Vec<MapArea>,
    pub companies: Vec<CompanyItem>,
    pub cutscenes: Vec<Cutscene>,
    pub dividers: Vec<Divider>,
    pub pois: Vec<Poi>,
    pub elevation: Vec<[i32; 3]>,
    pub trajectories: Vec<TrajectoryItem>,
    pub ferries: Vec<Value>,
}

/// Sorts by uid. When a uid repeats, the entry that came last is kept.
fn sort_by_uid_keep_last<T>(entries: &mut Vec<T>, uid: impl Fn(&T) -> u64) {
    entries.sort_by_key(|entry| uid(entry));
    entries.dedup_by(|later, earlier| {
        let same_uid = uid(later) == uid(earlier);
        if same_uid {
            std::mem::swap(later, earlier);
        }
        same_uid
    });
}

struct NodeTable {
    nodes: Vec<Node>,
    index_by_uid: HashMap<u64, u32>,
}

impl NodeTable {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            nodes: Vec::with_capacity(capacity),
            index_by_uid: HashMap::with_capacity_and_hasher(capacity, Default::default()),
        }
    }

    /// Replaces an earlier node with the same uid.
    fn insert(&mut self, node: Node) {
        match self.index_by_uid.entry(node.uid.0) {
            Entry::Occupied(entry) => self.nodes[*entry.get() as usize] = node,
            Entry::Vacant(entry) => {
                entry.insert(self.nodes.len() as u32);
                self.nodes.push(node);
            }
        }
    }

    fn get(&self, uid: &u64) -> Option<&Node> {
        self.index_by_uid
            .get(uid)
            .map(|index| &self.nodes[*index as usize])
    }

    fn contains(&self, uid: &u64) -> bool {
        self.index_by_uid.contains_key(uid)
    }
}

fn vec_of<T: serde::Serialize>(v: &[T]) -> Vec<Value> {
    v.iter()
        .filter_map(|e| serde_json::to_value(e).ok())
        .collect()
}

pub fn parse_map_files(
    game_archive_paths: &[PathBuf],
    mod_archive_paths: &[PathBuf],
    requested_map: Option<&str>,
    only_defs: bool,
    timing: bool,
) -> Result<MapFilesResult, String> {
    let mut last_time = std::time::Instant::now();
    let mut print_time = |name: &str| {
        if timing {
            let now = std::time::Instant::now();
            eprintln!("{} took {:?}", name, now.duration_since(last_time));
            last_time = now;
        }
    };

    let game_archives = open_archives(game_archive_paths);
    let mod_archives = open_archives(mod_archive_paths);
    let game_combined = CombinedEntries::new(game_archives.clone());
    let combined = CombinedEntries::new([game_archives, mod_archives.clone()].concat());
    // Each mod replaces whole sectors and icons of the layers before it.
    let layers: Vec<CombinedEntries> = std::iter::once(game_combined.clone())
        .chain(
            mod_archives
                .iter()
                .cloned()
                .map(|archive| CombinedEntries::new(vec![archive])),
        )
        .collect();

    print_time("archive open");

    let application = parse_application(&game_combined);
    eprintln!("parsing application: {}", application);
    let map_name = select_map(&combined, &application, requested_map)?;

    let mut l10n: HashMap<String, String> = HashMap::default();
    for layer in &layers {
        l10n.extend(
            parse_locale_files(layer)
                .remove("en_us")
                .unwrap_or_default(),
        );
    }

    let def_data = parse_def_files(&combined, &application);

    print_time("defs");

    if only_defs {
        let (defs, prefab_descriptions, model_descriptions) = to_def_data(def_data, &l10n);
        return Ok(MapFilesResult {
            map_name,
            only_defs: true,
            defs,
            prefab_descriptions,
            model_descriptions,
            ..Default::default()
        });
    }

    let mod_maps = find_map_names(&CombinedEntries::new(mod_archives));
    for skipped in mod_maps.iter().filter(|name| **name != map_name) {
        eprintln!(
            "skipping mod map \"{skipped}\", use --map {skipped} to read it instead of {map_name}"
        );
    }

    let icons = parse_icons(&layers);
    print_time("icons");

    let mut sector_data = parse_sectors(&layers, &map_name);
    print_time("sectors");

    let mut detail: BTreeMap<&'static str, Vec<DetailRecord>> = DetailBody::KINDS
        .into_iter()
        .map(|kind| (kind, Vec::new()))
        .collect();
    for sector in sector_data.values_mut() {
        for record in std::mem::take(&mut sector.detail) {
            detail.entry(record.body.kind()).or_default().push(record);
        }
    }
    for records in detail.values_mut() {
        records.sort_by_key(|record| record.uid.hex_text_order());
        records.dedup_by_key(|record| record.uid);
    }

    let result = MapFilesResult {
        detail,
        map_name,
        ..post_process(def_data, sector_data, &icons, &l10n)
    };

    print_time("post-process");

    Ok(MapFilesResult { icons, ..result })
}

fn open_archives(paths: &[PathBuf]) -> Vec<Arc<Entries>> {
    let opened: Vec<Result<Entries, String>> = paths
        .par_iter()
        .map(|path| crate::archive::open_archive(path))
        .collect();
    paths
        .iter()
        .zip(opened)
        .filter_map(|(path, archive)| match archive {
            Ok(entries) => Some(Arc::new(entries)),
            Err(e) => {
                eprintln!("failed to open {}: {}", path.display(), e);
                None
            }
        })
        .collect()
}

fn parse_application(entries: &CombinedEntries) -> String {
    let Some(file) = entries.get_file("version.sii") else {
        return "eut2".to_string();
    };
    let Ok(raw) = file.read() else {
        return "eut2".to_string();
    };
    let Some(json) = parse_sii_to_json("version.sii", &raw) else {
        return "eut2".to_string();
    };
    let Some(fs) = json.get("fsPackSet").and_then(|v| v.as_object()) else {
        return "eut2".to_string();
    };
    let Some(first) = fs.values().next() else {
        return "eut2".to_string();
    };
    match first.get("application").and_then(|v| v.as_str()) {
        Some(app) => app.to_string(),
        None => "eut2".to_string(),
    }
}

fn parse_sector_key(key: &str) -> Option<(i32, i32)> {
    let b = key.as_bytes();
    if b.len() != 13 || &key[..3] != "sec" {
        return None;
    }
    if b[3] != b'+' && b[3] != b'-' {
        return None;
    }
    if b[8] != b'+' && b[8] != b'-' {
        return None;
    }
    if !key[4..8].bytes().all(|c| c.is_ascii_digit())
        || !key[9..13].bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let mut x: i32 = key[4..8].parse().ok()?;
    let mut y: i32 = key[9..13].parse().ok()?;
    if b[3] == b'-' {
        x = -x;
    }
    if b[8] == b'-' {
        y = -y;
    }
    Some((x, y))
}

fn set_item_xy(item: &mut Item, sx: i32, sy: i32) {
    match item {
        Item::Terrain(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Building(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Road(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Prefab(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Model(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Company(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::MapOverlay(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Ferry(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::City(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Trigger(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Sign(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Curve(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::TrajectoryItem(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::MapArea(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
        Item::Cutscene(i) => {
            i.sector_x = sx;
            i.sector_y = sy;
        }
    }
}

struct SectorFiles {
    position: (i32, i32),
    files: Vec<Arc<dyn FileEntry>>,
}

fn sector_file_names(entries: &CombinedEntries, map_name: &str) -> Vec<String> {
    let Some(directory) = entries.get_directory(&format!("map/{map_name}")) else {
        return Vec::new();
    };
    let mut files = directory.files;
    files.retain(|f| f.ends_with(".base") || f.ends_with(".aux"));
    files
}

fn find_map_names(entries: &CombinedEntries) -> Vec<String> {
    let Some(directory) = entries.get_directory("map") else {
        return Vec::new();
    };
    let mut names = directory.subdirectories;
    names.retain(|name| !sector_file_names(entries, name).is_empty());
    names.sort();
    names
}

fn select_map(
    entries: &CombinedEntries,
    application: &str,
    requested: Option<&str>,
) -> Result<String, String> {
    let Some(name) = requested else {
        let default = if application == "ats" {
            "usa"
        } else {
            "europe"
        };
        return Ok(default.to_string());
    };
    if sector_file_names(entries, name).is_empty() {
        return Err(format!(
            "no map named \"{name}\". Maps found: {}",
            find_map_names(entries).join(", ")
        ));
    }
    Ok(name.to_string())
}

fn find_sector_files(entries: &CombinedEntries, map_name: &str) -> HashMap<String, SectorFiles> {
    let mut sectors: HashMap<String, SectorFiles> = HashMap::default();
    for f in sector_file_names(entries, map_name) {
        let sector_key = f.trim_end_matches(".base").trim_end_matches(".aux");
        let Some(position) = parse_sector_key(sector_key) else {
            eprintln!("unexpected sector key \"{}\"", sector_key);
            continue;
        };
        let Some(base_file) = entries.get_file(&format!("map/{}/{}", map_name, f)) else {
            continue;
        };
        sectors
            .entry(sector_key.to_string())
            .or_insert_with(|| SectorFiles {
                position,
                files: Vec::new(),
            })
            .files
            .push(base_file);
    }
    sectors
}

/// `None` when no file of the sector could be decoded.
fn decode_sector(key: &str, sector_files: &SectorFiles) -> Option<SectorMap> {
    let (sx, sy) = sector_files.position;
    let mut sector_map: Option<SectorMap> = None;
    for file in &sector_files.files {
        let raw = match file.read() {
            Ok(raw) => raw,
            Err(e) => {
                eprintln!("error reading map sector {}: {}", key, e);
                continue;
            }
        };
        let decoded = match parse_sector(&raw) {
            Ok(Some(decoded)) => decoded,
            Ok(None) => continue,
            Err(e) => {
                eprintln!("error parsing sector file {}: {}", key, e);
                continue;
            }
        };
        let sector_map = sector_map.get_or_insert_with(SectorMap::default);
        for mut record in decoded.detail {
            record.sector_x = sx;
            record.sector_y = sy;
            sector_map.detail.push(record);
        }
        for mut item in decoded.items {
            set_item_xy(&mut item, sx, sy);
            sector_map.items.push(item);
        }
        for mut node in decoded.nodes {
            node.sector_x = sx;
            node.sector_y = sy;
            sector_map.nodes.push(node);
        }
    }
    let mut sector_map = sector_map?;
    sort_by_uid_keep_last(&mut sector_map.items, Item::uid);
    sector_map.items.shrink_to_fit();
    sector_map.nodes.shrink_to_fit();
    Some(sector_map)
}

/// Decodes each sector from the last layer that has a readable version of it.
fn parse_sectors(layers: &[CombinedEntries], map_name: &str) -> BTreeMap<String, SectorMap> {
    let mut versions_by_key: BTreeMap<String, Vec<SectorFiles>> = BTreeMap::new();
    for layer in layers {
        for (key, sector_files) in find_sector_files(layer, map_name) {
            versions_by_key.entry(key).or_default().push(sector_files);
        }
    }
    versions_by_key
        .into_par_iter()
        .filter_map(|(key, versions)| {
            let sector_map = versions
                .iter()
                .rev()
                .find_map(|sector_files| decode_sector(&key, sector_files))?;
            Some((key, sector_map))
        })
        .collect()
}

pub fn parse_locale_files(entries: &CombinedEntries) -> HashMap<String, HashMap<String, String>> {
    let mut out: HashMap<String, HashMap<String, String>> = HashMap::default();
    let Some(locale) = entries.get_directory("locale") else {
        return out;
    };
    if !locale.subdirectories.iter().any(|s| s == "en_us") {
        return out;
    }
    let Some(sub) = entries.get_directory("locale/en_us") else {
        return out;
    };
    let map = out.entry("en_us".to_string()).or_default();
    for f in &sub.files {
        if !f.starts_with("local") && f != "photoalbum.sui" {
            continue;
        }
        let path = format!("locale/en_us/{}", f);
        let Some(file) = entries.get_file(&path) else {
            continue;
        };
        let Ok(raw) = file.read() else {
            continue;
        };
        let Some(json) = parse_sii_to_json(&path, &raw) else {
            continue;
        };
        let Some(loc) = json
            .get("localizationDb")
            .and_then(|v| v.get(".localization"))
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        let Some(keys) = loc.get("key").and_then(|v| v.as_array()) else {
            continue;
        };
        let Some(vals) = loc.get("val").and_then(|v| v.as_array()) else {
            continue;
        };
        for (k, v) in keys.iter().zip(vals.iter()) {
            if let (Some(k), Some(v)) = (k.as_str(), v.as_str()) {
                map.insert(k.to_string(), v.to_string());
            }
        }
    }
    out
}

fn read_tobj_paths(
    dir: &str,
    files: &[String],
    filter: &dyn Fn(&str) -> bool,
    to_key: &dyn Fn(&str) -> String,
    entries: &CombinedEntries,
    tobj_paths: &mut HashMap<String, String>,
    sdf_aux: &mut HashMap<String, Vec<Vec<f64>>>,
) {
    for f in files {
        if !filter(f) {
            continue;
        }
        let path = format!("{}/{}", dir, f);
        let Some(file) = entries.get_file(&path) else {
            continue;
        };
        let Ok(raw) = file.read() else {
            continue;
        };
        let Some(json) = parse_sii_to_json(&path, &raw) else {
            continue;
        };
        let key = to_key(f);
        if let Some(effect) = json.get("effect").and_then(|v| v.as_object()) {
            let rfx = effect
                .get("ui.sdf.rfx")
                .or_else(|| effect.get("ui.rfx"))
                .and_then(|v| v.as_object());
            let Some(rfx) = rfx else {
                continue;
            };
            let source = rfx.get("texture").and_then(|t| {
                if let Some(s) = t.get("source").and_then(|s| s.as_str()) {
                    Some(s)
                } else if let Some(obj) = t.as_object() {
                    obj.values()
                        .find_map(|v| v.get("source").and_then(|s| s.as_str()))
                } else {
                    None
                }
            });
            let Some(source) = source else {
                continue;
            };
            let clean_source = source.trim_start_matches('/');
            let full_path = if clean_source.contains('/') {
                clean_source.to_string()
            } else {
                format!("{}/{}", dir, clean_source)
            };
            tobj_paths.insert(key.clone(), full_path);

            if let Some(aux) = effect
                .get("ui.sdf.rfx")
                .and_then(|v| v.get("aux"))
                .and_then(|v| v.as_array())
            {
                let parsed: Vec<Vec<f64>> = aux
                    .iter()
                    .filter_map(|e| {
                        e.as_array()
                            .map(|a| a.iter().filter_map(|n| n.as_f64()).collect::<Vec<f64>>())
                    })
                    .collect();
                if !parsed.is_empty() {
                    sdf_aux.insert(key, parsed);
                }
            }
        } else if let Some(mat) = json.get("material").and_then(|v| v.as_object()) {
            let source = mat.get("ui").and_then(|u| {
                if let Some(s) = u.get("texture").and_then(|s| s.as_str()) {
                    Some(s)
                } else if let Some(obj) = u.as_object() {
                    obj.values()
                        .find_map(|v| v.get("texture").and_then(|s| s.as_str()))
                } else {
                    None
                }
            });
            let Some(source) = source else {
                continue;
            };
            let clean_source = source.trim_start_matches('/');
            let full_path = if clean_source.contains('/') {
                clean_source.to_string()
            } else {
                format!("{}/{}", dir, clean_source)
            };
            tobj_paths.insert(key, full_path);
        }
    }
}

struct IconSources {
    tobj_paths: HashMap<String, String>,
    sdf_aux: HashMap<String, Vec<Vec<f64>>>,
}

fn find_icons(entries: &CombinedEntries) -> IconSources {
    let mut tobj_paths: HashMap<String, String> = HashMap::default();
    let mut sdf_aux: HashMap<String, Vec<Vec<f64>>> = HashMap::default();
    if let Some(dir) = entries.get_directory("material/ui/map/road") {
        eprintln!("found material/ui/map/road with {} files", dir.files.len());
        read_tobj_paths(
            "material/ui/map/road",
            &dir.files,
            &|f| f.starts_with("road_") && f.ends_with(".mat"),
            &|f| {
                f.strip_prefix("road_")
                    .unwrap_or(f)
                    .trim_end_matches(".mat")
                    .to_string()
            },
            entries,
            &mut tobj_paths,
            &mut sdf_aux,
        );
    } else {
        eprintln!("could not find directory material/ui/map/road");
    }
    if let Some(dir) = entries.get_directory("material/ui/company/small") {
        eprintln!(
            "found material/ui/company/small with {} files",
            dir.files.len()
        );
        read_tobj_paths(
            "material/ui/company/small",
            &dir.files,
            &|f| f.ends_with(".mat"),
            &|f| f.trim_end_matches(".mat").to_string(),
            entries,
            &mut tobj_paths,
            &mut sdf_aux,
        );
    } else {
        eprintln!("could not find directory material/ui/company/small");
    }
    if let Some(dir) = entries.get_directory("material/ui/map") {
        eprintln!("found material/ui/map with {} files", dir.files.len());
        read_tobj_paths(
            "material/ui/map",
            &dir.files,
            &|f| f.ends_with(".mat") && ETS2_OTHER_ICONS.iter().any(|n| f == format!("{}.mat", n)),
            &|f| f.trim_end_matches(".mat").to_string(),
            entries,
            &mut tobj_paths,
            &mut sdf_aux,
        );
    } else {
        eprintln!("could not find directory material/ui/map");
    }
    eprintln!("tobj_paths collected: {}", tobj_paths.len());

    IconSources {
        tobj_paths,
        sdf_aux,
    }
}

/// `None` when the data is not a TOBJ file. HashFS v2 archives store the texture in its place.
fn tobj_texture_path(tobj: &[u8]) -> Option<&str> {
    if !tobj.starts_with(&[0x01, 0x0a, 0xb1, 0x70]) {
        return None;
    }
    let length = u32::from_le_bytes(tobj.get(40..44)?.try_into().ok()?) as usize;
    let path = tobj.get(48..)?.get(..length)?;
    Some(std::str::from_utf8(path).ok()?.trim_start_matches('/'))
}

fn read_texture(entries: &CombinedEntries, tobj: &dyn FileEntry) -> Result<Vec<u8>, String> {
    let data = tobj.read()?;
    match tobj_texture_path(&data) {
        Some(path) => entries
            .get_file(path)
            .ok_or_else(|| format!("could not find {path}"))?
            .read(),
        None => Ok(data),
    }
}

fn decode_icon(entries: &CombinedEntries, sources: &IconSources, name: &str) -> Option<Vec<u8>> {
    let tobj_path = sources.tobj_paths.get(name)?;
    let Some(tobj) = entries
        .get_file(tobj_path)
        .or_else(|| entries.get_file(&tobj_path.replace(".tobj", ".dds")))
    else {
        eprintln!("could not find {}", tobj_path);
        return None;
    };
    match read_texture(entries, tobj.as_ref()) {
        Ok(buf) => {
            let png = parse_dds(&buf, sources.sdf_aux.get(name));
            if png.is_none() {
                eprintln!("error parsing {}", tobj_path);
            }
            png
        }
        Err(e) => {
            eprintln!("error reading {}: {}", tobj_path, e);
            None
        }
    }
}

/// Decodes each icon from the last layer that has a readable version of it.
fn parse_icons(layers: &[CombinedEntries]) -> HashMap<String, Vec<u8>> {
    let sources: Vec<IconSources> = layers.iter().map(find_icons).collect();
    let mut seen: HashSet<&String> = HashSet::default();
    let names: Vec<&String> = sources
        .iter()
        .flat_map(|layer| layer.tobj_paths.keys())
        .filter(|name| seen.insert(name))
        .collect();
    let pngs: Vec<(String, Vec<u8>)> = names
        .into_par_iter()
        .filter_map(|name| {
            let png = layers
                .iter()
                .zip(&sources)
                .rev()
                .find_map(|(entries, sources)| decode_icon(entries, sources, name))?;
            Some((name.clone(), png))
        })
        .collect();
    eprintln!("parsed {} icons", pngs.len());
    pngs.into_iter().collect()
}

fn add_ref(v: &mut Vec<u64>, seen: &mut HashSet<u64>, uid: u64) {
    if seen.insert(uid) {
        v.push(uid);
    }
}

fn check_reference<T: std::fmt::Debug>(
    refs: &[T],
    is_known: impl Fn(&T) -> bool,
    field_name: &str,
    item_uid: u64,
) {
    for r in refs {
        if !is_known(r) {
            eprintln!("unknown {} {:?} for item 0x{:x}.", field_name, r, item_uid);
        }
    }
}

const SPLIT_THRESHOLD: f64 = 2.0;
const SPLIT_THRESHOLD_SQ: f64 = SPLIT_THRESHOLD * SPLIT_THRESHOLD;

#[inline]
fn within_split_threshold(ax: f64, ay: f64, bx: f64, by: f64) -> bool {
    let dx = bx - ax;
    let dy = by - ay;
    dx.abs() < SPLIT_THRESHOLD
        && dy.abs() < SPLIT_THRESHOLD
        && (dx * dx + dy * dy) < SPLIT_THRESHOLD_SQ
}

#[inline]
fn spatial_cell(coord: f64) -> i64 {
    (coord * 0.5).floor() as i64
}

struct SegmentGrid {
    heads: HashMap<(i64, i64), u32>,
    entries: Vec<([f64; 4], u32)>,
}

impl SegmentGrid {
    fn with_capacity(segment_count: usize) -> Self {
        let cap = segment_count.saturating_mul(2);
        Self {
            heads: HashMap::with_capacity_and_hasher(cap, Default::default()),
            entries: Vec::with_capacity(cap),
        }
    }

    fn insert(&mut self, ax: f64, ay: f64, bx: f64, by: f64) {
        if !ax.is_finite() || !ay.is_finite() || !bx.is_finite() || !by.is_finite() {
            return;
        }
        self.insert_directed(ax, ay, bx, by);
        self.insert_directed(bx, by, ax, ay);
    }

    #[inline]
    fn insert_directed(&mut self, px: f64, py: f64, qx: f64, qy: f64) {
        let key = (spatial_cell(px), spatial_cell(py));
        let idx = self.entries.len() as u32;
        let next = self.heads.insert(key, idx).unwrap_or(u32::MAX);
        self.entries.push(([px, py, qx, qy], next));
    }

    fn matches(&self, rx0: f64, ry0: f64, rx1: f64, ry1: f64) -> bool {
        if !rx0.is_finite() || !ry0.is_finite() || !rx1.is_finite() || !ry1.is_finite() {
            return false;
        }
        let cx = spatial_cell(rx0);
        let cy = spatial_cell(ry0);
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(&head) = self.heads.get(&(cx.wrapping_add(dx), cy.wrapping_add(dy)))
                else {
                    continue;
                };
                let mut idx = head;
                while idx != u32::MAX {
                    let ([px, py, qx, qy], next) = self.entries[idx as usize];
                    if within_split_threshold(rx0, ry0, px, py)
                        && within_split_threshold(rx1, ry1, qx, qy)
                    {
                        return true;
                    }
                    idx = next;
                }
            }
        }
        false
    }
}

// Port of @truckermudgeon/map/prefabs.ts `toMapPosition`.
fn to_map_position(
    position: (f64, f64),
    prefab_item: &Prefab,
    prefab_description: &PrefabDescription,
    nodes: &NodeTable,
) -> (f64, f64) {
    let Some(origin_node) = nodes.get(&prefab_item.node_uids[0].0) else {
        eprintln!(
            "missing origin node {:x} for prefab {:x}",
            prefab_item.node_uids[0].0, prefab_item.uid.0
        );
        return position;
    };
    let Some(prefab_origin) = prefab_description
        .nodes
        .get(prefab_item.origin_node_index as usize)
    else {
        eprintln!(
            "originNodeIndex {} out of bounds for prefab {:x}",
            prefab_item.origin_node_index, prefab_item.uid.0
        );
        return position;
    };
    let (ox, oy) = (origin_node.x, origin_node.y);
    let (px, py) = position;
    // translate(position, translate(originPosition, [-prefabOrigin.x, -prefabOrigin.y]))
    let (tx, ty) = (
        px + ox - prefab_origin.x as f64,
        py + oy - prefab_origin.y as f64,
    );
    let theta = origin_node.rotation - prefab_origin.rotation as f64;
    let (sint, cost) = theta.sin_cos();
    (
        cost * (tx - ox) - sint * (ty - oy) + ox,
        sint * (tx - ox) + cost * (ty - oy) + oy,
    )
}

fn to_dealer_label(prefab_path: &str) -> String {
    if !prefab_path.contains("/truck_dealer/") {
        eprintln!("Unexpected prefab path for truck dealer: {}", prefab_path);
        return "Unknown Dealer".to_string();
    }
    let idx = prefab_path.rfind("/truck_dealer/").unwrap() + "/truck_dealer/".len();
    let rest = &prefab_path[idx..];
    let dealer: Option<&str> = if let Some(r) = rest.strip_prefix("truck_dealer_") {
        match r.find('.') {
            Some(dot) => {
                let (name, suffix) = r.split_at(dot);
                if suffix == ".ppd" {
                    Some(name)
                } else {
                    None
                }
            }
            None => None,
        }
    } else {
        rest.split('/').next().filter(|s| !s.is_empty())
    };
    let Some(dealer) = dealer else {
        eprintln!("Could not extract dealer from path: {}", prefab_path);
        return "Unknown Dealer".to_string();
    };
    match dealer {
        "mb" => "Mercedes-Benz".to_string(),
        "westernstar" => "Western Star".to_string(),
        "daf" | "man" => dealer.to_uppercase(),
        "freightliner" | "international" | "iveco" | "kenworth" | "mack" | "peterbilt"
        | "renault" | "scania" | "volvo" => {
            let mut chars = dealer.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
        other => {
            eprintln!("unknown dealer code: {} in path: {}", other, prefab_path);
            other.to_string()
        }
    }
}

fn with_localized_name(mut v: Value, l10n: &HashMap<String, String>) -> Value {
    let Some(obj) = v.as_object_mut() else {
        return v;
    };
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let localized = obj
        .get("nameLocalized")
        .and_then(|v| v.as_str())
        .map(|s| s.replace('@', ""));
    obj.remove("nameLocalized");
    let final_name = match localized {
        Some(k) => l10n.get(&k).cloned().unwrap_or(name),
        None => name,
    };
    obj.insert("name".into(), Value::String(final_name));
    v
}

fn values_with_tokens(map: HashMap<String, Value>) -> Vec<Value> {
    let mut out = Vec::with_capacity(map.len());
    for (token, v) in map {
        let mut n = JsonMap::new();
        n.insert("token".into(), Value::String(token));
        if let Value::Object(fields) = v {
            for (k, val) in fields {
                n.insert(k, val);
            }
        }
        out.push(Value::Object(n));
    }
    sorted_by_token(out)
}

fn described<T>(map: HashMap<String, T>) -> Vec<Described<T>> {
    let mut out: Vec<Described<T>> = map
        .into_iter()
        .map(|(token, description)| Described { token, description })
        .collect();
    out.sort_by(|a, b| a.token.cmp(&b.token));
    out
}

fn to_def_data(
    def_data: DefData,
    l10n: &HashMap<String, String>,
) -> (
    HashMap<String, Vec<Value>>,
    Vec<Described<PrefabDescriptionPlus>>,
    Vec<Described<ModelDescriptionPlus>>,
) {
    let countries = values_with_tokens(def_data.countries)
        .into_iter()
        .map(|v| with_localized_name(v, l10n))
        .collect();
    let mut defs = HashMap::default();
    defs.insert("countries".into(), countries);
    for (name, values) in [
        ("companyDefs", def_data.companies),
        ("roadLooks", def_data.road_looks),
        ("trafficLanes", def_data.traffic_lanes),
        ("semaphoreProfiles", def_data.semaphore_profiles),
        ("signDescriptions", def_data.signs),
        ("achievements", def_data.achievements),
        ("routes", def_data.routes),
        ("mileageTargets", def_data.mileage_targets),
    ] {
        defs.insert(name.into(), values_with_tokens(values));
    }
    (
        defs,
        described(def_data.prefabs),
        described(def_data.models),
    )
}

fn post_process(
    mut def_data: DefData,
    mut sectors: BTreeMap<String, SectorMap>,
    icons: &HashMap<String, Vec<u8>>,
    l10n: &HashMap<String, String>,
) -> MapFilesResult {
    eprintln!("building node and item LUTs...");
    let mut nodes_by_uid =
        NodeTable::with_capacity(sectors.values().map(|sector| sector.nodes.len()).sum());
    let mut items_by_uid: Vec<(u64, &Item)> =
        Vec::with_capacity(sectors.values().map(|sector| sector.items.len()).sum());
    for sector in sectors.values_mut() {
        for node in std::mem::take(&mut sector.nodes) {
            nodes_by_uid.insert(node);
        }
    }
    for sector in sectors.values() {
        items_by_uid.extend(sector.items.iter().map(|item| (item.uid(), item)));
    }
    sort_by_uid_keep_last(&mut items_by_uid, |(uid, _)| *uid);
    eprintln!("built {} node LUT entries", nodes_by_uid.nodes.len());
    eprintln!("built {} item LUT entries", items_by_uid.len());

    let is_known_node = |uid: &u64| nodes_by_uid.contains(uid);

    let mut referenced_node_uids: HashSet<u64> = HashSet::default();
    let mut elevation_node_uids: Vec<u64> = Vec::new();
    let mut elevation_seen: HashSet<u64> = HashSet::default();
    let mut referenced_prefab_tokens: HashSet<String> = HashSet::default();
    let mut referenced_sign_tokens: HashSet<String> = HashSet::default();
    let mut city_areas: HashMap<String, Vec<&CityArea>> = HashMap::default();
    let mut prefabs: Vec<Prefab> = Vec::new();
    let mut models: Vec<Model> = Vec::new();
    let mut prefabs_by_uid: HashMap<u64, &Prefab> = HashMap::default();
    let mut map_areas: Vec<MapArea> = Vec::new();
    let mut cutscenes: Vec<Cutscene> = Vec::new();
    let mut triggers: Vec<Trigger> = Vec::new();
    let mut signs: Vec<Sign> = Vec::new();
    let mut ferry_items: HashMap<String, &FerryItem> = HashMap::default();
    let mut poiful_items: Vec<&Item> = Vec::new();
    let mut trajectories: Vec<TrajectoryItem> = Vec::new();

    for &(_, item) in &items_by_uid {
        match item {
            Item::City(c) => {
                city_areas.entry(c.token.clone()).or_default().push(c);
            }
            Item::Road(r) => {
                check_reference(
                    &[&r.road_look_token],
                    |token| def_data.road_looks.contains_key(*token),
                    "roadLookToken",
                    r.uid.0,
                );
                check_reference(
                    &[r.start_node_uid.0],
                    is_known_node,
                    "startNodeUid",
                    r.uid.0,
                );
                check_reference(&[r.end_node_uid.0], is_known_node, "endNodeUid", r.uid.0);
                referenced_node_uids.insert(r.start_node_uid.0);
                referenced_node_uids.insert(r.end_node_uid.0);
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    r.start_node_uid.0,
                );
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    r.end_node_uid.0,
                );
            }
            Item::Prefab(p) => {
                check_reference(
                    &[&p.token],
                    |token| def_data.prefabs.contains_key(*token),
                    "prefab token",
                    p.uid.0,
                );
                if !def_data.prefabs.contains_key(&p.token) {
                    // No prefabDescription exists for this token anywhere in
                    // the loaded archives; the generator cannot render it and
                    // the reference extraction omits such items.
                    continue;
                }
                let uids: Vec<u64> = p.node_uids.iter().map(|u| u.0).collect();
                check_reference(&uids, is_known_node, "nodeUids", p.uid.0);
                referenced_prefab_tokens.insert(p.token.clone());
                for uid in &uids {
                    referenced_node_uids.insert(*uid);
                    add_ref(&mut elevation_node_uids, &mut elevation_seen, *uid);
                }
                prefabs.push(p.clone());
                prefabs_by_uid.insert(p.uid.0, p);
                poiful_items.push(item);
            }
            Item::MapArea(a) => {
                let uids: Vec<u64> = a.node_uids.iter().map(|u| u.0).collect();
                check_reference(&uids, is_known_node, "nodeUids", a.uid.0);
                for uid in &uids {
                    referenced_node_uids.insert(*uid);
                    add_ref(&mut elevation_node_uids, &mut elevation_seen, *uid);
                }
                map_areas.push(a.clone());
            }
            Item::MapOverlay(o) => {
                check_reference(&[o.node_uid.0], is_known_node, "nodeUid", o.uid.0);
                referenced_node_uids.insert(o.node_uid.0);
                poiful_items.push(item);
            }
            Item::Ferry(f) => {
                check_reference(&[f.node_uid.0], is_known_node, "nodeUid", f.uid.0);
                check_reference(
                    &[&f.token],
                    |token| def_data.ferries.contains_key(*token),
                    "ferry token",
                    f.uid.0,
                );
                if def_data.ferries.contains_key(&f.token) {
                    referenced_node_uids.insert(f.node_uid.0);
                    ferry_items.insert(f.token.clone(), f);
                    poiful_items.push(item);
                }
            }
            Item::Company(c) => {
                check_reference(&[c.node_uid.0], is_known_node, "nodeUid", c.uid.0);
                check_reference(
                    &[&c.token],
                    |token| icons.contains_key(*token),
                    "company token",
                    c.uid.0,
                );
                check_reference(
                    &[&c.city_token],
                    |token| def_data.cities.contains_key(*token),
                    "city token",
                    c.uid.0,
                );
                referenced_node_uids.insert(c.node_uid.0);
                poiful_items.push(item);
            }
            Item::Cutscene(c) => {
                check_reference(&[c.node_uid.0], is_known_node, "nodeUid", c.uid.0);
                referenced_node_uids.insert(c.node_uid.0);
                poiful_items.push(item);
                cutscenes.push(c.clone());
            }
            Item::Trigger(t) => {
                let uids: Vec<u64> = t.node_uids.iter().map(|u| u.0).collect();
                check_reference(&uids, is_known_node, "nodeUids", t.uid.0);
                for uid in &uids {
                    referenced_node_uids.insert(*uid);
                }
                poiful_items.push(item);
                triggers.push(t.clone());
            }
            Item::Sign(s) => {
                check_reference(&[s.node_uid.0], is_known_node, "nodeUid", s.uid.0);
                check_reference(
                    &[&s.token],
                    |token| def_data.signs.contains_key(*token),
                    "sign token",
                    s.uid.0,
                );
                referenced_sign_tokens.insert(s.token.clone());
                referenced_node_uids.insert(s.node_uid.0);
                signs.push(s.clone());
            }
            Item::Model(m) => {
                if !def_data.models.contains_key(&m.token) {
                    if def_data.vegetation.contains(&m.token) {
                        add_ref(&mut elevation_node_uids, &mut elevation_seen, m.node_uid.0);
                    }
                    continue;
                }
                check_reference(&[m.node_uid.0], is_known_node, "startNodeUid", m.uid.0);
                referenced_node_uids.insert(m.node_uid.0);
                models.push(m.clone());
            }
            Item::Terrain(t) => {
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    t.start_node_uid.0,
                );
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    t.end_node_uid.0,
                );
            }
            Item::Building(b) => {
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    b.start_node_uid.0,
                );
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    b.end_node_uid.0,
                );
            }
            Item::Curve(c) => {
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    c.start_node_uid.0,
                );
                add_ref(
                    &mut elevation_node_uids,
                    &mut elevation_seen,
                    c.end_node_uid.0,
                );
            }
            Item::TrajectoryItem(t) => {
                let uids: Vec<u64> = t.node_uids.iter().map(|u| u.0).collect();
                check_reference(&uids, is_known_node, "nodeUids", t.uid.0);
                for uid in &uids {
                    referenced_node_uids.insert(*uid);
                }
                trajectories.push(t.clone());
            }
        }
    }
    eprintln!("checked {} items", items_by_uid.len());

    eprintln!(
        "scanning {} items for points of interest...",
        poiful_items.len()
    );
    let mut pois: Vec<Poi> = Vec::new();
    let mut companies: Vec<CompanyItem> = Vec::new();
    let mut no_poi_companies: Vec<(String, u64, u64)> = Vec::new();
    let mut fallback_poi_companies: Vec<(String, u64, u64)> = Vec::new();

    for item in &poiful_items {
        match item {
            Item::Prefab(p) => {
                let Some(pd) = def_data.prefabs.get(&p.token) else {
                    continue;
                };
                let prefab_meta = Poi {
                    prefab_uid: Some(p.uid),
                    prefab_path: Some(pd.path.clone()),
                    sector_x: p.sector_x,
                    sector_y: p.sector_y,
                    x: 0.0,
                    y: 0.0,
                    r#type: String::new(),
                    icon: None,
                    dlc_guard: None,
                    item_node_uids: None,
                    from_item_type: None,
                    label: None,
                    node_uid: None,
                };
                for sp in &pd.prefab.spawn_points {
                    let (x, y) =
                        to_map_position((sp.x as f64, sp.y as f64), p, &pd.prefab, &nodes_by_uid);
                    match sp.r#type {
                        3 => pois.push(Poi {
                            prefab_uid: prefab_meta.prefab_uid,
                            prefab_path: prefab_meta.prefab_path.clone(),
                            sector_x: prefab_meta.sector_x,
                            sector_y: prefab_meta.sector_y,
                            x,
                            y,
                            r#type: "facility".into(),
                            icon: Some("gas_ico".into()),
                            ..Default::default()
                        }),
                        4 => pois.push(Poi {
                            prefab_uid: prefab_meta.prefab_uid,
                            prefab_path: prefab_meta.prefab_path.clone(),
                            sector_x: prefab_meta.sector_x,
                            sector_y: prefab_meta.sector_y,
                            x,
                            y,
                            r#type: "facility".into(),
                            icon: Some("service_ico".into()),
                            ..Default::default()
                        }),
                        6 => pois.push(Poi {
                            prefab_uid: prefab_meta.prefab_uid,
                            prefab_path: prefab_meta.prefab_path.clone(),
                            sector_x: prefab_meta.sector_x,
                            sector_y: prefab_meta.sector_y,
                            x,
                            y,
                            r#type: "facility".into(),
                            icon: Some("weigh_station_ico".into()),
                            ..Default::default()
                        }),
                        7 => pois.push(Poi {
                            prefab_uid: prefab_meta.prefab_uid,
                            prefab_path: prefab_meta.prefab_path.clone(),
                            sector_x: prefab_meta.sector_x,
                            sector_y: prefab_meta.sector_y,
                            x,
                            y,
                            r#type: "facility".into(),
                            icon: Some("dealer_ico".into()),
                            label: Some(to_dealer_label(&pd.path)),
                            ..Default::default()
                        }),
                        15 => pois.push(Poi {
                            prefab_uid: prefab_meta.prefab_uid,
                            prefab_path: prefab_meta.prefab_path.clone(),
                            sector_x: prefab_meta.sector_x,
                            sector_y: prefab_meta.sector_y,
                            x,
                            y,
                            r#type: "facility".into(),
                            icon: Some("garage_large_ico".into()),
                            ..Default::default()
                        }),
                        16 => pois.push(Poi {
                            prefab_uid: prefab_meta.prefab_uid,
                            prefab_path: prefab_meta.prefab_path.clone(),
                            sector_x: prefab_meta.sector_x,
                            sector_y: prefab_meta.sector_y,
                            x,
                            y,
                            r#type: "facility".into(),
                            icon: Some("recruitment_ico".into()),
                            ..Default::default()
                        }),
                        _ => {}
                    }
                }
                for tp in &pd.prefab.trigger_points {
                    let (x, y) =
                        to_map_position((tp.x as f64, tp.y as f64), p, &pd.prefab, &nodes_by_uid);
                    if tp.action == "hud_parking" {
                        pois.push(Poi {
                            prefab_uid: prefab_meta.prefab_uid,
                            prefab_path: prefab_meta.prefab_path.clone(),
                            sector_x: prefab_meta.sector_x,
                            sector_y: prefab_meta.sector_y,
                            x,
                            y,
                            r#type: "facility".into(),
                            icon: Some("parking_ico".into()),
                            dlc_guard: Some(p.dlc_guard),
                            item_node_uids: Some(p.node_uids.clone()),
                            from_item_type: Some("prefab".into()),
                            ..Default::default()
                        });
                    }
                }
            }
            Item::MapOverlay(o) => {
                let pos = Poi {
                    sector_x: o.sector_x,
                    sector_y: o.sector_y,
                    x: o.x,
                    y: o.y,
                    ..Default::default()
                };
                match o.overlay_type {
                    0 => {
                        if o.token.is_empty() {
                            continue;
                        } else if !icons.contains_key(&o.token) {
                            eprintln!("unknown road overlay token \"{}\". skipping.", o.token);
                            continue;
                        } else {
                            pois.push(Poi {
                                sector_x: pos.sector_x,
                                sector_y: pos.sector_y,
                                x: pos.x,
                                y: pos.y,
                                r#type: "road".into(),
                                icon: Some(o.token.clone()),
                                dlc_guard: Some(o.dlc_guard),
                                node_uid: Some(o.node_uid),
                                ..Default::default()
                            });
                        }
                    }
                    1 => {
                        pois.push(Poi {
                            sector_x: pos.sector_x,
                            sector_y: pos.sector_y,
                            x: pos.x,
                            y: pos.y,
                            r#type: "facility".into(),
                            icon: Some("parking_ico".into()),
                            dlc_guard: Some(o.dlc_guard),
                            item_node_uids: Some(vec![o.node_uid]),
                            from_item_type: Some("mapOverlay".into()),
                            ..Default::default()
                        });
                    }
                    4 => {
                        let label = l10n
                            .get(&format!("landmark_{}", o.token))
                            .cloned()
                            .unwrap_or_default();
                        pois.push(Poi {
                            sector_x: pos.sector_x,
                            sector_y: pos.sector_y,
                            x: pos.x,
                            y: pos.y,
                            r#type: "landmark".into(),
                            icon: Some("photo_sight_captured".into()),
                            dlc_guard: Some(o.dlc_guard),
                            node_uid: Some(o.node_uid),
                            label: Some(label),
                            ..Default::default()
                        });
                    }
                    _ => {}
                }
            }
            Item::Company(c) => {
                let Some(prefab_item) = prefabs_by_uid.get(&c.prefab_uid.0) else {
                    eprintln!(
                        "unknown prefab uid {:x} for company {} 0x{:x}",
                        c.prefab_uid.0, c.token, c.uid.0
                    );
                    continue;
                };
                if !icons.contains_key(&c.token) {
                    no_poi_companies.push((c.token.clone(), c.uid.0, c.node_uid.0));
                    continue;
                }
                let Some(pd) = def_data.prefabs.get(&prefab_item.token) else {
                    continue;
                };
                let company_spawn_pos = pd.prefab.spawn_points.iter().find(|p| p.r#type == 13);
                let (x, y, sector_x, sector_y) = match company_spawn_pos {
                    Some(sp) => {
                        let (x, y) = to_map_position(
                            (sp.x as f64, sp.y as f64),
                            prefab_item,
                            &pd.prefab,
                            &nodes_by_uid,
                        );
                        (x, y, c.sector_x, c.sector_y)
                    }
                    None => {
                        fallback_poi_companies.push((c.token.clone(), c.uid.0, c.node_uid.0));
                        let Some(node) = nodes_by_uid.get(&c.node_uid.0) else {
                            continue;
                        };
                        (node.x, node.y, node.sector_x, node.sector_y)
                    }
                };
                let company_name = def_data
                    .companies
                    .get(&c.token)
                    .and_then(|v| v.get("name"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                if company_name.is_none() {
                    eprintln!("unknown company name for token {}", c.token);
                }
                pois.push(Poi {
                    sector_x,
                    sector_y,
                    x,
                    y,
                    r#type: "company".into(),
                    icon: Some(c.token.clone()),
                    label: Some(company_name.clone().unwrap_or_else(|| c.token.clone())),
                    ..Default::default()
                });
                let mut company_item = c.clone();
                company_item.x = x;
                company_item.y = y;
                companies.push(company_item);
            }
            Item::Ferry(f) => {
                let Some(node) = nodes_by_uid.get(&f.node_uid.0) else {
                    continue;
                };
                let Some(ferry) = def_data.ferries.get(&f.token) else {
                    continue;
                };
                let label = ferry
                    .get("nameLocalized")
                    .and_then(|v| v.as_str())
                    .map(|s| s.replace('@', ""))
                    .and_then(|k| l10n.get(&k).cloned())
                    .or_else(|| {
                        ferry
                            .get("name")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_default();
                pois.push(Poi {
                    sector_x: node.sector_x,
                    sector_y: node.sector_y,
                    x: node.x,
                    y: node.y,
                    r#type: if f.train {
                        "train".into()
                    } else {
                        "ferry".into()
                    },
                    icon: Some(if f.train {
                        "train_ico".into()
                    } else {
                        "port_overlay".into()
                    }),
                    label: Some(label),
                    ..Default::default()
                });
            }
            Item::Cutscene(c) => {
                if (c.flags & 0x0000_00ff) != 0 {
                    continue;
                }
                let label_token = def_data.viewpoints.get(&c.uid.0);
                let label = label_token
                    .and_then(|t| l10n.get(t))
                    .cloned()
                    .unwrap_or_default();
                pois.push(Poi {
                    sector_x: c.sector_x,
                    sector_y: c.sector_y,
                    x: c.x,
                    y: c.y,
                    r#type: "viewpoint".into(),
                    icon: Some("viewpoint".into()),
                    label: Some(label),
                    ..Default::default()
                });
            }
            Item::Trigger(t) if t.actions.iter().any(|(key, _)| key == "hud_parking") => {
                pois.push(Poi {
                    sector_x: t.sector_x,
                    sector_y: t.sector_y,
                    x: t.x,
                    y: t.y,
                    r#type: "facility".into(),
                    icon: Some("parking_ico".into()),
                    dlc_guard: Some(t.dlc_guard),
                    item_node_uids: Some(t.node_uids.clone()),
                    from_item_type: Some("trigger".into()),
                    ..Default::default()
                });
            }
            _ => {}
        }
    }

    if !no_poi_companies.is_empty() {
        eprintln!(
            "{} companies with unknown tokens skipped",
            no_poi_companies.len()
        );
    }
    if !fallback_poi_companies.is_empty() {
        eprintln!(
            "{} companies with no company spawn points (used node position as fallback)",
            fallback_poi_companies.len()
        );
    }

    // Augment partial city info from defs with position info from sectors
    let mut cities: Vec<Value> = Vec::new();
    for (token, partial_city) in &def_data.cities {
        let Some(areas) = city_areas.get(token) else {
            eprintln!("{} has no matching CityArea items. ignoring.", token);
            continue;
        };
        let Some(non_hidden) = areas.iter().find(|a| !a.hidden) else {
            eprintln!("{} has no \"location\" CityArea item. ignoring.", token);
            continue;
        };
        let mut v = partial_city.clone();
        if let Some(obj) = v.as_object_mut() {
            obj.insert("token".into(), Value::String(token.clone()));
            obj.insert("x".into(), Value::from(non_hidden.x));
            obj.insert("y".into(), Value::from(non_hidden.y));
            obj.insert("areas".into(), Value::Array(vec_of(areas)));
        }
        cities.push(with_localized_name(v, l10n));
    }
    cities = sorted_by_token(cities);

    // Augment partial ferry info from defs with start/end position info
    let mut ferries: Vec<Value> = Vec::new();
    for (token, partial_ferry) in &def_data.ferries {
        let Some(ferry_item) = ferry_items.get(token) else {
            continue;
        };
        let Some(node) = nodes_by_uid.get(&ferry_item.node_uid.0) else {
            continue;
        };
        let (x, y) = (node.x, node.y);
        let mut connections: Vec<Value> = Vec::new();
        if let Some(conns) = partial_ferry.get("connections").and_then(|v| v.as_array()) {
            for partial_connection in conns {
                let Some(conn_token) = partial_connection.get("token").and_then(|v| v.as_str())
                else {
                    continue;
                };
                if !ferry_items.contains_key(conn_token) {
                    continue;
                }
                let (node_uid, cx, cy) = match ferry_items.get(conn_token) {
                    Some(other) => {
                        let other_node_uid = other.node_uid.0;
                        match nodes_by_uid.get(&other_node_uid) {
                            Some(n) => (other_node_uid, n.x, n.y),
                            None => (other_node_uid, 0.0, 0.0),
                        }
                    }
                    None => (0, 0.0, 0.0),
                };
                let ferry1 = def_data.ferries.get(conn_token);
                let name = ferry1
                    .and_then(|v| v.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let name_localized = ferry1.and_then(|v| v.get("nameLocalized")).cloned();
                let mut conn = partial_connection.clone();
                if let Some(obj) = conn.as_object_mut() {
                    obj.insert("name".into(), Value::String(name));
                    if let Some(nl) = name_localized {
                        obj.insert("nameLocalized".into(), nl);
                    }
                    obj.insert("nodeUid".into(), Value::String(format!("{:x}", node_uid)));
                    obj.insert("x".into(), Value::from(cx));
                    obj.insert("y".into(), Value::from(cy));
                }
                connections.push(conn);
            }
        }
        let mut v = partial_ferry.clone();
        if let Some(obj) = v.as_object_mut() {
            obj.insert("token".into(), Value::String(token.clone()));
            obj.insert(
                "uid".into(),
                Value::String(format!("{:x}", ferry_item.uid.0)),
            );
            obj.insert(
                "prefabUid".into(),
                Value::String(format!("{:x}", ferry_item.prefab_uid.0)),
            );
            obj.insert("train".into(), Value::from(ferry_item.train));
            obj.insert("connections".into(), Value::Array(connections));
            obj.insert(
                "nodeUid".into(),
                Value::String(format!("{:x}", ferry_item.node_uid.0)),
            );
            obj.insert("x".into(), Value::from(x));
            obj.insert("y".into(), Value::from(y));
        }
        ferries.push(with_localized_name(v, l10n));
    }
    ferries = sorted_by_token(ferries);

    // Flag roads as possibly having terrain splitting them.
    let sector_items: Vec<Vec<Item>> = sectors.into_values().map(|sector| sector.items).collect();
    let per_sector: Vec<(Vec<Road>, Vec<Divider>, usize)> = {
        sector_items
            .into_par_iter()
            .map(|items| {
                let mut sector_roads: Vec<Road> = Vec::new();
                let mut sector_terrains: Vec<Terrain> = Vec::new();
                let mut sector_dividers: Vec<Divider> = Vec::new();
                for item in items {
                    match item {
                        Item::Road(r) => sector_roads.push(r),
                        Item::Terrain(t) => sector_terrains.push(t),
                        Item::Building(b) => {
                            if b.scheme == "scheme20" {
                                sector_dividers.push(Divider::Building(b));
                            }
                        }
                        Item::Curve(c)
                            if c.subcurves.iter().all(|sc| sc.model != "0i03a")
                                && c.subcurves.iter().all(|sc| sc.model != "0i03b") =>
                        {
                            sector_dividers.push(Divider::Curve(c));
                        }
                        _ => {}
                    }
                }

                let mut sector_roads_out: Vec<Road> = Vec::with_capacity(sector_roads.len());
                let mut sector_split_count = 0usize;

                if !sector_roads.is_empty() {
                    let divider_count = sector_terrains.len() + sector_dividers.len();
                    let grid = if divider_count > 0 {
                        let mut g = SegmentGrid::with_capacity(divider_count);
                        for t in &sector_terrains {
                            if let (Some(ts), Some(te)) = (
                                nodes_by_uid.get(&t.start_node_uid.0),
                                nodes_by_uid.get(&t.end_node_uid.0),
                            ) {
                                g.insert(ts.x, ts.y, te.x, te.y);
                            }
                        }
                        for d in &sector_dividers {
                            let (su, eu) = match d {
                                Divider::Building(b) => (b.start_node_uid.0, b.end_node_uid.0),
                                Divider::Curve(c) => (c.start_node_uid.0, c.end_node_uid.0),
                            };
                            if let (Some(ds), Some(de)) =
                                (nodes_by_uid.get(&su), nodes_by_uid.get(&eu))
                            {
                                g.insert(ds.x, ds.y, de.x, de.y);
                            }
                        }
                        Some(g)
                    } else {
                        None
                    };

                    for mut r in sector_roads {
                        let (Some(r_start), Some(r_end)) = (
                            nodes_by_uid.get(&r.start_node_uid.0),
                            nodes_by_uid.get(&r.end_node_uid.0),
                        ) else {
                            continue;
                        };
                        let divided = grid
                            .as_ref()
                            .is_some_and(|g| g.matches(r_start.x, r_start.y, r_end.x, r_end.y));
                        if divided {
                            r.maybe_divided = Some(true);
                            sector_split_count += 1;
                        }
                        sector_roads_out.push(r);
                    }
                }

                (sector_roads_out, sector_dividers, sector_split_count)
            })
            .collect()
    };

    let mut split_count = 0usize;
    let mut roads: Vec<Road> = Vec::new();
    let mut dividers: Vec<Divider> = Vec::new();
    for (sector_roads, sector_dividers, sector_splits) in per_sector {
        split_count += sector_splits;
        roads.extend(sector_roads);
        for d in sector_dividers {
            let (su, eu) = match &d {
                Divider::Building(b) => (b.start_node_uid.0, b.end_node_uid.0),
                Divider::Curve(c) => (c.start_node_uid.0, c.end_node_uid.0),
            };
            referenced_node_uids.insert(su);
            referenced_node_uids.insert(eu);
            dividers.push(d);
        }
    }
    eprintln!(
        "{} roads possibly split by terrains, buildings, or curves",
        split_count
    );

    // Augment mileage targets from defs with position info from sectors.
    let mut patch_targets: Vec<(String, u64)> = Vec::new();
    for (token, target) in &def_data.mileage_targets {
        let has_xy = target
            .get("x")
            .and_then(|v| v.as_f64())
            .map(|x| x != 0.0)
            .unwrap_or(false)
            && target
                .get("y")
                .and_then(|v| v.as_f64())
                .map(|y| y != 0.0)
                .unwrap_or(false);
        let node_uid = target.get("nodeUid").and_then(|v| v.as_str());
        if has_xy || node_uid.is_none() {
            continue;
        }
        let Some(uid) = node_uid.and_then(|s| u64::from_str_radix(s, 16).ok()) else {
            continue;
        };
        if nodes_by_uid.contains(&uid) {
            patch_targets.push((token.clone(), uid));
            eprintln!("node {:x} found for mileage target {}", uid, token);
        }
    }
    for (token, uid) in patch_targets {
        let Some(node) = nodes_by_uid.get(&uid) else {
            continue;
        };
        let x = (node.x * 100.0).round() / 100.0;
        let y = (node.y * 100.0).round() / 100.0;
        if let Some(mt) = def_data
            .mileage_targets
            .get_mut(&token)
            .and_then(|v| v.as_object_mut())
        {
            mt.remove("nodeUid");
            mt.insert("x".into(), serde_json::json!(x));
            mt.insert("y".into(), serde_json::json!(y));
        }
    }

    eprintln!("{} elevation nodes", elevation_node_uids.len());
    roads.sort_by_key(|r| r.uid.0);
    prefabs.sort_by_key(|p| p.uid.0);
    models.sort_by_key(|m| m.uid.0);
    signs.sort_by_key(|s| s.uid.0);
    triggers.sort_by_key(|t| t.uid.0);
    map_areas.sort_by_key(|a| a.uid.0);
    cutscenes.sort_by_key(|c| c.uid.0);
    dividers.sort_by_key(|d| match d {
        Divider::Building(b) => b.uid.0,
        Divider::Curve(c) => c.uid.0,
    });
    trajectories.sort_by_key(|t| t.uid.0);
    let elevation: Vec<[i32; 3]> = elevation_node_uids
        .iter()
        .filter_map(|uid| nodes_by_uid.get(uid))
        .map(|n| [n.x.round() as i32, n.y.round() as i32, n.z.round() as i32])
        .collect();
    let mut nodes = nodes_by_uid.nodes;
    nodes.retain(|node| referenced_node_uids.contains(&node.uid.0));
    nodes.shrink_to_fit();
    nodes.sort_unstable_by_key(|node| node.uid.0);

    def_data
        .prefabs
        .retain(|token, _| referenced_prefab_tokens.contains(token));
    def_data
        .signs
        .retain(|token, _| referenced_sign_tokens.contains(token));
    let (mut defs, prefab_descriptions, model_descriptions) = to_def_data(def_data, l10n);
    defs.insert("cities".into(), cities);

    MapFilesResult {
        defs,
        prefab_descriptions,
        model_descriptions,
        nodes,
        roads,
        prefabs,
        models,
        signs,
        triggers,
        map_areas,
        companies,
        cutscenes,
        dividers,
        pois,
        elevation,
        trajectories,
        ferries,
        ..Default::default()
    }
}

fn sorted_by_token(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by(|a, b| {
        let ka = a.get("token").and_then(|t| t.as_str()).unwrap_or("");
        let kb = b.get("token").and_then(|t| t.as_str()).unwrap_or("");
        ka.cmp(kb)
    });
    v
}

impl Default for Poi {
    fn default() -> Self {
        Poi {
            prefab_uid: None,
            prefab_path: None,
            sector_x: 0,
            sector_y: 0,
            x: 0.0,
            y: 0.0,
            r#type: String::new(),
            icon: None,
            dlc_guard: None,
            item_node_uids: None,
            from_item_type: None,
            label: None,
            node_uid: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_icons, parse_map_files, parse_sectors, sort_by_uid_keep_last, SegmentGrid,
        SPLIT_THRESHOLD,
    };
    use crate::archive::{CombinedEntries, DirectoryEntry, Entries, FileEntry};
    use crate::details::DetailBody;
    use crate::ffi::city64;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct CountedFile {
        data: Vec<u8>,
        reads: AtomicUsize,
    }

    impl FileEntry for CountedFile {
        fn read(&self) -> Result<Vec<u8>, String> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            Ok(self.data.clone())
        }
    }

    fn layer(
        directory: &str,
        files: &[(&str, Vec<u8>)],
    ) -> (CombinedEntries, Vec<Arc<CountedFile>>) {
        let mut entries = Entries::new(0);
        let hash = city64(directory, 0);
        entries.directories.insert(
            hash,
            DirectoryEntry {
                hash,
                files: files.iter().map(|(name, _)| name.to_string()).collect(),
                subdirectories: vec![],
            },
        );
        let mut counted_files = Vec::new();
        for (name, data) in files {
            let file = Arc::new(CountedFile {
                data: data.clone(),
                reads: AtomicUsize::new(0),
            });
            entries
                .files
                .insert(city64(&format!("{directory}/{name}"), 0), file.clone());
            counted_files.push(file);
        }
        (CombinedEntries::new(vec![Arc::new(entries)]), counted_files)
    }

    fn sector_with_bus_stop(uid: u64) -> Vec<u8> {
        let mut data = 907u32.to_le_bytes().to_vec();
        data.extend([0; 12]); // gameId, padding
        data.extend(1u32.to_le_bytes()); // item count
        data.extend(37u32.to_le_bytes());
        data.extend(uid.to_le_bytes());
        data.extend([0; 45]); // bounds, flags, view distance
        data.extend([0; 24]); // bus stop
        data.extend([0; 8]); // node count, visible area count
        data
    }

    #[test]
    fn mod_sectors_replace_earlier_layers_without_reading_them() {
        let (game, game_files) = layer(
            "map/europe",
            &[
                ("sec+0001+0001.base", sector_with_bus_stop(1)),
                ("sec+0002-0002.base", sector_with_bus_stop(2)),
                ("sec+0003+0003.base", sector_with_bus_stop(3)),
            ],
        );
        let (first_mod, first_mod_files) = layer(
            "map/europe",
            &[("sec+0001+0001.base", sector_with_bus_stop(10))],
        );
        let (second_mod, _) = layer(
            "map/europe",
            &[
                ("sec+0001+0001.aux", sector_with_bus_stop(100)),
                ("sec+0002-0002.base", b"broken".to_vec()),
            ],
        );

        let sectors = parse_sectors(&[game, first_mod, second_mod], "europe");

        let stops: Vec<(&str, u64, i32, i32)> = sectors
            .iter()
            .flat_map(|(key, sector)| sector.detail.iter().map(move |record| (key, record)))
            .map(|(key, record)| {
                assert!(matches!(record.body, DetailBody::BusStop(_)));
                (key.as_str(), record.uid.0, record.sector_x, record.sector_y)
            })
            .collect();
        assert_eq!(
            stops,
            [
                ("sec+0001+0001", 100, 1, 1),
                ("sec+0002-0002", 2, 2, -2),
                ("sec+0003+0003", 3, 3, 3),
            ]
        );
        assert_eq!(game_files[0].reads.load(Ordering::Relaxed), 0);
        assert_eq!(first_mod_files[0].reads.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn mod_icon_that_cannot_be_decoded_keeps_the_earlier_one() {
        let material = |texture: &str| {
            format!("effect : \"ui.rfx\" {{\n texture : \"texture\" {{\n source : \"{texture}\"\n }}\n}}\n")
                .into_bytes()
        };
        let texture = |blue: u8| {
            let mut dds = vec![0u8; 128];
            dds[..4].copy_from_slice(b"DDS ");
            dds[4..8].copy_from_slice(&124u32.to_le_bytes());
            dds[12..16].copy_from_slice(&1u32.to_le_bytes());
            dds[16..20].copy_from_slice(&1u32.to_le_bytes());
            dds[80..84].copy_from_slice(&0x41u32.to_le_bytes());
            dds.extend([blue, 0, 0, 255]);
            dds
        };
        let directory = "material/ui/company/small";
        let (game, game_files) = layer(
            directory,
            &[
                ("kept.mat", material("kept.tobj")),
                ("kept.tobj", texture(1)),
                ("replaced.mat", material("replaced.tobj")),
                ("replaced.tobj", texture(2)),
            ],
        );
        let (mod_layer, _) = layer(
            directory,
            &[
                ("kept.mat", material("kept.tobj")),
                ("kept.tobj", b"broken".to_vec()),
                ("replaced.mat", material("replaced.tobj")),
                ("replaced.tobj", texture(3)),
            ],
        );
        let game_only = parse_icons(std::slice::from_ref(&game));
        let mod_only = parse_icons(std::slice::from_ref(&mod_layer));
        assert_eq!((game_only.len(), mod_only.len()), (2, 1));
        let reads_before = game_files[3].reads.load(Ordering::Relaxed);

        let icons = parse_icons(&[game, mod_layer]);

        assert_eq!(icons["kept"], game_only["kept"]);
        assert_eq!(icons["replaced"], mod_only["replaced"]);
        assert_ne!(icons["replaced"], game_only["replaced"]);
        assert_eq!(game_files[3].reads.load(Ordering::Relaxed), reads_before);
    }

    #[test]
    fn mod_with_its_own_map_is_read_only_when_requested() {
        let directory =
            std::env::temp_dir().join(format!("scs-parser-map-choice-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let archive = |name: &str, map: &str, uid: u64| {
            let path = directory.join(name);
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.add_directory(format!("map/{map}"), options).unwrap();
            zip.start_file(format!("map/{map}/sec+0001+0001.base"), options)
                .unwrap();
            zip.write_all(&sector_with_bus_stop(uid)).unwrap();
            zip.finish().unwrap();
            path
        };
        let game = [archive("game.scs", "europe", 1)];
        let mods = [archive("mod.scs", "island", 2)];
        let read = |requested: Option<&str>| {
            parse_map_files(&game, &mods, requested, false, false).map(|result| {
                let uids: Vec<u64> = result.detail["busStops"].iter().map(|r| r.uid.0).collect();
                (result.map_name, uids)
            })
        };

        assert_eq!(read(None), Ok(("europe".to_string(), vec![1])));
        assert_eq!(read(Some("island")), Ok(("island".to_string(), vec![2])));
        assert_eq!(
            read(Some("missing")),
            Err("no map named \"missing\". Maps found: europe, island".to_string())
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn icon_is_read_from_the_dds_file_its_tobj_names() {
        let directory = "material/ui/company/small";
        let tobj = |name: &str| {
            let path = format!("/{directory}/{name}");
            let mut data = vec![0x01, 0x0a, 0xb1, 0x70];
            data.resize(40, 0);
            data.extend((path.len() as u64).to_le_bytes());
            data.extend(path.as_bytes());
            data
        };
        let texture = |pixel_flags: u32, pixel: &[u8]| {
            let mut dds = vec![0u8; 128];
            dds[..4].copy_from_slice(b"DDS ");
            dds[4..8].copy_from_slice(&124u32.to_le_bytes());
            dds[8..12].copy_from_slice(&0x1007u32.to_le_bytes());
            dds[12..16].copy_from_slice(&3u32.to_le_bytes());
            dds[16..20].copy_from_slice(&6u32.to_le_bytes());
            dds[80..84].copy_from_slice(&pixel_flags.to_le_bytes());
            dds[88..92].copy_from_slice(&(pixel.len() as u32 * 8).to_le_bytes());
            for blue in 0..18 {
                dds.push(blue);
                dds.extend(&pixel[1..]);
            }
            dds
        };
        let material = |name: &str| {
            format!("effect : \"ui.rfx\" {{\n texture : \"texture\" {{\n source : \"{name}.tobj\"\n }}\n}}\n")
                .into_bytes()
        };
        let (mod_layer, _) = layer(
            directory,
            &[
                ("alpha.mat", material("alpha")),
                ("alpha.tobj", tobj("shared_name.dds")),
                ("shared_name.dds", texture(0x41, &[0, 20, 30, 40])),
                ("opaque.mat", material("opaque")),
                ("opaque.tobj", tobj("opaque.dds")),
                ("opaque.dds", texture(0x40, &[0, 20, 30])),
                ("dangling.mat", material("dangling")),
                ("dangling.tobj", tobj("missing.dds")),
            ],
        );

        let icons = parse_icons(&[mod_layer]);

        let pixels = |name: &str| {
            let mut reader = png::Decoder::new(std::io::Cursor::new(&icons[name]))
                .read_info()
                .unwrap();
            let mut pixels = vec![0; 6 * 3 * 4];
            let info = reader.next_frame(&mut pixels).unwrap();
            assert_eq!((info.width, info.height), (6, 3));
            pixels
        };
        let expected =
            |alpha: u8| -> Vec<u8> { (0..18).flat_map(|blue| [30, 20, blue, alpha]).collect() };
        assert_eq!(pixels("alpha"), expected(40));
        assert_eq!(pixels("opaque"), expected(255));
        assert_eq!(icons.len(), 2);
    }

    fn naive_matches(segments: &[[f64; 4]], r: [f64; 4]) -> bool {
        let dist_sq_sqrt = |ax: f64, ay: f64, bx: f64, by: f64| {
            let dx = bx - ax;
            let dy = by - ay;
            (dx * dx + dy * dy).sqrt()
        };
        segments.iter().any(|&[tx0, ty0, tx1, ty1]| {
            (dist_sq_sqrt(r[0], r[1], tx0, ty0) < SPLIT_THRESHOLD
                && dist_sq_sqrt(r[2], r[3], tx1, ty1) < SPLIT_THRESHOLD)
                || (dist_sq_sqrt(r[0], r[1], tx1, ty1) < SPLIT_THRESHOLD
                    && dist_sq_sqrt(r[2], r[3], tx0, ty0) < SPLIT_THRESHOLD)
        })
    }

    #[test]
    fn segment_grid_matches_naive_on_boundaries_and_random_segments() {
        let mut segments = vec![
            // Cell boundary crossings at -2.0, 0.0, 2.0, 4.0
            [0.0, 0.0, 10.0, 0.0],
            [-2.0, -2.0, 2.0, 2.0],
            [1.999_999, 1.999_999, 5.0, 5.0],
            [f64::NAN, 0.0, 1.0, 1.0],
        ];
        // Clustered vertical highway + scattered segments.
        let mut state = 0x1234_5678_9abc_def0u64;
        let next_u64 = |s: &mut u64| -> u64 {
            *s ^= *s << 13;
            *s ^= *s >> 7;
            *s ^= *s << 17;
            *s
        };
        let next_f64 = |s: &mut u64| -> f64 { ((next_u64(s) as i64 % 2000) as f64) / 256.0 };
        for _ in 0..300 {
            let ax = next_f64(&mut state);
            let ay = next_f64(&mut state);
            let bx = ax + next_f64(&mut state);
            let by = ay + next_f64(&mut state);
            segments.push([ax, ay, bx, by]);
        }

        let mut grid = SegmentGrid::with_capacity(segments.len());
        for &[ax, ay, bx, by] in &segments {
            grid.insert(ax, ay, bx, by);
        }

        let boundary_queries = [
            // Exact threshold (distance == 2.0 -> false)
            [2.0, 0.0, 10.0, 0.0],
            // 1 ULP below 2.0 -> true
            [f64::from_bits(2.0_f64.to_bits() - 1), 0.0, 10.0, 0.0],
            // Reversed endpoints across negative cell boundary
            [2.0 + 1.5, 2.0, -2.0 - 1.5, -2.0],
            // Crosses cell boundary near (1.999999, 1.999999)
            [3.999_998, 1.999_999, 5.0, 6.999_999],
            // Non-finite query
            [f64::NAN, 0.0, 10.0, 0.0],
            [0.0, f64::INFINITY, 10.0, 0.0],
        ];
        for r in boundary_queries {
            assert_eq!(
                grid.matches(r[0], r[1], r[2], r[3]),
                naive_matches(&segments, r),
                "boundary query={r:?}"
            );
        }

        // Largest f64 below 4.0 has sqrt strictly below 2.0, so `d2 < 4.0` is exact.
        let d2_minus_1_ulp = f64::from_bits(4.0_f64.to_bits() - 1);
        assert!(d2_minus_1_ulp < 4.0 && d2_minus_1_ulp.sqrt() < 2.0);
        let dx = std::f64::consts::SQRT_2;
        let dy = f64::from_bits(dx.to_bits() - 1);
        let r = [dx, dy, 10.0, 0.0];
        assert_eq!(
            grid.matches(r[0], r[1], r[2], r[3]),
            naive_matches(&segments, r)
        );

        let mut hits = 0usize;
        for _ in 0..2_000 {
            let pick = next_u64(&mut state);
            let base = segments[(pick as usize) % segments.len()];
            let j0 = (next_f64(&mut state) * 0.5).clamp(-2.5, 2.5);
            let j1 = (next_f64(&mut state) * 0.5).clamp(-2.5, 2.5);
            let j2 = (next_f64(&mut state) * 0.5).clamp(-2.5, 2.5);
            let j3 = (next_f64(&mut state) * 0.5).clamp(-2.5, 2.5);
            let r = if pick & 1 == 0 {
                [base[0] + j0, base[1] + j1, base[2] + j2, base[3] + j3]
            } else {
                [base[2] + j0, base[3] + j1, base[0] + j2, base[1] + j3]
            };
            let actual = grid.matches(r[0], r[1], r[2], r[3]);
            let expected = naive_matches(&segments, r);
            assert_eq!(actual, expected, "query={r:?}");
            if actual {
                hits += 1;
            }
        }
        assert!(hits > 100, "expected meaningful hit coverage, got {hits}");
    }

    #[test]
    fn last_entry_of_a_repeated_uid_is_kept() {
        let mut entries = vec![(7, "a"), (3, "b"), (7, "c"), (9, "d"), (7, "e")];
        sort_by_uid_keep_last(&mut entries, |(uid, _)| *uid);
        assert_eq!(entries, [(3, "b"), (7, "e"), (9, "d")]);
    }
}
