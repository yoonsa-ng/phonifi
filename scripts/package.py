#!/usr/bin/env python3
"""Pack the last Raspberry Pi build for a release.

    python scripts/package.py OUTPUT_FOLDER

Build first, with paths of this computer kept out of the program; see
scripts/deploy-pi.sh. This refuses a program that still holds one.
"""
import hashlib, io, json, pathlib, re, subprocess, sys, tarfile

root = pathlib.Path(__file__).resolve().parent.parent
target = "aarch64-unknown-linux-gnu"
version = re.search(r'VERSION: &str = "([\d.]+)"', (root / "src/version.rs").read_text("utf-8")).group(1)
program = (root / "target" / target / "release/phoniquiti").read_bytes()
home = str(pathlib.Path.home())
for private in {home, home.replace("\\", "/"), str(root), root.as_posix()}:
    if private.encode() in program:
        sys.exit("the program holds a path of this computer")
if version.encode() not in program:
    sys.exit("the build is of another version")

meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--offline", "--filter-platform", target], cwd=root))
tree = subprocess.check_output(
    ["cargo", "tree", "--locked", "--offline", "--target", target, "-e", "normal", "--prefix", "none", "-f", "{p}"],
    cwd=root, text=True, encoding="utf-8")
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
parts, without = ["Libraries in the program, and their licenses.\n"], []
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["name"] == "phoniquiti" or (p["name"], "v" + p["version"]) not in used:
        continue
    folder = pathlib.Path(p["manifest_path"]).parent
    texts = [f for f in sorted(folder.iterdir())
             if f.is_file() and re.match(r"(licen[sc]e|copying|copyright|notice|unlicense)", f.name, re.I)]
    if not texts:
        without.append(p["name"])
    parts.append(f"\n{'=' * 78}\n{p['name']} {p['version']}: {p['license']}\n{p.get('repository') or ''}\n")
    parts += [f"\n--- {f.name}\n{f.read_text('utf-8', 'replace')}" for f in texts]
print(len(parts), "parts; no license file in:", without or "none")

files = {"phoniquiti": program, "THIRD-PARTY-LICENSES.txt": "".join(parts).replace("\r\n", "\n").encode()}
listed = subprocess.check_output(
    ["git", "ls-files", "README.md", "LICENSE", "docs", "examples", "router", "systemd"], cwd=root, text=True)
for name in listed.split():
    files[name] = subprocess.check_output(["git", "show", f"HEAD:{name}"], cwd=root)

out = pathlib.Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
name = f"phonifi-{version}-linux-arm64"
with tarfile.open(out / f"{name}.tar.gz", "w:gz") as tar:
    for path, data in sorted(files.items()):
        info = tarfile.TarInfo(f"{name}/{path}")
        info.size, info.mode = len(data), 0o755 if path in ("phoniquiti", "router/phoniquiti-gate") else 0o644
        info.mtime = int(subprocess.check_output(["git", "log", "-1", "--format=%ct"], cwd=root))
        tar.addfile(info, io.BytesIO(data))
digest = hashlib.sha256((out / f"{name}.tar.gz").read_bytes()).hexdigest()
(out / f"{name}.tar.gz.sha256").write_bytes(f"{digest}  {name}.tar.gz\n".encode())
print(name, digest)
