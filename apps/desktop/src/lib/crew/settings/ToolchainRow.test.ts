// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../../../../testdata/crew/crew_toolchain.json" with { type: "json" };

// A crew server's Rust toolchain row, against the real `ToolchainRow`, `CrewToolchain` and `hostCall`. Only the Tauri
// boundary is stubbed: hostd answers `crew_toolchain_status` with what a real hostd wrote (`crew_toolchain.json`), and
// the install streams lines on `crew://install-line`.
type Call = { cmd: string; args: Record<string, unknown> };
const calls: Call[] = [];
let status: unknown = fixture.none;
let syncError: string | null = null;
let lineHandler;
let hold: Promise<void> | undefined;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		if (cmd === "host_call") {
			calls.push({ cmd: args.cmd, args: args.args });
			if (status instanceof Error) throw status.message;
			return status;
		}
		calls.push({ cmd, args });
		if (cmd === "crew_toolchain_sync") {
			await hold;
			for (const line of ["step: toolchain", "Installing Rust 1.100.0"])
				lineHandler?.({ payload: { line, is_err: false } });
			if (syncError) throw syncError;
			status = fixture.met;
		}
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, cb) => {
		if (name === "crew://install-line") lineHandler = cb;
		return () => {};
	},
}));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Spinner", "TextField");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ToolchainRow } = await import("./ToolchainRow.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const HOST = "ssh:atlas-crew@srv";
let done: (() => void) | undefined;
beforeEach(() => {
	calls.length = 0;
	status = fixture.none;
	syncError = null;
	lineHandler = undefined;
	hold = undefined;
});
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

async function render(admin = { target: "ubuntu@srv", port: 2222, identity: "/k/id" }) {
	crew.servers = [{ key: HOST, name: "srv", admin, crewmates: [], ok: true }];
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ToolchainRow, { target, props: { hostKey: HOST } }));
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}
const button = (t, label) => [...t.querySelectorAll("button")].find((b) => b.textContent.trim() === label);

describe("the Rust toolchain row on a crew server's settings", () => {
	test("reads hostd's status without ssh, says what the project pins and lacks, and offers Install", async () => {
		const t = await render();
		expect(calls).toEqual([{ cmd: "crew_toolchain_status", args: { host: HOST } }]);
		expect(t.textContent).toContain("Rust toolchain");
		expect(t.textContent).toContain("Nothing installed yet");
		expect(t.querySelector('[data-testid="crew-toolchain-pin"]').textContent).toContain(
			"Rust 1.100.0 is not installed",
		);
		expect(button(t, "Install 1.100.0").disabled).toBe(false);
	});

	test("a channel without its component and target names exactly those", async () => {
		status = fixture.partial;
		const t = await render();
		expect(t.textContent).toContain("Installed: 1.100.0-x86_64-unknown-linux-gnu");
		expect(t.querySelector('[data-testid="crew-toolchain-pin"]').textContent).toContain(
			"Rust 1.100.0 lacks clippy, aarch64-apple-darwin",
		);
	});

	test("Install sends the pin's names and the admin address, streams the log and reads the status again", async () => {
		const t = await render();
		button(t, "Install 1.100.0").click();
		await settle();
		const sync = calls.find((c) => c.cmd === "crew_toolchain_sync");
		expect(sync.args).toEqual({
			target: "ubuntu@srv",
			port: 2222,
			identity: "/k/id",
			channel: "1.100.0",
			components: ["rustfmt", "clippy"],
			targets: ["aarch64-apple-darwin"],
		});
		expect(t.querySelector("pre.log").textContent).toBe("Installing Rust 1.100.0");
		// Read again after the install: met, so no Install button.
		expect(calls.at(-1)).toEqual({ cmd: "crew_toolchain_status", args: { host: HOST } });
		expect(t.querySelector('[data-testid="crew-toolchain-pin"]').textContent).toContain(
			"Rust 1.100.0 is ready for crewmates",
		);
		expect(button(t, "Install 1.100.0")).toBeUndefined();
	});

	test("a sudo that wants a password asks for it and sends it with the next try", async () => {
		syncError = "sudo asks for a password";
		const t = await render();
		button(t, "Install 1.100.0").click();
		await settle();
		expect(t.querySelector('[role="alert"]').textContent).toContain("asks for a password");
		const input = t.querySelector('input[aria-label="Sudo password"]');
		expect(input).not.toBeNull();
		input.value = "hunter2";
		input.dispatchEvent(new Event("input", { bubbles: true }));
		await settle();
		syncError = null;
		button(t, "Install 1.100.0").click();
		await settle();
		const sync = calls.filter((c) => c.cmd === "crew_toolchain_sync");
		expect(sync[0].args.sudoPassword).toBeUndefined();
		expect(sync[1].args.sudoPassword).toBe("hunter2");
	});

	test("nothing is shown on a server with no shared home, or an older one that does not know the command", async () => {
		status = fixture.not_isolated;
		let t = await render();
		expect(t.querySelector('[data-testid="crew-toolchain"]')).toBeNull();
		done();
		status = new Error("unknown command");
		t = await render();
		expect(t.querySelector('[data-testid="crew-toolchain"]')).toBeNull();
	});

	// Two pins used to spin together: with both Install buttons turning into "Installing…" you could not tell which
	// of them was running.
	test("only the pin being installed says Installing; the other keeps its name", async () => {
		const second = { ...fixture.none.projects[0], file: "other/rust-toolchain.toml", channel: "1.90.0" };
		status = { ...fixture.none, projects: [...fixture.none.projects, second] };
		let release;
		hold = new Promise((r) => (release = r));
		const t = await render();
		button(t, "Install 1.100.0").click();
		await settle();
		expect(button(t, "Installing…")).toBeDefined();
		expect(
			[...t.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Installing…"),
		).toHaveLength(1);
		expect(button(t, "Install 1.90.0")).toBeDefined();
		release();
		await settle();
	});
});
