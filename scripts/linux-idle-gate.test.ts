// scripts/linux-idle-gate.ts sends keyboard input (wtype) and window commands (swaymsg) with whatever display variables the
// shell holds. A variable pointing at the user's session would put a keypress on his screen, so before any input the gate
// asserts, through `refusal` (lib/headless.ts), that XDG_RUNTIME_DIR, the Wayland socket and SWAYSOCK are all inside its own
// work dir (a sane run is shown by the gate itself in CI; here the refusals, which no real run can show).
import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "node:net";
import { refusal, retryInvalid } from "./lib/headless";


/** A work dir shaped like lib/headless.ts `prepare`'s: `run/` with a real unix socket `wayland-1` and a `sway-ipc.sock` file. */
async function work() {
	const w = mkdtempSync(join(tmpdir(), "gate-guard-"));
	mkdirSync(join(w, "run"));
	await new Promise<void>((ok) => createServer().listen(join(w, "run", "wayland-1"), ok).unref());
	writeFileSync(join(w, "run", "sway-ipc.sock"), "");
	return w;
}

function guard(w: string, env: Record<string, string>) {
	const why = refusal(w, env);
	return { code: why ? 3 : 0, err: why ?? "" };
}

// Incident (#1423, run 50735316364): the bench said NOT A VALID RUN and the gate failed the whole 15 min job on it.
describe("an invalid scenario is measured once more", () => {
	/** `retryInvalid` over a fake bench that exits with the given codes, one per call. */
	const run = async (...codes: number[]) => {
		let attempts = 0;
		const code = await retryInvalid(() => codes[attempts++]!);
		return { code, attempts };
	};
	test("a valid first run is not repeated", async () => expect(await run(0)).toEqual({ code: 0, attempts: 1 }));
	test("an invalid run, then a valid one, passes", async () => expect(await run(4, 0)).toEqual({ code: 0, attempts: 2 }));
	test("two invalid runs end as invalid (4), with no third try", async () => expect(await run(4, 4)).toEqual({ code: 4, attempts: 2 }));
	test("a failure that is not 'invalid' is not repeated", async () => expect(await run(1)).toEqual({ code: 1, attempts: 1 }));
});

// Linux only: unix sockets and /run/user (the Windows job runs the repo scripts too).
describe.skipIf(process.platform !== "linux")("the gate sends input only to its own private display", () => {
	test("its own runtime dir, Wayland socket and sway socket pass", async () => {
		const w = await work();
		expect(guard(w, { XDG_RUNTIME_DIR: join(w, "run"), WAYLAND_DISPLAY: "wayland-1", SWAYSOCK: join(w, "run", "sway-ipc.sock") }).code).toBe(0);
	});
	test("the user's runtime dir is refused with exit 3", async () => {
		const w = await work();
		const r = guard(w, { XDG_RUNTIME_DIR: `/run/user/${process.getuid?.() ?? 1000}`, WAYLAND_DISPLAY: "wayland-1", SWAYSOCK: join(w, "run", "sway-ipc.sock") });
		expect(r.code).toBe(3);
		expect(r.err).toContain("XDG_RUNTIME_DIR");
	});
	test("a Wayland socket that is not inside the runtime dir is refused (an absolute path or a missing socket)", async () => {
		const w = await work();
		const base = { XDG_RUNTIME_DIR: join(w, "run"), SWAYSOCK: join(w, "run", "sway-ipc.sock") };
		expect(guard(w, { ...base, WAYLAND_DISPLAY: "/run/user/1000/wayland-1" }).code).toBe(3);
		expect(guard(w, { ...base, WAYLAND_DISPLAY: "wayland-9" }).code).toBe(3);
		expect(guard(w, base).code).toBe(3);
	});
	test("a SWAYSOCK outside the work dir (the user's sway) is refused", async () => {
		const w = await work();
		const r = guard(w, { XDG_RUNTIME_DIR: join(w, "run"), WAYLAND_DISPLAY: "wayland-1", SWAYSOCK: "/run/user/1000/sway-ipc.1000.1.sock" });
		expect(r.code).toBe(3);
		expect(r.err).toContain("SWAYSOCK");
	});
	test("a runtime dir that merely shares the work dir as a string prefix is refused", async () => {
		const w = await work();
		const r = guard(w, { XDG_RUNTIME_DIR: `${w}run-evil`, WAYLAND_DISPLAY: "wayland-1", SWAYSOCK: join(w, "run", "sway-ipc.sock") });
		expect(r.code).toBe(3);
	});
});
