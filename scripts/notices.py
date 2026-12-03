"""Collects the licenses of the bundled libraries. Run in app/: python ../scripts/notices.py <output file>"""
import json
import pathlib
import subprocess
import sys

tree = subprocess.run(
    ["cargo", "tree", "--locked", "--edges", "normal", "--prefix", "none", "--format", "{p}"],
    check=True, capture_output=True, encoding="utf-8",
).stdout
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--locked", "--format-version", "1"],
    check=True, capture_output=True, encoding="utf-8",
).stdout)

out = ["Swiftfind includes these libraries and fonts.\n"]
missing = []
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["source"] is None or (p["name"], "v" + p["version"]) not in used:
        continue
    out.append("=" * 78 + f"\n{p['name']} {p['version']}\nLicense: {p['license'] or 'see below'}\n{p['repository'] or ''}\n")
    root = pathlib.Path(p["manifest_path"]).parent
    files = sorted(
        f for f in root.rglob("*")
        if f.is_file() and f.suffix.lower() in ("", ".md", ".txt")
        and f.name.lower().startswith(("license", "licence", "copying", "notice", "unlicense", "ofl", "ufl"))
    )
    for f in files:
        out.append(f"--- {f.relative_to(root).as_posix()}\n{f.read_text(encoding='utf-8', errors='replace').strip()}\n")
    if not files:
        missing.append(p["name"])
pathlib.Path(sys.argv[1]).write_text("\n".join(out), encoding="utf-8")
print(f"{sum(s.startswith('=') for s in out)} libraries; no license file inside: {', '.join(missing) or 'none'}")
