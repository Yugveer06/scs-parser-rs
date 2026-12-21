// Reads any SCS HashFS v1/v2 or ZIP
// archive, walks the directory tree, and optionally prints one file's bytes.
//
//   cargo run --release --bin inspect_archive -- <archive> [--dir <path>] [--read <path>] [--hex <path>]

use scs_parser::archive;
use std::path::Path;

fn walk(entries: &archive::Entries, path: &str) {
    let Some(dir) = entries.get_directory(path) else {
        return;
    };
    let mut files = dir.files.clone();
    files.sort();
    for f in files {
        let full = if path.is_empty() {
            f.clone()
        } else {
            format!("{path}/{f}")
        };
        println!("{full}");
    }
    let mut subdirs = dir.subdirectories.clone();
    subdirs.sort();
    for sub in subdirs {
        let full = if path.is_empty() {
            sub.clone()
        } else {
            format!("{path}/{sub}")
        };
        walk(entries, &full);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: inspect_archive <archive> [--dir <path>] [--read <path>] [--hex <path>]");
        std::process::exit(2);
    }
    let path = Path::new(&args[1]);
    let entries = archive::open_archive(path).expect("open archive");
    println!("# salt {}", entries.salt);

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" => {
                i += 1;
                let target = args.get(i).expect("missing directory path");
                let dir = entries
                    .get_directory(target)
                    .unwrap_or_else(|| panic!("dir not found: {target}"));
                let mut files = dir.files.clone();
                files.sort();
                let mut subdirs = dir.subdirectories.clone();
                subdirs.sort();
                eprintln!(
                    "# {target}: {} files, {} subdirs",
                    files.len(),
                    subdirs.len()
                );
                for f in files {
                    println!("{f}");
                }
                for d in subdirs {
                    println!("{d}/");
                }
            }
            "--read" | "--hex" => {
                let mode = args[i].clone();
                i += 1;
                let target = args.get(i).expect("missing file path");
                let file = entries.get_file(target).expect("file not found");
                let data = file.read().expect("read file");
                eprintln!("# {target}: {} bytes", data.len());
                if mode == "--read" {
                    match std::str::from_utf8(&data) {
                        Ok(text) => print!("{text}"),
                        Err(_) => {
                            let head = data
                                .iter()
                                .take(1024)
                                .map(|b| format!("{b:02x}"))
                                .collect::<String>();
                            println!("{head}");
                        }
                    }
                } else {
                    for (n, chunk) in data.chunks(16).take(64).enumerate() {
                        let hex = chunk
                            .iter()
                            .map(|b| format!("{b:02x} "))
                            .collect::<String>();
                        let ascii = chunk
                            .iter()
                            .map(|&b| {
                                if (0x20..0x7f).contains(&b) {
                                    b as char
                                } else {
                                    '.'
                                }
                            })
                            .collect::<String>();
                        println!("{:08x}  {hex:<48}  {ascii}", n * 16);
                    }
                }
            }
            other => {
                eprintln!("unknown arg {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    eprintln!(
        "# {} directories, {} files",
        entries.directories.len(),
        entries.files.len()
    );
    if entries.get_directory("").is_none() {
        eprintln!("# no root directory entry");
        let mut dirs: Vec<_> = entries.directories.values().collect();
        dirs.sort_by_key(|d| d.hash);
        for d in dirs {
            println!(
                "dir {:016x}: files={:?} subdirs={:?}",
                d.hash, d.files, d.subdirectories
            );
        }
    }
    walk(&entries, "");
}
