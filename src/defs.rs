use crate::archive::{CombinedEntries, FileEntry};
use crate::formats::pmg::{parse_model_pmg, ModelDescription, PMG_HEADER_SIZE};
use crate::formats::ppd::{parse_prefab_ppd, PrefabDescription};
use crate::sii::{parse_sii_to_json, snake_to_camel};
use rayon::prelude::*;
use serde::ser::SerializeStruct;
use serde::Serialize;
use serde_json::{Map, Number, Value};
// Deterministic hashers - see archive.rs.
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct PrefabDescriptionPlus {
    pub path: String,
    pub prefab: PrefabDescription,
}

impl Serialize for PrefabDescriptionPlus {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("PrefabDescription", 8)?;
        st.serialize_field("path", &self.path)?;
        st.serialize_field("nodes", &self.prefab.nodes)?;
        st.serialize_field("spawnPoints", &self.prefab.spawn_points)?;
        st.serialize_field("mapPoints", &self.prefab.map_points)?;
        st.serialize_field("triggerPoints", &self.prefab.trigger_points)?;
        st.serialize_field("navCurves", &self.prefab.nav_curves)?;
        st.serialize_field("navNodes", &self.prefab.nav_nodes)?;
        st.serialize_field("semaphores", &self.prefab.semaphores)?;
        st.end()
    }
}

#[derive(Debug, Clone)]
pub struct ModelDescriptionPlus {
    pub path: String,
    pub model: ModelDescription,
}

impl Serialize for ModelDescriptionPlus {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("ModelDescription", 5)?;
        st.serialize_field("path", &self.path)?;
        st.serialize_field("center", &self.model.center)?;
        st.serialize_field("start", &self.model.start)?;
        st.serialize_field("end", &self.model.end)?;
        st.serialize_field("height", &self.model.height)?;
        st.end()
    }
}

#[derive(Default)]
pub struct DefData {
    pub cities: HashMap<String, Value>,
    pub countries: HashMap<String, Value>,
    pub companies: HashMap<String, Value>,
    pub ferries: HashMap<String, Value>,
    pub prefabs: HashMap<String, PrefabDescriptionPlus>,
    pub road_looks: HashMap<String, Value>,
    /// `traffic_lane.*` defs (class, speed, vehicle mask), as written in the game files.
    pub traffic_lanes: HashMap<String, Value>,
    /// `semaphore_profile.*` defs (signal type and model per semaphore id), as
    /// written in the game files.
    pub semaphore_profiles: HashMap<String, Value>,
    pub signs: HashMap<String, Value>,
    pub models: HashMap<String, ModelDescriptionPlus>,
    pub vegetation: HashSet<String>,
    pub viewpoints: HashMap<u64, String>,
    pub achievements: HashMap<String, Value>,
    pub routes: HashMap<String, Value>,
    pub mileage_targets: HashMap<String, Value>,
}

fn as_str(v: Option<&Value>) -> String {
    v.and_then(|v| v.as_str()).unwrap_or_default().to_string()
}

fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn numval(f: f64) -> Value {
    Number::from_f64(f)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn u32v(v: Option<&Value>) -> u32 {
    match v {
        Some(Value::Number(n)) => n.as_u64().map(|n| n as u32).unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn str_array(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|e| e.as_str().map(|s| s.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn str_array_value(v: &[String]) -> Value {
    Value::Array(v.iter().map(|s| Value::String(s.clone())).collect())
}

fn str_obj(v: &[String]) -> Value {
    str_array_value(v)
}

// `laneOffsetsLeft`/`laneOffsetsRight` are arrays of [offset, ...] tuples in
// the TS schema. The sii parser may produce flat numbers or tuples; in either
// case, the first element of each tuple is what we want.
fn lane_offset_firsts(v: Option<&Value>) -> Vec<f64> {
    let mut out = Vec::new();
    if let Some(Value::Array(arr)) = v {
        for e in arr {
            if let Some(tuple) = e.as_array() {
                out.push(num(tuple.first()));
            } else {
                out.push(num(Some(e)));
            }
        }
    }
    out
}

fn read_sii(entries: &CombinedEntries, path: &str) -> Option<Value> {
    let raw = entries.get_file(path)?.read().ok()?;
    parse_sii_to_json(path, &raw)
}

fn is_sii_file(name: &str) -> bool {
    name.ends_with(".sui") || name.ends_with(".sii")
}

/// Results keep the order of `names`, because the last file wins when two define one token.
fn parse_in_parallel<T: Send>(
    names: &[String],
    parse: impl Fn(&str) -> Option<T> + Sync,
) -> Vec<T> {
    names.par_iter().filter_map(|name| parse(name)).collect()
}

/// Paths of the files in `def/<kind>/` and of the `def/<kind>.*` files. The latter usually only
/// include the former, but can also define units themselves.
fn unit_file_paths(entries: &CombinedEntries, kind: &str) -> Vec<String> {
    let files_in = |path: &str| {
        entries
            .get_directory(path)
            .map(|directory| directory.files)
            .unwrap_or_default()
    };
    let list_prefix = format!("{kind}.");
    let lists = files_in("def")
        .into_iter()
        .filter(|name| name.starts_with(&list_prefix))
        .map(|name| format!("def/{name}"));
    let directory = format!("def/{kind}");
    let files = files_in(&directory)
        .into_iter()
        .map(|name| format!("{directory}/{name}"));
    lists
        .chain(files)
        .filter(|path| is_sii_file(path))
        .collect()
}

fn parse_units(
    entries: &CombinedEntries,
    paths: &[String],
    unit_class: &str,
    parse: impl Fn(&str, &Value) -> (String, Value) + Sync,
) -> HashMap<String, Value> {
    let units_by_file = parse_in_parallel(paths, |path| {
        let json = read_sii(entries, path)?;
        let units = json.get(unit_class)?.as_object()?;
        Some(
            units
                .iter()
                .map(|(name, unit)| parse(name, unit))
                .collect::<Vec<_>>(),
        )
    });
    units_by_file.into_iter().flatten().collect()
}

enum WorldDefs {
    Prefabs(HashMap<String, PrefabDescriptionPlus>),
    Models(HashMap<String, ModelDescriptionPlus>, HashSet<String>),
    Signs(HashMap<String, Value>),
    RoadLooks(HashMap<String, Value>),
    TrafficLanes(HashMap<String, Value>),
    SemaphoreProfiles(HashMap<String, Value>),
}

pub fn parse_def_files(entries: &CombinedEntries, application: &str) -> DefData {
    let mut def_data = DefData::default();

    // cities
    let mut city_paths = unit_file_paths(entries, "city");
    city_paths.retain(|path| {
        ![
            "_car.",
            "_bus.",
            "_trailer.",
            "_truck.",
            "_police.",
            "_templates.",
        ]
        .iter()
        .any(|suffix| path.contains(suffix))
    });
    def_data.cities = parse_units(entries, &city_paths, "cityData", process_city);

    // companies
    def_data.companies = parse_units(
        entries,
        &unit_file_paths(entries, "company"),
        "companyPermanent",
        |name, company| process_company(name, company, entries),
    );
    if let Some(company_dir) = entries.get_directory("def/company") {
        // dealers: subdirectories without a company def get defaults
        for token in &company_dir.subdirectories {
            if def_data.companies.contains_key(token) {
                continue;
            }
            let name = if token.starts_with("pt_trk_") {
                "Peterbilt".to_string()
            } else if token.starts_with("kw_trk_") {
                "Kenworth".to_string()
            } else if token.starts_with("ws_trk_") {
                "Western Star".to_string()
            } else {
                token.clone()
            };
            let mut obj = Map::new();
            obj.insert("name".into(), Value::String(name));
            obj.insert("cityTokens".into(), Value::Array(vec![]));
            obj.insert("cargoInTokens".into(), Value::Array(vec![]));
            obj.insert("cargoOutTokens".into(), Value::Array(vec![]));
            def_data.companies.insert(token.clone(), Value::Object(obj));
        }
    }

    // ferries
    if let Some(ferry_connections) = parse_ferry_connections(entries) {
        def_data.ferries = parse_units(
            entries,
            &unit_file_paths(entries, "ferry"),
            "ferryData",
            |name, ferry| process_ferry(name, ferry, &ferry_connections),
        );
    }

    // countries (+ speed limits)
    if let Some(country_dir) = entries.get_directory("def/country") {
        let countries = parse_in_parallel(&country_dir.files, |f| {
            if !is_sii_file(f) {
                return None;
            }
            let path = format!("def/country/{}", f);
            let (token, mut country) = process_country_json(&read_sii(entries, &path)?)?;
            let base = path.trim_end_matches(".sii").trim_end_matches(".sui");
            let speed_limits_path = format!("{}/speed_limits.sii", base);
            entries.get_file(&speed_limits_path)?;
            let speed_limits = read_sii(entries, &speed_limits_path)
                .and_then(|json| process_speed_limit_json(&json));
            if let (Some(speed_limits), Value::Object(fields)) = (speed_limits, &mut country) {
                fields.insert("truckSpeedLimits".into(), speed_limits);
            }
            Some((token, country))
        });
        def_data.countries.extend(countries);
    }

    // def/world: prefab, model, sign, road_look
    if let Some(world_dir) = entries.get_directory("def/world") {
        let mut world_files: Vec<(&str, String, Arc<dyn FileEntry>)> = Vec::new();
        for f in &world_dir.files {
            if !f.ends_with(".sii") {
                continue;
            }
            let (kind, rest) = match f.find('.') {
                Some(i) => (&f[..i], &f[i + 1..]),
                None => continue,
            };
            if !matches!(
                kind,
                "prefab" | "road_look" | "model" | "sign" | "traffic_lane" | "semaphore_profile"
            ) || rest.is_empty()
            {
                continue;
            }
            let path = format!("def/world/{}", f);
            // Mod archives can shadow a whole single-file def (e.g. the
            // promods `road_look.sii` replaces the game's, losing ATS/base
            // looks). Merge every archive's version, last one wins per token.
            for file in entries.get_all_files(&path) {
                world_files.push((kind, path.clone(), file));
            }
        }
        let world_defs: Vec<WorldDefs> = world_files
            .par_iter()
            .filter_map(|(kind, path, file)| {
                let json = parse_sii_to_json(path, &file.read().ok()?)?;
                Some(match *kind {
                    "prefab" => WorldDefs::Prefabs(process_prefab_json(&json, entries)),
                    "model" => {
                        let (buildings, vegetation) = process_model_json(&json, entries);
                        WorldDefs::Models(buildings, vegetation)
                    }
                    "sign" => WorldDefs::Signs(process_sign_json(&json)),
                    "road_look" => WorldDefs::RoadLooks(process_road_look_json(&json)),
                    "traffic_lane" => WorldDefs::TrafficLanes(process_raw_unit_json(&json)),
                    "semaphore_profile" => {
                        WorldDefs::SemaphoreProfiles(process_raw_unit_json(&json))
                    }
                    _ => return None,
                })
            })
            .collect();
        for defs in world_defs {
            match defs {
                WorldDefs::Prefabs(prefabs) => def_data.prefabs.extend(prefabs),
                WorldDefs::Models(buildings, vegetation) => {
                    def_data.models.extend(buildings);
                    def_data.vegetation.extend(vegetation);
                }
                WorldDefs::Signs(signs) => def_data.signs.extend(signs),
                WorldDefs::RoadLooks(road_looks) => def_data.road_looks.extend(road_looks),
                WorldDefs::TrafficLanes(lanes) => def_data.traffic_lanes.extend(lanes),
                WorldDefs::SemaphoreProfiles(profiles) => {
                    def_data.semaphore_profiles.extend(profiles)
                }
            }
        }
    }

    // mileage targets
    for file in entries.get_all_files("def/sign/mileage_targets.sii") {
        if let Ok(raw) = file.read() {
            if let Some(json) = parse_sii_to_json("def/sign/mileage_targets.sii", &raw) {
                for (token, val) in process_mileage_target_json(&json) {
                    def_data.mileage_targets.insert(token, val);
                }
            }
        }
    }

    // viewpoints / landmarks (uid -> l10n token)
    for path in [
        "def/photo_album/viewpoints.sui",
        "def/photo_album/landmarks.sui",
    ] {
        for file in entries.get_all_files(path) {
            if let Ok(raw) = file.read() {
                if let Some(json) = parse_sii_to_json(path, &raw) {
                    if let Some(items) = json.get("photoAlbumItem").and_then(|v| v.as_object()) {
                        for val in items.values() {
                            let name = as_str(val.get("name"));
                            let token = name.trim_matches('@').to_string();
                            if let Some(uids) = val.get("objectsUid").and_then(|v| v.as_array()) {
                                for uid_val in uids {
                                    if let Some(s) = uid_val.as_str() {
                                        if let Ok(uid) = u64::from_str_radix(s, 16) {
                                            def_data.viewpoints.insert(uid, token.clone());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // achievements (skipped for 'mod'-only parses, mirroring TS)
    if application != "mod" {
        let mut achievement_filenames: Vec<String> = entries
            .get_directory("def")
            .map(|d| {
                d.files
                    .iter()
                    .filter(|f| f.starts_with("achievements"))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if achievement_filenames.is_empty() {
            achievement_filenames.push("achievements.sii".to_string());
        }
        for filename in achievement_filenames {
            let path = format!("def/{}", filename);
            if let Some(file) = entries.get_file(&path) {
                if let Ok(raw) = file.read() {
                    if let Some(json) = parse_sii_to_json(&path, &raw) {
                        for (k, v) in process_achievements_json(&json) {
                            def_data.achievements.insert(k, v);
                        }
                    }
                }
            }
        }
    }

    // routes
    let def_route_files: Vec<String> = entries
        .get_directory("def")
        .map(|d| {
            d.files
                .iter()
                .filter(|f| f.starts_with("route"))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    for def_route in &def_route_files {
        for file in entries.get_all_files(&format!("def/{}", def_route)) {
            if let Ok(raw) = file.read() {
                if let Some(json) = parse_sii_to_json(&format!("def/{}", def_route), &raw) {
                    for (k, v) in process_route_json(&json) {
                        def_data.routes.insert(k, v);
                    }
                }
            }
        }
    }

    def_data
}

fn process_city(name: &str, raw: &Value) -> (String, Value) {
    let token = name.trim_start_matches("city.").to_string();
    let mut out = Map::new();
    out.insert("name".into(), Value::String(as_str(raw.get("cityName"))));
    if let Some(nl) = raw.get("cityNameLocalized") {
        if !nl.is_null() {
            out.insert("nameLocalized".into(), nl.clone());
        }
    }
    out.insert(
        "countryToken".into(),
        // The TS pipeline's `token` schema transform lowercases these (some
        // defs use capitalized names, e.g. `country: Hungary` for pecs).
        Value::String(as_str(raw.get("country")).to_lowercase()),
    );
    out.insert(
        "population".into(),
        Value::Number(Number::from(u32v(raw.get("population")))),
    );
    (token, Value::Object(out))
}

fn process_country_json(obj: &Value) -> Option<(String, Value)> {
    let country_data = obj.get("countryData")?.as_object()?;
    let (k, raw) = country_data.iter().next()?;
    let parts: Vec<&str> = k.split('.').collect();
    let token = parts
        .get(2)
        .map(|s| s.to_string())
        .unwrap_or_else(|| k.clone());
    let mut out = Map::new();
    out.insert("name".into(), Value::String(as_str(raw.get("name"))));
    if let Some(nl) = raw.get("nameLocalized") {
        if !nl.is_null() {
            out.insert("nameLocalized".into(), nl.clone());
        }
    }
    out.insert("id".into(), numval(num(raw.get("countryId"))));
    let pos = raw
        .get("pos")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    out.insert("x".into(), numval(num(pos.first())));
    out.insert("y".into(), numval(num(pos.get(2))));
    out.insert("code".into(), Value::String(as_str(raw.get("countryCode"))));
    out.insert("raw".into(), raw.clone());
    Some((token, Value::Object(out)))
}

fn process_speed_limit_json(obj: &Value) -> Option<Value> {
    let csl = obj.get("countrySpeedLimit")?.get(".speed_limit.truck")?;
    let lane_speed_class = csl
        .get("laneSpeedClass")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let limit = csl
        .get("limit")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let urban_limit = csl
        .get("urbanLimit")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let max_limit = csl.get("maxLimit").and_then(|v| v.as_array()).cloned();
    let mut out = Map::new();
    for (i, cls) in lane_speed_class.iter().enumerate() {
        let name = snake_to_camel(&as_str(Some(cls)));
        let l = num(limit.get(i));
        let ml = if let Some(ml) = &max_limit {
            num(ml.get(i))
        } else {
            l
        };
        let ul = num(urban_limit.get(i));
        let mut s = Map::new();
        s.insert("limit".into(), numval(l));
        s.insert("maxLimit".into(), numval(ml));
        s.insert("urbanLimit".into(), numval(ul));
        out.insert(name, Value::Object(s));
    }
    Some(Value::Object(out))
}

fn process_company(name: &str, raw_company: &Value, entries: &CombinedEntries) -> (String, Value) {
    let company_token = name.split('.').nth(2).unwrap_or(name).to_string();

    let mut city_tokens = Vec::new();
    if let Some(editor_dir) =
        entries.get_directory(&format!("def/company/{}/editor", company_token))
    {
        for f in &editor_dir.files {
            if f.ends_with(".zip") {
                continue;
            }
            let path = format!("def/company/{}/editor/{}", company_token, f);
            if let Some(file) = entries.get_file(&path) {
                if let Ok(raw) = file.read() {
                    if let Some(json) = parse_sii_to_json(&path, &raw) {
                        if let Some(cd) = json.get("companyDef").and_then(|v| v.as_object()) {
                            for entry in cd.values() {
                                if let Some(city) = entry.get("city").and_then(|v| v.as_str()) {
                                    city_tokens.push(city.to_lowercase());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut cargo_in_tokens = Vec::new();
    let mut cargo_out_tokens = Vec::new();
    for (direction, out) in [("in", &mut cargo_in_tokens), ("out", &mut cargo_out_tokens)] {
        if let Some(dir) =
            entries.get_directory(&format!("def/company/{}/{}", company_token, direction))
        {
            for f in &dir.files {
                let path = format!("def/company/{}/{}/{}", company_token, direction, f);
                if let Some(file) = entries.get_file(&path) {
                    if let Ok(raw) = file.read() {
                        if let Some(json) = parse_sii_to_json(&path, &raw) {
                            for key in ["cargoDef", "cargoData"] {
                                if let Some(ck) = json.get(key).and_then(|v| v.as_object()) {
                                    for entry in ck.values() {
                                        if let Some(c) = entry.get("cargo").and_then(|v| v.as_str())
                                        {
                                            out.push(c.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    city_tokens.sort();
    city_tokens.dedup();
    cargo_in_tokens.sort();
    cargo_in_tokens.dedup();
    cargo_out_tokens.sort();
    cargo_out_tokens.dedup();

    let mut out = Map::new();
    out.insert(
        "name".into(),
        Value::String(as_str(raw_company.get("name"))),
    );
    out.insert("cityTokens".into(), str_obj(&city_tokens));
    out.insert("cargoInTokens".into(), str_obj(&cargo_in_tokens));
    out.insert("cargoOutTokens".into(), str_obj(&cargo_out_tokens));
    (company_token, Value::Object(out))
}

fn parse_ferry_connections(entries: &CombinedEntries) -> Option<HashMap<String, Vec<Value>>> {
    let conn_dir = entries.get_directory("def/ferry/connection")?;
    let mut by_start: HashMap<String, Vec<Value>> = HashMap::default();
    for f in &conn_dir.files {
        let path = format!("def/ferry/connection/{}", f);
        let Some(file) = entries.get_file(&path) else {
            continue;
        };
        let Ok(raw) = file.read() else { continue };
        let Some(json) = parse_sii_to_json(&path, &raw) else {
            continue;
        };
        let Some(fc) = json.get("ferryConnection").and_then(|v| v.as_object()) else {
            continue;
        };
        let Some((key, connection)) = fc.iter().next() else {
            continue;
        };
        let parts: Vec<&str> = key.split('.').collect();
        let (Some(start), Some(end)) = (parts.get(1), parts.get(2)) else {
            continue;
        };
        let positions = connection
            .get("connectionPositions")
            .and_then(|v| v.as_array());
        let directions = connection
            .get("connectionDirections")
            .and_then(|v| v.as_array());
        let (positions, directions) = match (positions, directions) {
            (Some(p), Some(d)) => (p.as_slice(), d.as_slice()),
            (None, None) => (&[][..], &[][..]),
            _ => {
                eprintln!("warn: position/directions mismatch for {} skipping", f);
                continue;
            }
        };
        if positions.len() != directions.len() {
            eprintln!("warn: position/directions mismatch for {} skipping", f);
            continue;
        }
        let mut intermediate_points = Vec::new();
        for i in 0..positions.len() {
            let (Some(p), Some(d)) = (positions[i].as_array(), directions[i].as_array()) else {
                continue;
            };
            let mut ip = Map::new();
            ip.insert("x".into(), numval(num(p.first()) / 256.0));
            ip.insert("y".into(), numval(num(p.get(2)) / 256.0));
            ip.insert(
                "rotation".into(),
                numval(num(d.get(2)).atan2(num(d.first()))),
            );
            intermediate_points.push(Value::Object(ip));
        }
        let mut c = Map::new();
        c.insert("token".into(), Value::String(end.to_string()));
        c.insert("price".into(), numval(num(connection.get("price"))));
        c.insert("time".into(), numval(num(connection.get("time"))));
        c.insert("distance".into(), numval(num(connection.get("distance"))));
        c.insert(
            "intermediatePoints".into(),
            Value::Array(intermediate_points),
        );
        by_start
            .entry((*start).to_string())
            .or_default()
            .push(Value::Object(c));
    }
    for connections in by_start.values_mut() {
        connections.sort_by(|a, b| {
            let ka = a.get("token").and_then(|v| v.as_str()).unwrap_or("");
            let kb = b.get("token").and_then(|v| v.as_str()).unwrap_or("");
            ka.cmp(kb)
        });
    }
    Some(by_start)
}

fn process_ferry(
    name: &str,
    raw_ferry: &Value,
    connections_by_start: &HashMap<String, Vec<Value>>,
) -> (String, Value) {
    let token = name.split('.').nth(1).unwrap_or(name).to_string();
    let connections = connections_by_start
        .get(&token)
        .cloned()
        .unwrap_or_default();

    let mut out = Map::new();
    out.insert(
        "name".into(),
        Value::String(as_str(raw_ferry.get("ferryName"))),
    );
    if let Some(nl) = raw_ferry.get("ferryNameLocalized") {
        if !nl.is_null() {
            out.insert("nameLocalized".into(), nl.clone());
        }
    }
    out.insert("connections".into(), Value::Array(connections));
    (token, Value::Object(out))
}

fn process_prefab_json(
    obj: &Value,
    entries: &CombinedEntries,
) -> HashMap<String, PrefabDescriptionPlus> {
    let Some(pm) = obj.get("prefabModel").and_then(|v| v.as_object()) else {
        return HashMap::default();
    };
    let prefabs: Vec<(String, PrefabDescriptionPlus)> = pm
        .iter()
        .collect::<Vec<_>>()
        .into_par_iter()
        .filter_map(|(k, o)| {
            let token = k
                .trim_start_matches('.')
                .trim_start_matches("prefab.")
                .to_string();
            let pd = o.get("prefabDesc").and_then(|v| v.as_str())?;
            let path = pd.trim_start_matches('/').to_string();
            let Some(file) = entries.get_file(&path) else {
                eprintln!("warn: could not find prefab file for {}", token);
                return None;
            };
            match parse_prefab_ppd(&file.read().ok()?) {
                Ok(prefab) => Some((token, PrefabDescriptionPlus { path, prefab })),
                Err(e) => {
                    eprintln!("warn: could not parse ppd file for {}: {}", path, e);
                    None
                }
            }
        })
        .collect();
    prefabs.into_iter().collect()
}

fn model_token(unit_name: &str) -> String {
    unit_name
        .trim_start_matches('.')
        .trim_start_matches("model.")
        .to_string()
}

fn process_model_json(
    obj: &Value,
    entries: &CombinedEntries,
) -> (HashMap<String, ModelDescriptionPlus>, HashSet<String>) {
    let Some(md) = obj.get("modelDef").and_then(|v| v.as_object()) else {
        return Default::default();
    };
    let vegetation = md
        .iter()
        .filter(|(_, o)| o.get("vegetationModel").is_some())
        .map(|(k, _)| model_token(k))
        .collect();
    let buildings: Vec<(String, ModelDescriptionPlus)> = md
        .iter()
        .collect::<Vec<_>>()
        .into_par_iter()
        .filter_map(|(k, o)| {
            let pd = o.get("modelDesc").and_then(|v| v.as_str())?;
            let path = pd.trim_start_matches('/').to_string();
            if !path.ends_with(".pmd") {
                return None;
            }
            let is_building = (path.starts_with("model/building/")
                || path.starts_with("model2/building/"))
                || ((path.starts_with("model/panorama/") || path.starts_with("model2/panorama/"))
                    && path.contains("building"));
            if !is_building {
                return None;
            }
            let pmg_path = format!("{}.pmg", path.trim_end_matches(".pmd"));
            let Some(file) = entries.get_file(&pmg_path) else {
                eprintln!("warn: could not find pmg file {} for {}", pmg_path, k);
                return None;
            };
            match parse_model_pmg(&file.read_start(PMG_HEADER_SIZE).ok()?) {
                Ok(model) => Some((model_token(k), ModelDescriptionPlus { path, model })),
                Err(e) => {
                    eprintln!("warn: could not parse pmg file for {}: {}", pmg_path, e);
                    None
                }
            }
        })
        .collect();
    (buildings.into_iter().collect(), vegetation)
}

fn process_sign_json(obj: &Value) -> HashMap<String, Value> {
    let mut out = HashMap::default();
    let Some(sm) = obj.get("signModel").and_then(|v| v.as_object()) else {
        return out;
    };
    for (k, o) in sm {
        let token = k
            .trim_start_matches('.')
            .trim_start_matches("sign.")
            .to_string();
        let model_desc = as_str(o.get("modelDesc"));
        let name = model_desc
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_end_matches(".pmd")
            .replace('_', " ");
        let mut v = Map::new();
        v.insert("name".into(), Value::String(name));
        v.insert("modelDesc".into(), Value::String(model_desc));
        v.insert("category".into(), Value::String(as_str(o.get("category"))));
        v.insert(
            "editable".into(),
            Value::Bool(as_str(o.get("editable")) == "true"),
        );
        out.insert(token, Value::Object(v));
    }
    out
}

/// Every unit of every class in a sii file, keyed by unit name without the
/// leading dot, value untouched.
fn process_raw_unit_json(obj: &Value) -> HashMap<String, Value> {
    let mut out = HashMap::default();
    let Some(classes) = obj.as_object() else {
        return out;
    };
    for (class, units) in classes {
        let Some(units) = units.as_object() else {
            continue;
        };
        for (k, o) in units {
            let token = k.trim_start_matches('.').to_string();
            let mut v = Map::new();
            v.insert("class".into(), Value::String(class.clone()));
            v.insert("raw".into(), o.clone());
            out.insert(token, Value::Object(v));
        }
    }
    out
}

fn process_road_look_json(obj: &Value) -> HashMap<String, Value> {
    let mut out = HashMap::default();
    let Some(rl) = obj.get("roadLook").and_then(|v| v.as_object()) else {
        return out;
    };
    for (k, o) in rl {
        let token = k
            .trim_start_matches('.')
            .trim_start_matches("road.")
            .to_string();
        let lanes_left = str_array(o.get("lanesLeft"));
        let lanes_right = str_array(o.get("lanesRight"));
        let lane_offsets_left = lane_offset_firsts(o.get("laneOffsetsLeft"));
        let lane_offsets_right = lane_offset_firsts(o.get("laneOffsetsRight"));
        let offset = num(o.get("roadOffset"));
        let mut lane_offset: Option<f64> = None;
        if offset == 0.0 && lanes_left.len() > 1 && lanes_right.len() > 1 {
            let maxv = lane_offsets_left
                .iter()
                .chain(lane_offsets_right.iter())
                .fold(0.0_f64, |a, b| a.max(*b));
            lane_offset = Some(maxv);
        }
        let mut v = Map::new();
        v.insert("name".into(), Value::String(as_str(o.get("name"))));
        v.insert("lanesLeft".into(), str_obj(&lanes_left));
        v.insert("lanesRight".into(), str_obj(&lanes_right));
        if offset.is_finite() {
            v.insert("offset".into(), numval(offset));
        }
        if let Some(lo) = lane_offset {
            v.insert("laneOffset".into(), numval(lo));
        }
        v.insert(
            "shoulderSpaceLeft".into(),
            numval(num(o.get("shoulderSpaceLeft"))),
        );
        v.insert(
            "shoulderSpaceRight".into(),
            numval(num(o.get("shoulderSpaceRight"))),
        );
        // `laneOffset` above is a lossy summary; the per-lane offsets are only in the raw unit.
        v.insert("raw".into(), o.clone());
        out.insert(token, Value::Object(v));
    }
    out
}

fn process_achievements_json(obj: &Value) -> HashMap<String, Value> {
    let mut achievements: HashMap<String, Value> = HashMap::default();

    if let Some(section) = obj
        .get("achievementVisitCityData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let mut v = Map::new();
            v.insert("type".into(), Value::String("visitCityData".into()));
            v.insert(
                "cities".into(),
                Value::Array(
                    str_array(a.get("cities"))
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ),
            );
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementDeliveryLogData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let cargos = str_array(a.get("cargos"));
            let mut locations: Vec<Value> = Vec::new();
            for city in str_array(a.get("sourceCities")) {
                locations.push(json_obj(&[("type", "city"), ("city", &city)]));
            }
            for city in str_array(a.get("targetCities")) {
                locations.push(json_obj(&[("type", "city"), ("city", &city)]));
            }
            for company_and_city in str_array(a.get("sourceCompanies")) {
                let parts: Vec<&str> = company_and_city.split('.').collect();
                let mut loc = Map::new();
                loc.insert("type".into(), Value::String("company".into()));
                loc.insert(
                    "company".into(),
                    Value::String(parts.first().unwrap_or(&"").to_string()),
                );
                loc.insert(
                    "city".into(),
                    Value::String(parts.get(1).copied().unwrap_or("").to_string()),
                );
                locations.push(Value::Object(loc));
            }
            let mut v = Map::new();
            v.insert("type".into(), Value::String("deliveryLogData".into()));
            v.insert("locations".into(), Value::Array(locations));
            v.insert("cargos".into(), str_obj(&cargos));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let (Some(dc), Some(dl)) = (
        obj.get("achievementDeliveryCompany")
            .and_then(|v| v.as_object()),
        obj.get("achievementDelivery").and_then(|v| v.as_object()),
    ) {
        let delivery_company_keys: Vec<String> = dc.keys().cloned().collect();
        for a in dl.values() {
            let condition = as_str(a.get("condition"));
            let condition = condition
                .split('.')
                .nth(1)
                .unwrap_or(&condition)
                .to_string();
            let keys: Vec<&String> = delivery_company_keys
                .iter()
                .filter(|c| c.starts_with(&format!(".{}", condition)))
                .collect();
            if keys.is_empty() {
                continue;
            }
            let mut companies: Vec<Value> = Vec::new();
            for k in keys {
                let Some(d) = dc.get(k) else { continue };
                let city_name = d.get("cityName").and_then(|v| v.as_str());
                let country_name = d.get("countryName").and_then(|v| v.as_str());
                if city_name.is_none() && country_name.is_none() {
                    // "any matching company" condition, like ks_salt.
                    // currently unsupported.
                    continue;
                }
                let mut c = Map::new();
                c.insert(
                    "company".into(),
                    Value::String(as_str(d.get("companyName"))),
                );
                c.insert(
                    "locationType".into(),
                    Value::String(
                        if city_name.is_some() {
                            "city"
                        } else {
                            "country"
                        }
                        .into(),
                    ),
                );
                c.insert(
                    "locationToken".into(),
                    Value::String(city_name.or(country_name).unwrap_or("").to_string()),
                );
                let company = Value::Object(c);
                if !companies.contains(&company) {
                    companies.push(company);
                }
            }
            if companies.is_empty() {
                continue;
            }
            let mut delivery = Map::new();
            delivery.insert("type".into(), Value::String("company".into()));
            delivery.insert("companies".into(), Value::Array(companies));
            let mut v = Map::new();
            v.insert("type".into(), Value::String("delivery".into()));
            v.insert("delivery".into(), Value::Object(delivery));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementEachCompanyData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let sources = str_array(a.get("sources"));
            let targets = str_array(a.get("targets"));
            let list = if !sources.is_empty() {
                &sources
            } else {
                &targets
            };
            let companies: Vec<Value> = list
                .iter()
                .map(|s| {
                    let parts: Vec<&str> = s.split('.').collect();
                    let mut c = Map::new();
                    c.insert(
                        "company".into(),
                        Value::String(parts.first().unwrap_or(&"").to_string()),
                    );
                    c.insert(
                        "city".into(),
                        Value::String(parts.get(1).copied().unwrap_or("").to_string()),
                    );
                    Value::Object(c)
                })
                .collect();
            let mut v = Map::new();
            v.insert("type".into(), Value::String("eachCompanyData".into()));
            v.insert(
                "role".into(),
                Value::String(
                    if !targets.is_empty() {
                        "target"
                    } else {
                        "source"
                    }
                    .into(),
                ),
            );
            v.insert("companies".into(), Value::Array(companies));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementTriggerData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let mut v = Map::new();
            v.insert("type".into(), Value::String("triggerData".into()));
            v.insert("param".into(), Value::String(as_str(a.get("triggerParam"))));
            v.insert("count".into(), numval(num(a.get("target"))));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementDeliverCargoData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let companies: Vec<Value> = str_array(a.get("targets"))
                .iter()
                .map(|s| {
                    let parts: Vec<&str> = s.split('.').collect();
                    let mut c = Map::new();
                    c.insert(
                        "company".into(),
                        Value::String(parts.first().unwrap_or(&"").to_string()),
                    );
                    c.insert(
                        "city".into(),
                        Value::String(parts.get(1).copied().unwrap_or("").to_string()),
                    );
                    Value::Object(c)
                })
                .collect();
            let mut v = Map::new();
            v.insert("type".into(), Value::String("deliverCargoData".into()));
            v.insert("role".into(), Value::String("target".into()));
            v.insert("companies".into(), Value::Array(companies));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementEachDeliveryPoint")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let mut v = Map::new();
            v.insert("type".into(), Value::String("eachDeliveryPoint".into()));
            v.insert("sources".into(), str_obj(&str_array(a.get("sources"))));
            v.insert("targets".into(), str_obj(&str_array(a.get("targets"))));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementOversizeRoutesData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let mut v = Map::new();
            v.insert("type".into(), Value::String("oversizeRoutesData".into()));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj.get("achievementFerryData").and_then(|v| v.as_object()) {
        for a in section.values() {
            let mut v = Map::new();
            v.insert("type".into(), Value::String("ferryData".into()));
            v.insert(
                "endpointA".into(),
                Value::String(as_str(Some(a.get("endpointA").unwrap_or(&Value::Null)))),
            );
            v.insert(
                "endpointB".into(),
                Value::String(as_str(Some(a.get("endpointB").unwrap_or(&Value::Null)))),
            );
            v.insert(
                "ferryType".into(),
                Value::String(as_str(Some(a.get("ferryType").unwrap_or(&Value::Null)))),
            );
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let (Some(dpc), Some(dl)) = (
        obj.get("achievementDeliveryPointCity")
            .and_then(|v| v.as_object()),
        obj.get("achievementDelivery").and_then(|v| v.as_object()),
    ) {
        let delivery_city_keys: Vec<String> = dpc.keys().cloned().collect();
        for a in dl.values() {
            let condition = as_str(a.get("condition"));
            let condition = condition
                .split('.')
                .nth(1)
                .unwrap_or(&condition)
                .to_string();
            let keys: Vec<&String> = delivery_city_keys
                .iter()
                .filter(|c| c.starts_with(&format!(".{}", condition)))
                .collect();
            if keys.is_empty() {
                continue;
            }
            let cities: Vec<Value> = keys
                .iter()
                .filter_map(|k| dpc.get(*k))
                .map(|d| {
                    let mut c = Map::new();
                    c.insert("cityToken".into(), Value::String(as_str(d.get("cityName"))));
                    Value::Object(c)
                })
                .collect();
            if achievements.contains_key(&as_str(a.get("achievementName"))) {
                continue;
            }
            let mut delivery = Map::new();
            delivery.insert("type".into(), Value::String("city".into()));
            delivery.insert("cities".into(), Value::Array(cities));
            let mut v = Map::new();
            v.insert("type".into(), Value::String("delivery".into()));
            v.insert("delivery".into(), Value::Object(delivery));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementCompareData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let mut v = Map::new();
            v.insert("type".into(), Value::String("compareData".into()));
            v.insert(
                "achievementName".into(),
                Value::String(as_str(a.get("achievementName"))),
            );
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    if let Some(section) = obj
        .get("achievementVisitPrefabData")
        .and_then(|v| v.as_object())
    {
        for a in section.values() {
            let mut v = Map::new();
            v.insert("type".into(), Value::String("visitPrefabData".into()));
            v.insert("prefab".into(), Value::String(as_str(a.get("prefab"))));
            achievements.insert(as_str(a.get("achievementName")), Value::Object(v));
        }
    }

    achievements
}

fn process_route_json(obj: &Value) -> HashMap<String, Value> {
    let mut routes = HashMap::default();
    if let Some(rd) = obj.get("routeData").and_then(|v| v.as_object()) {
        for (key, route) in rd {
            let route_key = key.split('.').nth(1).unwrap_or(key.as_str());
            routes.insert(route_key.to_string(), route.clone());
        }
    }
    routes
}

fn process_mileage_target_json(obj: &Value) -> HashMap<String, Value> {
    let mut out = HashMap::default();
    let Some(mt) = obj.get("mileageTarget").and_then(|v| v.as_object()) else {
        return out;
    };
    for (key, raw) in mt {
        let Some(token) = key.split('.').nth(1) else {
            continue;
        };
        let names = raw.get("names").and_then(|v| v.as_array());
        let mut v = Map::new();
        v.insert("token".into(), Value::String(token.to_string()));
        v.insert(
            "editorName".into(),
            Value::String(as_str(raw.get("editorName"))),
        );
        v.insert(
            "defaultName".into(),
            Value::String(as_str(raw.get("defaultName"))),
        );
        v.insert(
            "nameVariants".into(),
            match names {
                Some(arr) => Value::Array(arr.clone()),
                None => Value::Array(vec![]),
            },
        );
        v.insert(
            "distanceOffset".into(),
            numval(num(raw.get("distanceOffset"))),
        );

        let position = raw.get("position").and_then(|p| p.as_array());
        let has_position = position
            .map(|p| p.iter().all(|e| !e.is_null()))
            .unwrap_or(false);
        if has_position {
            let p = position.unwrap();
            let x = (num(p.first()) * 100.0).round() / 100.0;
            let y = (num(p.get(2)) * 100.0).round() / 100.0;
            v.insert("x".into(), numval(x));
            v.insert("y".into(), numval(y));
        } else if let Some(node_uid) = raw.get("nodeUid") {
            if !node_uid.is_null() {
                v.insert("nodeUid".into(), node_uid.clone());
            } else {
                continue;
            }
        } else {
            continue;
        }
        let search_radius = num(raw.get("searchRadius"));
        if search_radius >= 0.0 {
            v.insert("searchRadius".into(), numval(search_radius));
        }
        out.insert(token.to_string(), Value::Object(v));
    }
    out
}

fn json_obj(kv: &[(&str, &str)]) -> Value {
    let mut m = Map::new();
    for (k, v) in kv {
        m.insert((*k).into(), Value::String((*v).to_string()));
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::{as_str, parse_def_files, HashMap, Value};
    use crate::archive::{CombinedEntries, DirectoryEntry, Entries, FileEntry};
    use crate::ffi::city64;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct CountingEntry {
        data: Vec<u8>,
        reads: Arc<AtomicUsize>,
    }

    impl FileEntry for CountingEntry {
        fn read(&self) -> Result<Vec<u8>, String> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            Ok(self.data.clone())
        }
    }

    fn insert_file(entries: &mut Entries, path: &str, data: &str, reads: Arc<AtomicUsize>) {
        entries.files.insert(
            city64(path, 0),
            Arc::new(CountingEntry {
                data: data.as_bytes().to_vec(),
                reads,
            }),
        );
    }

    fn insert_dir(entries: &mut Entries, path: &str, files: &[&str]) {
        let hash = city64(path, 0);
        entries.directories.insert(
            hash,
            DirectoryEntry {
                hash,
                files: files.iter().map(|s| (*s).to_string()).collect(),
                subdirectories: vec![],
            },
        );
    }

    struct HeaderOnlyEntry(Vec<u8>);

    impl FileEntry for HeaderOnlyEntry {
        fn read(&self) -> Result<Vec<u8>, String> {
            Err("the whole mesh was read".to_string())
        }

        fn read_start(&self, length: usize) -> Result<Vec<u8>, String> {
            Ok(self.0[..length].to_vec())
        }
    }

    #[test]
    fn building_models_need_only_the_mesh_header() {
        let mut archive = Entries::new(0);
        insert_dir(&mut archive, "def/world", &["model.sii"]);
        insert_file(
            &mut archive,
            "def/world/model.sii",
            "SiiNunit {\n model_def : model.house {\n  model_desc: \"/model/building/house.pmd\"\n }\n}\n",
            Arc::new(AtomicUsize::new(0)),
        );
        let mut mesh = b"\x15gmP".to_vec();
        mesh.resize(60, 0);
        mesh.extend(2.0f32.to_le_bytes()); // end of the box
        mesh.extend(9.0f32.to_le_bytes());
        mesh.extend(3.0f32.to_le_bytes());
        mesh.resize(4096, 0xff);
        archive.files.insert(
            city64("model/building/house.pmg", 0),
            Arc::new(HeaderOnlyEntry(mesh)),
        );

        let entries = CombinedEntries::new(vec![Arc::new(archive)]);
        let def_data = parse_def_files(&entries, "eut2");
        let house = &def_data.models["house"].model;
        assert_eq!((house.end.x, house.end.y, house.height), (2.0, 3.0, 9.0));
    }

    #[test]
    fn parses_each_ferry_connection_once_across_many_ferries() {
        let mut archive = Entries::new(0);
        let ferry_reads = Arc::new(AtomicUsize::new(0));
        let conn_reads = Arc::new(AtomicUsize::new(0));

        insert_dir(
            &mut archive,
            "def/ferry",
            &["calais.sui", "dover.sui", "hull.sui"],
        );
        insert_file(
            &mut archive,
            "def/ferry/calais.sui",
            "ferry_data: ferry.calais {\n ferry_name: \"Calais\"\n}\n",
            ferry_reads.clone(),
        );
        insert_file(
            &mut archive,
            "def/ferry/dover.sui",
            "ferry_data: ferry.dover {\n ferry_name: \"Dover\"\n}\n",
            ferry_reads.clone(),
        );
        insert_file(
            &mut archive,
            "def/ferry/hull.sui",
            "ferry_data: ferry.hull {\n ferry_name: \"Hull\"\n}\n",
            ferry_reads.clone(),
        );

        insert_dir(
            &mut archive,
            "def/ferry/connection",
            &[
                "calais_rotterdam.sii",
                "calais_dover.sii",
                "dover_calais.sii",
            ],
        );
        insert_file(
            &mut archive,
            "def/ferry/connection/calais_rotterdam.sii",
            "SiiNunit {\n ferry_connection : conn.calais.rotterdam {\n  price: 200\n  time: 120\n  distance: 300\n }\n}\n",
            conn_reads.clone(),
        );
        insert_file(
            &mut archive,
            "def/ferry/connection/calais_dover.sii",
            "SiiNunit {\n ferry_connection : conn.calais.dover {\n  price: 100\n  time: 60\n  distance: 50\n }\n}\n",
            conn_reads.clone(),
        );
        insert_file(
            &mut archive,
            "def/ferry/connection/dover_calais.sii",
            "SiiNunit {\n ferry_connection : conn.dover.calais {\n  price: 110\n  time: 65\n  distance: 50\n }\n}\n",
            conn_reads.clone(),
        );

        let combined = CombinedEntries::new(vec![Arc::new(archive)]);
        let defs = parse_def_files(&combined, "eut2");

        // Each connection file must be read once, not once per ferry.
        assert_eq!(conn_reads.load(Ordering::Relaxed), 3);

        let calais = defs.ferries.get("calais").expect("calais");
        let calais_conns = calais["connections"].as_array().unwrap();
        let tokens: Vec<&str> = calais_conns
            .iter()
            .map(|c| c["token"].as_str().unwrap())
            .collect();
        assert_eq!(tokens, ["dover", "rotterdam"]);

        let hull = defs.ferries.get("hull").expect("hull");
        assert!(hull["connections"].as_array().unwrap().is_empty());
    }

    #[test]
    fn skips_ferries_when_connection_directory_is_missing() {
        let mut archive = Entries::new(0);
        let reads = Arc::new(AtomicUsize::new(0));
        insert_dir(&mut archive, "def/ferry", &["calais.sui"]);
        insert_file(
            &mut archive,
            "def/ferry/calais.sui",
            "ferry_data: ferry.calais {\n ferry_name: \"Calais\"\n}\n",
            reads,
        );
        let combined = CombinedEntries::new(vec![Arc::new(archive)]);
        let defs = parse_def_files(&combined, "eut2");
        assert!(defs.ferries.is_empty());
    }

    #[test]
    fn reads_units_defined_directly_in_list_files() {
        let mut archive = Entries::new(0);
        let mut add = |directory: &str, files: &[(&str, &str)]| {
            let names: Vec<&str> = files.iter().map(|(name, _)| *name).collect();
            insert_dir(&mut archive, directory, &names);
            for (name, data) in files {
                let path = format!("{directory}/{name}");
                let data = format!("SiiNunit {{\n{data}\n}}\n");
                insert_file(&mut archive, &path, &data, Arc::new(AtomicUsize::new(0)));
            }
        };
        add(
            "def",
            &[
                ("city.sii", "@include \"city/calais.sui\""),
                (
                    "city.island.sii",
                    "city_data : city.north { city_name: \"North\" }
                     city_data : city.south { city_name: \"South\" }
                     city_data : city.calais { city_name: \"Not Calais\" }",
                ),
                (
                    "company.island.sii",
                    "company_permanent : company.permanent.mail { name: \"Mail\" }
                     company_permanent : company.permanent.farm { name: \"Farm\" }",
                ),
                (
                    "ferry.island.sii",
                    "ferry_data : ferry.north { ferry_name: \"North\" }",
                ),
                (
                    "city_extra.sii",
                    "city_data : city.other { city_name: \"Other\" }",
                ),
            ],
        );
        add(
            "def/city",
            &[(
                "calais.sui",
                "city_data : city.calais { city_name: \"Calais\" }",
            )],
        );
        add(
            "def/company/mail/editor",
            &[("north.sii", "company_def : .north { city: north }")],
        );
        add(
            "def/ferry/connection",
            &[(
                "north_calais.sii",
                "ferry_connection : conn.north.calais { price: 5 }",
            )],
        );

        let entries = CombinedEntries::new(vec![Arc::new(archive)]);
        let defs = parse_def_files(&entries, "eut2");

        let names = |units: &HashMap<String, Value>| {
            let mut names: Vec<String> = units
                .iter()
                .map(|(token, unit)| format!("{token}: {}", as_str(unit.get("name"))))
                .collect();
            names.sort();
            names
        };
        assert_eq!(
            names(&defs.cities),
            ["calais: Calais", "north: North", "south: South"]
        );
        assert_eq!(names(&defs.companies), ["farm: Farm", "mail: Mail"]);
        assert_eq!(defs.companies["mail"]["cityTokens"][0], "north");
        assert_eq!(names(&defs.ferries), ["north: North"]);
        assert_eq!(defs.ferries["north"]["connections"][0]["token"], "calais");
    }

    #[test]
    fn last_archive_wins_per_token_in_shared_world_files() {
        let archive = |looks: &str| {
            let mut archive = Entries::new(0);
            insert_dir(&mut archive, "def/world", &["road_look.sii"]);
            insert_file(
                &mut archive,
                "def/world/road_look.sii",
                &format!("SiiNunit {{\n{looks}}}\n"),
                Arc::new(AtomicUsize::new(0)),
            );
            Arc::new(archive)
        };
        let look = |token: &str, name: &str| {
            format!("road_look : road.{token} {{\n name: \"{name}\"\n}}\n")
        };
        let mut archives = vec![archive(&(look("base", "Base") + &look("shared", "First")))];
        archives.extend((0..50).map(|i| archive(&look("shared", &format!("Mod {i}")))));

        let defs = parse_def_files(&CombinedEntries::new(archives), "eut2");

        assert_eq!(defs.road_looks["base"]["name"], "Base");
        assert_eq!(defs.road_looks["shared"]["name"], "Mod 49");
    }
}
