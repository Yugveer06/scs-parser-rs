# scs-parser

[![CI](https://github.com/Yugveer06/scs-parser-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/Yugveer06/scs-parser-rs/actions/workflows/ci.yml)

A command-line tool that reads the `.scs` archives of Euro Truck Simulator 2 and
American Truck Simulator and writes the map as JSON: roads, prefabs, cities,
companies, signs, ferries and more. Map icons are written as PNG files.

It is a fast Rust port of the parser in
[truckermudgeon/maps](https://github.com/truckermudgeon/maps), with support for
map mods such as ProMods and extra lane-level data.

No game data is included. You need your own installed copy of the game.

## Install

Download the archive for your system from the
[latest release](https://github.com/Yugveer06/scs-parser-rs/releases/latest) and
extract it. The programs are not signed, so Windows or macOS may show a warning.
The Linux build needs glibc 2.39 or newer (Ubuntu 24.04).

To build it yourself you need Rust and a C/C++ compiler:

```sh
cargo build --release
```

## Use

```sh
# Base game with map DLCs
scs-parser -g "<game folder>" --includeDlc -o "<output folder>"

# With map mods
scs-parser -g "<game folder>" -m "<mods folder>" --includeDlc -o "<output folder>"
```

The game folder is the one that contains `base.scs`. `-m` loads every `.scs` and
`.zip` file in the mods folder, so keep only the mods you want in it.

| Option | What it does |
|---|---|
| `--includeDlc` | Also read the DLC archives |
| `--onlyDefs` | Only read the definition files, not the map |
| `--dryRun` | Parse without writing files |
| `--timing` | Print how long each step took |

A full ETS2 or ATS parse with all DLCs writes about 1.5 GB, uses around 7 to 8 GB
of memory, and takes about 45 seconds on a fast SSD with enough free memory
(around 2 minutes with heavy map mods like ProMods, writing about 2.1 GB).

`inspect_archive` lists the files in an archive or prints one of them:

```sh
inspect_archive "<archive.scs>" --read "def/city.sii"
```

## Output

Files are named after the map: `europe-*.json` for ETS2 and `usa-*.json` for ATS.
Each holds one array. A road looks like this:

```json
{
  "uid": "2935de00009cbe",
  "type": 3,
  "x": -46797.15234375,
  "y": -8170.123046875,
  "dlcGuard": 0,
  "roadLookToken": "look6",
  "startNodeUid": "2935deb5c09cb2",
  "endNodeUid": "2935defe009cbf",
  "railings": [],
  "length": 97.3407974243164,
  "sectorX": -12,
  "sectorY": -3
}
```

Positions are game coordinates, not latitude and longitude. The main files are
`nodes`, `roads`, `prefabs`, `prefabDescriptions`, `cities`, `companies`, `pois`,
`signs`, `ferries` and `mapAreas`. The `*Details` files hold every decoded field
of an item, and `rawFacts.json` lists the version and the fields a reader can rely on.

## Supported versions

Tested with game version 1.62 and ProMods Europe 2.85. Map sectors up to format 907
can be read. If a game update raises that format, the parser stops with an error
instead of writing a map with holes.

## Known limits

- When several archives define the same thing, the last file name in alphabetical
  order wins, and mods win over the game. The game itself may choose differently.
- Some ProMods icons are in a format that is not supported yet. They are skipped.
- Windows and Linux output can differ in the last digit of some rotations.

Two runs on the same files must give byte-identical output. If they do not, please
open an issue.

## Licence

GPL-3.0-or-later, see [LICENSE](LICENSE). This is a derivative of
[truckermudgeon/maps](https://github.com/truckermudgeon/maps), made from the
[ETS2LA/maps](https://github.com/ETS2LA/maps) fork and changed and extended in 2026.
The file format notes by [sk-zk](https://github.com/sk-zk/map-docs) and
[dariowouters](https://github.com/dariowouters/ts-map) helped a lot.
See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) for the bundled C and C++ libraries.

This project is not affiliated with SCS Software or the ProMods team.
