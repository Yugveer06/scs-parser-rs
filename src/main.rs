use clap::Parser;
use rayon::prelude::*;
use rustc_hash::FxHashMap as HashMap;
use scs_parser::json_writer::write_json_array;
use scs_parser::{map_files, sector};
use std::fs;
use std::path::{Path, PathBuf};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Bump on any field added to or changed in the files listed in `rawFacts.json`.
const RAW_FACTS_VERSION: u32 = 3;

#[derive(Parser, Debug)]
#[command(author, version, about = "Parses ATS/ETS2 game data and outputs map JSON and PNG files.", long_about = None)]
struct Args {
    #[arg(
        short = 'g',
        long = "gameDir",
        help = "Path to ATS/ETS2 game dir (the one with all the .scs files)"
    )]
    game_dir: PathBuf,

    #[arg(
        short = 'm',
        long = "modsDir",
        help = "Path to ATS/ETS2 mods dir (the one with all the mods files)"
    )]
    mods_dir: Option<PathBuf>,

    #[arg(
        short = 'o',
        long = "outputDir",
        help = "Directory to write generated map files to"
    )]
    output_dir: PathBuf,

    #[arg(
        long = "map",
        value_name = "NAME",
        help = "Map to read, for mods that add their own map such as grandutopia [default: europe or usa]"
    )]
    map: Option<String>,

    #[arg(
        long = "includeDlc",
        default_value_t = false,
        help = "Whether to include DLC map files"
    )]
    include_dlc: bool,

    #[arg(
        long = "onlyDefs",
        default_value_t = false,
        help = "Whether to only parse def files"
    )]
    only_defs: bool,

    #[arg(
        long = "dryRun",
        default_value_t = false,
        help = "Whether to run without writing files"
    )]
    dry_run: bool,

    #[arg(
        long = "timing",
        default_value_t = false,
        help = "Output timing and peak RSS"
    )]
    timing: bool,

    #[arg(long = "debug", default_value_t = false, help = "Enable debug output")]
    debug: bool,

    #[arg(
        long = "probeSurface",
        value_name = "SECTOR_PATH",
        value_delimiter = ',',
        conflicts_with_all = ["only_defs", "dry_run", "map"],
        help = "Export experimental terrain diagnostics for sector paths such as map/europe/sec-0019-0025"
    )]
    probe_surface: Vec<String>,
}

fn collect_scs_files(dir: &Path, include_dlc: bool, apply_allowlist: bool) -> Vec<PathBuf> {
    // The game folder is limited to the core archives plus DLC. Mod archives can
    // have any name, so the caller turns the allowlist off for the mods folder.
    const REQUIRED_FILES: [&str; 7] = [
        "base.scs",
        "base_map.scs",
        "base_share.scs",
        "core.scs",
        "def.scs",
        "locale.scs",
        "version.scs",
    ];

    let mut files = Vec::new();

    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if ext == "scs" || ext == "zip" {
                    let name = path.file_name().unwrap().to_string_lossy().to_string();
                    let is_dlc = name.starts_with("dlc");
                    if is_dlc {
                        if !include_dlc {
                            continue;
                        }
                    } else if apply_allowlist && !REQUIRED_FILES.contains(&name.as_str()) {
                        continue;
                    }
                    files.push(path);
                }
            }
        }
    }

    // `read_dir` order differs between file systems, and the last archive wins
    // when two define the same token, so unsorted input gives different output.
    files.sort_by(|a, b| {
        let key = |p: &PathBuf| {
            p.file_name()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        key(a).cmp(&key(b)).then_with(|| a.cmp(b))
    });

    files
}

fn write_surface_probe(
    args: &Args,
    game_files: &[PathBuf],
    mod_files: &[PathBuf],
) -> Result<(), String> {
    use scs_parser::archive::{open_archive, CombinedEntries};
    use std::io::Write;
    use std::sync::Arc;

    let archives = game_files
        .iter()
        .chain(mod_files)
        .map(|path| {
            open_archive(path)
                .map(Arc::new)
                .map_err(|err| format!("{}: {err}", path.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let entries = CombinedEntries::new(archives);
    let mut sectors = std::collections::BTreeMap::new();
    for path in &args.probe_surface {
        for extension in ["base", "aux"] {
            let path = format!("{path}.{extension}");
            if let Some(file) = entries.get_file(&path) {
                let data = file.read().map_err(|err| format!("{path}: {err}"))?;
                let surfaces =
                    sector::probe_surfaces(&data).map_err(|err| format!("{path}: {err}"))?;
                eprintln!("{path}: {} surface candidates", surfaces.len());
                sectors.insert(path, surfaces);
            }
        }
    }
    if sectors.is_empty() {
        return Err("none of the requested sector files were found".into());
    }
    fs::create_dir_all(&args.output_dir).map_err(|err| err.to_string())?;
    let output = args.output_dir.join("surface-probe.json");
    let mut writer =
        std::io::BufWriter::new(fs::File::create(&output).map_err(|err| err.to_string())?);
    serde_json::to_writer(&mut writer, &sectors).map_err(|err| err.to_string())?;
    writer.flush().map_err(|err| err.to_string())?;
    eprintln!("Wrote {}", output.display());
    Ok(())
}

fn main() {
    let args = Args::parse();

    let game_files = collect_scs_files(&args.game_dir, args.include_dlc, true);
    let mod_files = if let Some(ref mods_dir) = args.mods_dir {
        collect_scs_files(mods_dir, true, false)
    } else {
        Vec::new()
    };

    if game_files.is_empty() {
        eprintln!("No .scs files found in game directory: {:?}", args.game_dir);
        std::process::exit(1);
    }

    if !args.probe_surface.is_empty() {
        if let Err(err) = write_surface_probe(&args, &game_files, &mod_files) {
            eprintln!("Surface probe failed: {err}");
            std::process::exit(1);
        }
        return;
    }

    let start_time = std::time::Instant::now();

    match map_files::parse_map_files(
        &game_files,
        &mod_files,
        args.map.as_deref(),
        args.only_defs,
        args.timing,
    ) {
        Ok(result) => {
            // Skipped sectors would leave holes in a map that otherwise looks complete.
            let seen = sector::NEWEST_SECTOR_VERSION.load(std::sync::atomic::Ordering::Relaxed);
            let skipped = sector::SKIPPED_NEWER_SECTORS.load(std::sync::atomic::Ordering::Relaxed);
            if seen != 0 {
                eprintln!("sector format version: {}", seen);
            }
            if skipped > 0 {
                let newest =
                    sector::NEWEST_UNSUPPORTED_VERSION.load(std::sync::atomic::Ordering::Relaxed);
                eprintln!(
                    "FATAL: {} sectors use format version {} but this parser supports up to {}.",
                    skipped,
                    newest,
                    sector::SUPPORTED_SECTOR_VERSION
                );
                eprintln!(
                    "Refusing to write output. Check https://github.com/sk-zk/map-docs/wiki/Map-format-changelog"
                );
                eprintln!(
                    "and bump SUPPORTED_SECTOR_VERSION in src/sector.rs only after the structs are updated."
                );
                std::process::exit(2);
            }

            if args.dry_run {
                println!("Dry run completed successfully!");
                return;
            }

            let write_start = std::time::Instant::now();
            fs::create_dir_all(&args.output_dir).expect("Failed to create output directory");

            let map_name = &result.map_name;
            let only_defs = result.only_defs;
            let output_dir = &args.output_dir;

            type WriteJob<'a> = (usize, Box<dyn FnOnce() -> std::io::Result<()> + Send + 'a>);
            let mut json_jobs: Vec<WriteJob<'_>> = Vec::new();

            if !only_defs {
                json_jobs.push((
                    result.nodes.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-nodes.json")),
                            &result.nodes,
                        )
                    }),
                ));
                json_jobs.push((
                    result.roads.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-roads.json")),
                            &result.roads,
                        )
                    }),
                ));
                json_jobs.push((
                    result.elevation.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-elevation.json")),
                            &result.elevation,
                        )
                    }),
                ));
                json_jobs.push((
                    result.prefabs.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-prefabs.json")),
                            &result.prefabs,
                        )
                    }),
                ));
                json_jobs.push((
                    result.models.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-models.json")),
                            &result.models,
                        )
                    }),
                ));
                json_jobs.push((
                    result.signs.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-signs.json")),
                            &result.signs,
                        )
                    }),
                ));
                json_jobs.push((
                    result.dividers.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-dividers.json")),
                            &result.dividers,
                        )
                    }),
                ));
                json_jobs.push((
                    result.map_areas.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-mapAreas.json")),
                            &result.map_areas,
                        )
                    }),
                ));
                json_jobs.push((
                    result.triggers.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-triggers.json")),
                            &result.triggers,
                        )
                    }),
                ));
                json_jobs.push((
                    result.companies.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-companies.json")),
                            &result.companies,
                        )
                    }),
                ));
                json_jobs.push((
                    result.cutscenes.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-cutscenes.json")),
                            &result.cutscenes,
                        )
                    }),
                ));
                json_jobs.push((
                    result.pois.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-pois.json")),
                            &result.pois,
                        )
                    }),
                ));
                json_jobs.push((
                    result.trajectories.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-trajectories.json")),
                            &result.trajectories,
                        )
                    }),
                ));
                json_jobs.push((
                    result.ferries.len(),
                    Box::new(|| {
                        write_json_array(
                            &output_dir.join(format!("{map_name}-ferries.json")),
                            &result.ferries,
                        )
                    }),
                ));
            }

            for (kind, records) in &result.detail {
                let path = output_dir.join(format!("{map_name}-{kind}.json"));
                json_jobs.push((
                    records.len(),
                    Box::new(move || write_json_array(&path, records)),
                ));
            }

            let mut def_names: Vec<&String> = result.defs.keys().collect();
            def_names.sort();
            for name in def_names {
                let collection = &result.defs[name];
                let filename = format!("{map_name}-{name}.json");
                println!("writing {} entries to {}...", collection.len(), filename);
                let path = output_dir.join(filename);
                json_jobs.push((
                    collection.len(),
                    Box::new(move || write_json_array(&path, collection)),
                ));
            }

            println!(
                "writing {} entries to {map_name}-prefabDescriptions.json...",
                result.prefab_descriptions.len()
            );
            json_jobs.push((
                result.prefab_descriptions.len(),
                Box::new(|| {
                    write_json_array(
                        &output_dir.join(format!("{map_name}-prefabDescriptions.json")),
                        &result.prefab_descriptions,
                    )
                }),
            ));
            println!(
                "writing {} entries to {map_name}-modelDescriptions.json...",
                result.model_descriptions.len()
            );
            json_jobs.push((
                result.model_descriptions.len(),
                Box::new(|| {
                    write_json_array(
                        &output_dir.join(format!("{map_name}-modelDescriptions.json")),
                        &result.model_descriptions,
                    )
                }),
            ));

            // Lets a reader refuse output whose version or fields it does not know.
            let contract = serde_json::json!({
                "contract": "scs-raw-facts",
                "version": RAW_FACTS_VERSION,
                "sectorFormat": sector::NEWEST_SECTOR_VERSION.load(std::sync::atomic::Ordering::Relaxed),
                "files": {
                    "prefabDescriptions": {
                        "nodes[]": ["inputLaneSlots", "outputLaneSlots"],
                        "navCurves[]": ["token", "flags", "startNode", "startLane", "endNode", "endLane", "length", "trafficRule"],
                        "navNodes[].connections[]": ["length"],
                        "semaphores[]": ["intervals", "cycle", "profile"]
                    },
                    "roadDetails": ["itemFlags", "roadLook", "dlcGuard", "length", "rightLanesVariant", "leftLanesVariant", "rightTemplateVariant", "leftTemplateVariant", "rightEdgeRight", "rightEdgeLeft", "leftEdgeRight", "leftEdgeLeft", "rightProfile", "rightProfileCoef", "leftProfile", "leftProfileCoef", "rightTemplateLook", "leftTemplateLook", "rightRoadHeight", "leftRoadHeight"],
                    "prefabDetails": ["itemFlags", "semaphoreProfile", "model", "variant", "parts", "nodeUids", "connectedItemUids", "ferryLink", "originIndex", "nodeTerrain"],
                    "signDetails": ["itemFlags", "token", "nodeUid", "look", "variant", "boards", "overrideTemplate", "overrideBoards", "items"],
                    "roadLooks": ["raw"],
                    "trafficLanes": ["class", "raw"],
                    "semaphoreProfiles": ["class", "raw"],
                    "countries": ["raw"],
                    "ferries": ["uid", "prefabUid", "nodeUid", "token", "connections"]
                }
            });
            let contract_path = output_dir.join(format!("{map_name}-rawFacts.json"));
            let contract_bytes = serde_json::to_string_pretty(&contract).unwrap();

            let png_output_dir = output_dir.join("icons");
            if !only_defs {
                println!(
                    "writing {} .png files to {}...",
                    result.icons.len(),
                    png_output_dir.display()
                );
                fs::create_dir_all(&png_output_dir).expect("Failed to create icons directory");
            }

            let icons = if only_defs { None } else { Some(&result.icons) };
            write_outputs_and_contract(
                json_jobs,
                &contract_path,
                &contract_bytes,
                &png_output_dir,
                icons,
            )
            .expect("Failed to write output files");

            if args.timing {
                eprintln!("JSON write took {:?}", write_start.elapsed());
                eprintln!("Total time: {:?}", start_time.elapsed());
                if let Ok(status) = fs::read_to_string("/proc/self/status") {
                    for line in status.lines() {
                        if line.starts_with("VmHWM:") {
                            eprintln!("Peak RSS: {}", line.trim_start_matches("VmHWM:").trim());
                            break;
                        }
                    }
                }
            }

            println!("done.");
        }
        Err(e) => {
            eprintln!("Error parsing map files: {}", e);
            std::process::exit(1);
        }
    }
}

fn write_icons_parallel(
    png_output_dir: &Path,
    icons: &HashMap<String, Vec<u8>>,
) -> std::io::Result<()> {
    // Group case-colliding names so case-insensitive filesystems preserve
    // deterministic map-iteration overwrite order while case-sensitive
    // filesystems still write every file.
    let mut groups: HashMap<String, Vec<(&str, &[u8])>> =
        HashMap::with_capacity_and_hasher(icons.len(), Default::default());
    for (name, data) in icons {
        groups
            .entry(name.to_lowercase())
            .or_default()
            .push((name.as_str(), data.as_slice()));
    }
    let groups: Vec<Vec<(&str, &[u8])>> = groups.into_values().collect();
    groups.par_iter().try_for_each(|group| {
        for (name, data) in group {
            fs::write(png_output_dir.join(format!("{name}.png")), data)?;
        }
        Ok(())
    })
}

fn write_outputs_and_contract<'a>(
    mut json_jobs: Vec<(usize, Box<dyn FnOnce() -> std::io::Result<()> + Send + 'a>)>,
    contract_path: &Path,
    contract_bytes: &str,
    png_output_dir: &Path,
    icons: Option<&HashMap<String, Vec<u8>>>,
) -> std::io::Result<()> {
    // Largest files first so Rayon starts the longest writes immediately.
    json_jobs.sort_by(|a, b| b.0.cmp(&a.0));

    let (json_res, png_res) = rayon::join(
        || json_jobs.into_par_iter().try_for_each(|(_, job)| job()),
        || match icons {
            Some(icons) => write_icons_parallel(png_output_dir, icons),
            None => Ok(()),
        },
    );
    json_res?;
    png_res?;
    // Publish the contract only after every JSON and icon file it describes succeeded.
    fs::write(contract_path, contract_bytes)
}

#[cfg(test)]
mod tests {
    use super::{write_icons_parallel, write_json_array, write_outputs_and_contract};
    use rustc_hash::FxHashMap as HashMap;
    use serde_json::json;
    use std::fs;

    #[test]
    fn writes_empty_array_as_valid_json() {
        let path = std::env::temp_dir().join(format!(
            "scs-parser-empty-array-{}.json",
            std::process::id()
        ));

        let empty: [serde_json::Value; 0] = [];
        write_json_array(&path, &empty).expect("write should succeed");

        let contents = fs::read_to_string(&path).expect("file should be readable");
        assert_eq!(contents, "[]");

        let _ = fs::remove_file(path);
    }

    #[test]
    fn writes_non_empty_array_as_valid_json() {
        let path = std::env::temp_dir().join(format!(
            "scs-parser-non-empty-array-{}.json",
            std::process::id()
        ));

        write_json_array(&path, &[json!({"x": 1}), json!({"x": 2})]).expect("write should succeed");

        let contents = fs::read_to_string(&path).expect("file should be readable");
        let parsed: serde_json::Value = serde_json::from_str(&contents).expect("valid json");
        assert!(parsed.is_array());
        assert_eq!(parsed.as_array().unwrap().len(), 2);

        // Layout must match the chunked pretty-printer: one item per element
        // at indent level 1, fields indented one further level.
        assert!(contents.contains("\n  {\n    \"x\": 1"));
        assert!(contents.contains("\n  },"));
        assert!(contents.ends_with("}\n]\n") || contents.ends_with("}\n]"));

        let _ = fs::remove_file(path);
    }

    #[test]
    fn parallel_icon_writes_are_deterministic_on_case_collisions() {
        let dir =
            std::env::temp_dir().join(format!("scs-parser-icons-case-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mut icons = HashMap::default();
        icons.insert("Test".to_string(), b"UPPER".to_vec());
        icons.insert("test".to_string(), b"lower".to_vec());
        for i in 0..32 {
            icons.insert(format!("icon_{i}"), format!("payload_{i}").into_bytes());
        }

        let expected_last = icons
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("test"))
            .last()
            .map(|(_, v)| v.clone())
            .unwrap();

        for _ in 0..20 {
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            write_icons_parallel(&dir, &icons).unwrap();
            let got = fs::read(dir.join("test.png")).unwrap();
            if dir.join("Test.png").exists() && fs::read(dir.join("Test.png")).unwrap() == got {
                assert_eq!(got, expected_last);
            } else {
                // Case-sensitive filesystem keeps both files distinct.
                assert_eq!(fs::read(dir.join("Test.png")).unwrap(), b"UPPER");
                assert_eq!(got, b"lower");
            }
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn contract_is_not_published_when_a_json_write_fails() {
        let dir =
            std::env::temp_dir().join(format!("scs-parser-contract-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let blocked = dir.join("europe-trafficLanes.json");
        fs::create_dir(&blocked).unwrap();
        let contract = dir.join("europe-rawFacts.json");

        for _ in 0..20 {
            let _ = fs::remove_file(&contract);
            let mut jobs: Vec<(usize, Box<dyn FnOnce() -> std::io::Result<()> + Send>)> =
                Vec::new();
            let blocked_path = blocked.clone();
            jobs.push((
                10,
                Box::new(move || write_json_array(&blocked_path, &[json!({"a": 1})])),
            ));
            for i in 0..8 {
                let p = dir.join(format!("ok-{i}.json"));
                jobs.push((
                    1,
                    Box::new(move || write_json_array(&p, &[json!({"i": i})])),
                ));
            }
            let res = write_outputs_and_contract(jobs, &contract, "{}", &dir, None);
            assert!(res.is_err());
            assert!(
                !contract.exists(),
                "rawFacts.json must not exist after a failed JSON write"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
