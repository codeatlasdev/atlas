// desktop-dev.ts runs for real in a skeleton checkout and home, with a fake `cargo` that records what the app would get.
// Incident (maintainer, 2026-12-31): opening Atlas Dev from an agent took a hand-written shell script, because the command
// opened the real ~/.atlas under the installed app and passed the agent's own environment on.
import { afterEach, describe, expect, test } from "bun:test";
import { chmodSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const dirs: string[] = [];
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const freePort = () =>
  new Promise<number>((done) => {
    const s = createServer().listen(0, "127.0.0.1", () => {
      const { port } = s.address() as { port: number };
      s.close(() => done(port));
    });
  });

async function checkout(port?: number) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "desktop-dev-")));
  dirs.push(root);
  const put = (path: string, body: string, mode = 0o644) => {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), body);
    chmodSync(join(root, path), mode);
  };
  for (const f of ["desktop-dev.ts", "lib/proc.ts"]) cpSync(join(import.meta.dir, f), join(root, "scripts", f), { recursive: true });
  put("crates/atlas-desktop/tauri.conf.json", JSON.stringify({ build: { devUrl: `http://localhost:${port ?? (await freePort())}` } }));
  put("bin/bun", "#!/bin/sh\nexit 0\n", 0o755);
  put("bin/cargo", `#!/bin/sh\n[ "$1" = tauri ] && env > "${root}/env"\nexit 0\n`, 0o755);
  put("home/.atlas/desktop/projects.json", '["mine"]');
  put("home/.gitconfig", "[user]");
  return {
    home: join(root, "home"),
    async run(...args: string[]) {
      rmSync(join(root, "env"), { force: true });
      const p = Bun.spawn([process.execPath, join(root, "scripts/desktop-dev.ts"), ...args], {
        env: { PATH: `${root}/bin:/usr/bin:/bin`, HOME: join(root, "home"), CLAUDECODE: "1", OMPCODE: "1", CI: "true", ATLAS_HOSTD_DIR: "/elsewhere" },
        stdout: "pipe",
        stderr: "pipe",
      });
      const [out, err, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
      const text = existsSync(join(root, "env")) ? readFileSync(join(root, "env"), "utf8") : undefined;
      return { out, err, code, env: text && Object.fromEntries(text.split("\n").map((l) => [l.split("=")[0], l.slice(l.indexOf("=") + 1)])) };
    },
  };
}

// Fake tools are `sh` files, which Windows cannot exec.
describe.skipIf(process.platform === "win32")("bun run desktop:dev", () => {
  test("opens beside the installed Atlas: its own state, the rest of the home, and no mark of the agent that ran it", async () => {
    const c = await checkout();
    const { code, env } = await c.run();
    expect(code).toBe(0);
    const dev = join(c.home, ".atlas-dev");
    expect(env).toMatchObject({ HOME: dev, ATLAS_HOSTD_DIR: join(dev, ".atlas/dev"), ATLAS_DEBUG_SOCK: join(c.home, ".atlas/desktop-debug.sock") });
    for (const mark of ["CLAUDECODE", "OMPCODE", "CI"]) expect(env).not.toHaveProperty(mark);
    expect(readFileSync(join(dev, ".gitconfig"), "utf8")).toBe("[user]");
    expect(lstatSync(join(dev, ".atlas")).isSymbolicLink()).toBe(false);

    // What the dev app keeps survives the next start and never reaches the installed app.
    const projects = join(dev, ".atlas/desktop/projects.json");
    expect(readFileSync(projects, "utf8")).toBe('["mine"]');
    writeFileSync(projects, '["dev"]');
    await c.run();
    expect(readFileSync(projects, "utf8")).toBe('["dev"]');
    expect(readFileSync(join(c.home, ".atlas/desktop/projects.json"), "utf8")).toBe('["mine"]');

    await c.run("--fresh");
    expect(existsSync(projects)).toBe(false);
    expect(existsSync(join(c.home, ".gitconfig"))).toBe(true);
  });

  test("--real-home uses the real state, and refuses --fresh, which would delete it", async () => {
    const c = await checkout();
    expect((await c.run("--real-home")).env).toMatchObject({ HOME: c.home });
    expect((await c.run("--real-home", "--fresh")).code).toBe(2);
    expect(existsSync(join(c.home, ".atlas/desktop/projects.json"))).toBe(true);
  });

  test("--dry-run --json says what would run and changes nothing", async () => {
    const c = await checkout();
    const { out, env } = await c.run("--dry-run", "--json");
    expect(JSON.parse(out)).toMatchObject({ ownState: true, home: join(c.home, ".atlas-dev") });
    expect(env).toBeUndefined();
    expect(existsSync(join(c.home, ".atlas-dev"))).toBe(false);
  });

  test("a second one says the first is open instead of failing inside Vite", async () => {
    const s = createServer();
    await new Promise<void>((done) => s.listen(0, "127.0.0.1", done));
    const c = await checkout((s.address() as { port: number }).port);
    const { code, err, env } = await c.run();
    s.close();
    expect(code).toBe(1);
    expect(err).toContain("already open");
    expect(env).toBeUndefined();
  });
});
