"""Bundle macOS runtime tools, rewriting Homebrew dependencies before signing."""
import os
import plistlib
import re
import shutil
import subprocess
import sys
from pathlib import Path

contents = Path(sys.argv[1]).resolve() / "Contents"
resources = contents / "Resources"
frameworks = contents / "Frameworks"
binaries = contents / "MacOS"
copied = {}
identity = os.getenv("SIDEB_IDENTITY")
resources.mkdir(exist_ok=True)
shutil.copy("../web/public/brand/Manrope-OFL.txt", resources)
(resources / "Fonts").mkdir(exist_ok=True)
shutil.copy("../web/public/brand/Manrope-ExtraBold.ttf", resources / "Fonts")


def run(*args):
    subprocess.run(args, check=True)


def sign(path):
    if identity:
        run("codesign", "--force", "--options", "runtime", "--timestamp", "--sign", identity, path)
    else:
        run("codesign", "--force", "--sign", "-", path)


def bundle(source, target):
    source = source.resolve(strict=True)
    if target in copied:
        assert copied[target] == source, target
        return
    copied[target] = source
    shutil.copyfile(source, target)
    target.chmod(0o755)
    options = []
    if target.parent == frameworks:
        options.extend(["-id", "@loader_path/" + target.name])
    for row in subprocess.check_output(["otool", "-L", source], text=True).splitlines()[1:]:
        dep = row.strip().split(" (compatibility")[0]
        if dep.startswith(("/System/", "/usr/lib/")) or Path(dep).resolve() == source:
            continue
        resolved = source.parent.parent / "lib" / Path(dep).name if dep.startswith("@rpath/") else Path(dep)
        if resolved.resolve() == source:
            continue
        if not resolved.is_absolute():
            raise ValueError(f"Unresolved dependency {dep} in {source}")
        lib = frameworks / Path(dep).name
        bundle(resolved, lib)
        options.extend(["-change", dep, "@loader_path/../Frameworks/" + lib.name])
    if options:
        run("install_name_tool", *options, target)
    sign(target)


for name in ["ffmpeg", "ffprobe", "cjxl", "djxl", "jxlinfo"]:
    bundle(Path(shutil.which(name)), binaries / name)
for path, name in [(shutil.which("fpcalc") or "../data/bin/fpcalc", "fpcalc"),
                   ("../../SiftMesh/target/release/siftmesh-node", "siftmesh-node"),
                   ("../../SiftMesh/target/release/siftmesh-library", "siftmesh-library"),
                   (f"../target/{sys.argv[2]}/sideb", "sideb-core")]:
    bundle(Path(path), binaries / name)

for script in ["build_lab.py", "compare_audio.py"]:
    (resources / "research").mkdir(exist_ok=True)
    shutil.copyfile("../research/" + script, resources / "research" / script)

for keg in {source.parent.parent for source in copied.values()}:
    if keg.parent.parent.name != "Cellar":
        continue
    notices = resources / "Licenses" / keg.parent.name / keg.name
    for path in keg.iterdir():
        if path.is_file() and path.name.upper().startswith(("LICENSE", "COPYING", "NOTICE")):
            notices.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, notices / path.name)

# Relocatable python-build-standalone distribution, without development site packages.
prefix = Path(sys.base_prefix)
runtime = resources / "python"
version = f"python{sys.version_info.major}.{sys.version_info.minor}"
(runtime / "bin").mkdir(parents=True, exist_ok=True)
shutil.copy(sys.executable, runtime / "bin/python")
shutil.copytree(prefix / "lib" / version, runtime / "lib" / version, dirs_exist_ok=True,
                ignore=shutil.ignore_patterns("site-packages", "__pycache__", "test", "idlelib", "ensurepip"))
for lib in (prefix / "lib").glob("libpython*.dylib"):
    target = runtime / "lib" / lib.name
    shutil.copy(lib, target)
    run("install_name_tool", "-id", "@loader_path/" + lib.name, target)
    if not identity:
        sign(target)
for config in (runtime / "lib" / version).glob("_sysconfigdata_*.py"):
    config.write_text(config.read_text().replace(str(prefix), "/usr/local"))
site = Path(sys.prefix) / "lib" / version / "site-packages"
for package in site.glob("numpy*"):
    shutil.copytree(package, runtime / "lib" / version / "site-packages" / package.name,
                    dirs_exist_ok=True, ignore=shutil.ignore_patterns("__pycache__", "tests"))
python_code = [runtime / "bin/python", *runtime.rglob("*.dylib"), *runtime.rglob("*.so")]
if identity:
    for path in python_code:
        sign(path)
sign(frameworks / "libSideBAudio.dylib")
run(runtime / "bin/python", "-IB", "-c", "import numpy, sqlite3")

# Homebrew bottles may require a newer macOS than the app. Sparkle uses this floor too.
plist = contents / "Info.plist"
info = plistlib.loads(plist.read_bytes())
objects = [*binaries.iterdir(), *frameworks.glob("*.dylib"), *python_code]
loads = subprocess.check_output(["otool", "-arch", "arm64", "-l", *objects], text=True)
minimum = re.findall(r"^\s*minos ([\d.]+)", loads, re.MULTILINE)
minimum.append(info["LSMinimumSystemVersion"])
info["LSMinimumSystemVersion"] = max(minimum, key=lambda v: tuple(map(int, v.split("."))))
plist.write_bytes(plistlib.dumps(info))
if identity:
    for path in objects:
        if os.fsencode(Path.home()) + b"/" in path.read_bytes():
            raise ValueError(f"Local home path in {path.name}")
