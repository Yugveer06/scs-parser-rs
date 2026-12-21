"""Prints the licence texts of every Rust crate linked into the release binaries."""

import json
import pathlib
import subprocess

metadata = json.loads(
    subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1"])
)
tree = subprocess.check_output(
    ["cargo", "tree", "--locked", "--edges", "normal", "--prefix", "none", "--format", "{p}"],
    text=True,
)
linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line}

print("# Rust crate licences")
for package in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
    if package["source"] is None or (package["name"], f"v{package['version']}") not in linked:
        continue
    print(f"\n## {package['name']} {package['version']} ({package['license']})\n")
    folder = pathlib.Path(package["manifest_path"]).parent
    files = sorted(
        file
        for pattern in ("LICEN[CS]E*", "COPYING*", "NOTICE*")
        for file in folder.glob(pattern)
        if file.is_file()
    )
    if not files:
        print(f"No licence file in the crate. See {package['repository']}")
    for file in files:
        print(f"```text\n{file.read_text(encoding='utf-8', errors='replace').strip()}\n```\n")
