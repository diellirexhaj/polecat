"""Collects the licences of everything that is compiled into the program, into THIRD-PARTY.md.

    python tools/licences.py
"""
import hashlib
import json
import subprocess
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGETS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin", "wasm32-unknown-unknown"]


def used():
    """Packages in the program itself, without tools that only help to build or test it."""
    found = {}
    for t in TARGETS:
        meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", t], cwd=ROOT, capture_output=True, check=True, encoding="utf-8").stdout)
        packages = {p["id"]: p for p in meta["packages"]}
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        todo = [i for i, p in packages.items() if p["name"] == "polecat"]
        seen = set()
        while todo:
            i = todo.pop()
            if i in seen:
                continue
            seen.add(i)
            for d in nodes[i]["deps"]:
                if any(k["kind"] is None for k in d["dep_kinds"]):
                    todo.append(d["pkg"])
        found.update({i: packages[i] for i in seen if packages[i]["source"]})
    return sorted(found.values(), key=lambda p: (p["name"], p["version"]))


def main():
    texts, owners, missing = {}, defaultdict(list), []
    packages = used()
    for p in packages:
        folder = Path(p["manifest_path"]).parent
        files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "UNLICENSE", "NOTICE"))]
        # With a choice of licences the MIT text is enough, it is the shortest.
        mit = [f for f in files if "MIT" in f.name.upper()]
        if "MIT" in (p["license"] or "") and " AND " not in p["license"] and mit:
            files = mit
        if not files:
            missing.append(p)
        for f in files:
            t = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            k = hashlib.sha256(" ".join(t.split()).encode()).hexdigest()
            texts[k] = t
            owners[k].append(f"{p['name']} {p['version']}")
    out = ["# Other people's work in Polecat", "", f"The program contains {len(packages)} open source packages. Thank you.", "", "| Package | Licence | Source |", "|---|---|---|"]
    out += [f"| {p['name']} {p['version']} | {p['license'] or 'see text'} | {p['repository'] or ''} |" for p in packages]
    out += ["", "The fonts Inter and Hack have their licences in `crates/app/assets`.", "", "## Texts", ""]
    for k in sorted(texts, key=lambda k: owners[k][0]):
        out += [f"### {', '.join(owners[k])}", "", "```text", texts[k].replace("```", "'''"), "```", ""]
    if missing:
        out += ["### Without a text of their own", "", "These packages name their licence but contain no text: " + ", ".join(f"{p['name']} {p['version']} ({p['license']})" for p in missing) + ".", ""]
    (ROOT / "THIRD-PARTY.md").write_text("\n".join(out), encoding="utf-8", newline="\n")
    kinds = defaultdict(int)
    for p in packages:
        kinds[p["license"]] += 1
    print(len(packages), "packages,", len(texts), "texts,", len(missing), "without text")
    for k, n in sorted(kinds.items(), key=lambda x: -x[1]):
        print(f"  {n:4} {k}")


main()
