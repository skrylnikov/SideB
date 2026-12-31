"""Bundle macOS runtime tools, rewriting Homebrew dependencies before signing."""
import shutil
import subprocess
import sys
from pathlib import Path

contents = Path(sys.argv[1]).resolve() / "Contents"
resources = contents / "Resources"
frameworks = contents / "Frameworks"
binaries = contents / "MacOS"
copied = {}
resources.mkdir(exist_ok=True)
shutil.copy("../web/public/brand/Manrope-OFL.txt", resources)
(resources / "Fonts").mkdir(exist_ok=True)
shutil.copy("../web/public/brand/Manrope-ExtraBold.ttf", resources / "Fonts")


def run(*args):
    subprocess.run(args, check=True)


def sign(path):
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
                   ("../target/debug/sideb", "sideb-core")]:
    bundle(Path(path), binaries / name)

for script in ["build_lab.py", "compare_audio.py"]:
    (resources / "research").mkdir(exist_ok=True)
    shutil.copyfile("../research/" + script, resources / "research" / script)

# Relocatable python-build-standalone distribution, without development site packages.
prefix = Path(sys.base_prefix)
runtime = resources / "python"
version = f"python{sys.version_info.major}.{sys.version_info.minor}"
(runtime / "bin").mkdir(parents=True, exist_ok=True)
shutil.copy(sys.executable, runtime / "bin/python")
shutil.copytree(prefix / "lib" / version, runtime / "lib" / version, dirs_exist_ok=True,
                ignore=shutil.ignore_patterns("site-packages", "__pycache__", "test", "idlelib", "ensurepip"))
for lib in (prefix / "lib").glob("libpython*.dylib"):
    shutil.copy(lib, runtime / "lib" / lib.name)
site = Path(sys.prefix) / "lib" / version / "site-packages"
for package in site.glob("numpy*"):
    shutil.copytree(package, runtime / "lib" / version / "site-packages" / package.name,
                    dirs_exist_ok=True, ignore=shutil.ignore_patterns("__pycache__", "tests"))
run(runtime / "bin/python", "-IB", "-c", "import numpy, sqlite3")
