// Test only the disposable server created here. No existing SideB instance,
// library or owner credentials are used.
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
const root = fileURLToPath(new URL("../", import.meta.url));
export function testLibrary() {
  const dir = mkdtempSync(join(tmpdir(), "sideb-recordings-"));
  const password = randomUUID();
  const server = resolve(
    process.env.SIDEB_TEST_BIN || join(root, "target/debug/sideb"),
  );
  const search = resolve(
    process.env.SIDEB_SIFTMESH_LIBRARY_BIN ||
      join(root, "../SiftMesh/target/release/siftmesh-library"),
  );
  let child;
  async function stop() {
    if (child && child.exitCode === null && !child.signalCode) {
      const done = once(child, "exit");
      child.kill();
      await done;
    }
  }
  async function boot(meshBin, albumSource, embeat) {
    child = spawn(server, [], {
      cwd: dir,
      env: {
        PATH: process.env.PATH,
        HOME: dir,
        SIDEB_PASSWORD: password,
        SIDEB_AUTO_INDEX: "0",
        SIDEB_BIND: "127.0.0.1:0",
        SIDEB_SIFTMESH_LIBRARY_BIN: search,
        SIDEB_SIFTMESH_BIN: meshBin,
        SIDEB_EMBEAT_DB: embeat,
        SIDEB_ALBUM_SOURCE: albumSource,
        SIDEB_DATA: join(dir, "data"),
        SIDEB_MUSIC: join(dir, "music"),
        SIDEB_DOWNLOADS: join(dir, "downloads"),
      },
      stdio: ["ignore", "pipe", "inherit"],
    });
    for await (const line of createInterface({ input: child.stdout })) {
      const url = line.match(/^SideB (http:\/\/127\.0\.0\.1:\d+)$/);
      if (url) return url[1];
    }
    throw Error("SideB did not start");
  }
  function prepare() {
    mkdirSync(join(dir, "web"));
    symlinkSync(
      resolve(process.env.SIDEB_TEST_DIST || join(root, "web/dist")),
      join(dir, "web/dist"),
    );
    mkdirSync(join(dir, "music"));
  }
  async function cleanup() {
    await stop();
    rmSync(dir, { recursive: true, force: true });
  }
  return { dir, password, boot, stop, prepare, cleanup };
}
