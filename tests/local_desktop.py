"""Run after desktop/macos.sh and a desktop debug build with the smoke feature."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
bundle = root / "desktop/target/SideB.app/Contents"
debug = root / "desktop/target/debug"
with tempfile.TemporaryDirectory(prefix="sideb-local-") as tmp:
    work = Path(tmp)
    music = work / "music"
    music.mkdir()
    binaries = work / "MacOS"
    binaries.mkdir()
    for folder in ["Resources", "Frameworks"]:
        (work / folder).symlink_to(bundle / folder)
    for helper in ("sideb-core", "ffmpeg", "ffprobe", "cjxl", "djxl", "jxlinfo", "fpcalc", "siftmesh-node"):
        (binaries / helper).symlink_to(bundle / "MacOS" / helper)
    shutil.copy(debug / "libSideBAudioSmoke.dylib", binaries)
    shutil.copy(debug / "sideb-desktop", binaries / "SideB")
    subprocess.run([binaries / "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anullsrc",
                    "-t", "45", str(music / "silence.flac")], check=True)
    env = dict(os.environ, SIDEB_LOCAL_CHECK=str(music), SIDEB_DATA=tmp)
    subprocess.run([binaries / "SideB"], env=env, check=True, timeout=90)
    data = work / "desktop-test/Local"
    assert (data / "data/sideb.db").exists() and not (data / "active").exists()
