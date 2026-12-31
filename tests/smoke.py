"""Run after cargo build and pnpm --dir web run build."""
import os
import sys
import secrets
import subprocess
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix="sideb-") as tmp:
    music = Path(tmp) / "music"
    music.mkdir()
    artists = "--artists" in sys.argv
    for ext in ("mp3", "flac", "m4a"):
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anullsrc",
                        "-t", "25", "-metadata", "artist=" + ({"mp3":"Test;Guest","flac":"Test","m4a":"Test (Feat. Друг)"}[ext] if artists else "Test"), "-metadata",
                        "album=Silence", "-metadata", f"title=Test {ext}",
                        str(music / f"silence.{ext}")], check=True)
    subprocess.run(["ffmpeg","-v","error","-i",str(music / "silence.mp3"),
                    "-f","lavfi","-i","testsrc2=size=320x320:duration=0.04",
                    "-map","0:a","-map","1:v","-c:a","copy","-c:v","mjpeg",
                    "-disposition:v","attached_pic",str(music / "art.mp3")],check=True)
    (music / "art.mp3").replace(music / "silence.mp3")
    env = dict(os.environ, SIDEB_PASSWORD=secrets.token_urlsafe(),
               SIDEB_MUSIC=str(music), SIDEB_DATA=tmp + "/data",
               SIDEB_DOWNLOADS=tmp + "/downloads", SIDEB_BIND="127.0.0.1:0",
               RUTRACKER_COOKIE="")
    with subprocess.Popen(["target/debug/sideb"], cwd=root, env=env,
                          stdout=subprocess.PIPE, text=True) as server:
        try:
            env["SIDEB_TEST_URL"] = server.stdout.readline().strip().split()[1]
            script = "web/artists-smoke.mjs" if artists else "web/smoke.mjs"
            if "--connect" in sys.argv:
                script = "web/connect-smoke.mjs"
            if "--collection" in sys.argv:
                script = "web/collection-smoke.mjs"
            if "--wave" in sys.argv:
                script = "web/wave-controls-smoke.mjs"
            command = ["ios/.build/smoke"] if "--ios" in sys.argv else ["node", script]
            if "--desktop" in sys.argv:
                import ios_audio
                ios_audio.run(env, desktop=True)
                server.terminate()
                server.wait(timeout=10)
                subprocess.run(["desktop/target/debug/sideb-desktop"],
                               env=dict(env, SIDEB_OFFLINE_CHECK="1"), cwd=root,
                               check=True, timeout=20)
            elif "--audio" in sys.argv:
                import ios_audio
                ios_audio.run(env)
            else:
                subprocess.run(command, env=env, cwd=root, check=True)
        finally:
            server.terminate()
