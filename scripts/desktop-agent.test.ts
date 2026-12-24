// desktop-agent.ts and desktop-lab.ts run for real in a skeleton checkout with fake tools.
// Incident (three agent instances started together; one window showed on the user's built-in display): starts must be
// serialized. The lock lives in `atlas desktop --agent` (desktop_agent.rs `StartLock`, flock on <tmp>/atlas-agent.lock);
// the wrapper must reach the app only through that command, never launch the bundle itself. Debug builds make the app
// only: a DMG makes Tauri's bundle_dmg.sh open Finder on the user's screen (see no-dmg.test.ts).
import { afterEach, describe, expect, test } from "bun:test";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const dirs: string[] = [];
afterEach(() => {
	for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const APP = process.platform === "linux" ? "target/debug/atlas-desktop" : "target/debug/bundle/macos/Atlas.app/Contents/MacOS/atlas-desktop";

/** A checkout holding the two scripts; every tool they call appends its argv to `log`. */
function checkout(tools: Record<string, string>) {
	const root = mkdtempSync(join(tmpdir(), "desktop-agent-"));
	dirs.push(root);
	for (const f of ["desktop-agent.ts", "desktop-lab.ts", "lib/proc.ts"]) cpSync(join(import.meta.dir, f), join(root, "scripts", f), { recursive: true });
	mkdirSync(join(root, "apps/desktop"), { recursive: true });
	for (const [path, body] of Object.entries(tools)) {
		mkdirSync(dirname(join(root, path)), { recursive: true });
		writeFileSync(join(root, path), `#!/bin/sh\necho "${path.split("/").pop()} $*" >> "${root}/log"\n${body}\n`);
		chmodSync(join(root, path), 0o755);
	}
	return {
		run(script: string, ...args: string[]) {
			const p = Bun.spawnSync([process.execPath, join(root, "scripts", script), ...args], {
				env: { ...process.env, PATH: `${root}/bin:/usr/bin:/bin` },
			});
			const log = existsSync(join(root, "log")) ? readFileSync(join(root, "log"), "utf8").trim().split("\n") : [];
			return { code: p.exitCode, log };
		},
	};
}

// Fake tools are `sh` files, which Windows cannot exec; Atlas Desktop agent instances exist on macOS and Linux only.
describe.skipIf(process.platform === "win32")("desktop:agent and desktop:lab", () => {
	test("a missing app is built app-only, then started only by `atlas desktop --agent`", () => {
		const r = checkout({ "target/debug/atlas": "", "bin/bun": "", [APP]: "" });
		const { code, log } = r.run("desktop-agent.ts", "--name", "n");
		expect(code).toBe(0);
		expect(log.at(-1)).toBe("atlas desktop --agent --name n");
		expect(log).not.toContain("atlas-desktop ");
		for (const line of log.filter((l) => l.startsWith("bun "))) expect(line).toMatch(/^bun run desktop:build:(app|debug)$/);
	});

	test("the lab stops its instance when Vite ends by itself", () => {
		const r = checkout({
			"target/debug/atlas": `case "$*" in *--stop*) ;; *) echo "atlas-agent ready ATLAS_DEBUG_SOCK=/tmp/s";; esac`,
			"bin/bun": "",
			"bin/bunx": "exit 6",
			[APP]: "",
		});
		const { code, log } = r.run("desktop-lab.ts", "--name", "n");
		expect(code).toBe(6);
		expect(log.at(-1)).toBe("atlas desktop --agent --stop --name n");
	});

	test.each(["--name", "--port"])("`desktop:lab %s` without a value stops instead of starting a nameless instance", (flag) => {
		const r = checkout({ "target/debug/atlas": "", "bin/bun": "" }).run("desktop-lab.ts", flag);
		expect(r.code).toBe(2);
		expect(r.log).toEqual([]);
	});

	test("the CLI start takes the lock before it creates a display (source guard)", () => {
		const rs = readFileSync(join(import.meta.dir, "../crates/atlas-cli/src/commands/desktop_agent.rs"), "utf8");
		const start = rs.slice(rs.indexOf("pub fn start("));
		expect(start.indexOf("StartLock::acquire")).toBeGreaterThan(-1);
		expect(start.indexOf("StartLock::acquire")).toBeLessThan(start.indexOf("cmd.spawn()") > -1 ? start.indexOf("cmd.spawn()") : start.indexOf(".spawn()"));
	});
});
