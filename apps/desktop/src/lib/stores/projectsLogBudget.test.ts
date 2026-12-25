// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Alpha.32 audit (memory reports): the log buffer was capped by lines only, so 50,000 lines of 16 KiB (what the
// desktop lets through per line) held about 800 MB per project.
// Dynamic imports on purpose: the Svelte loader of test/setup.ts and the Tauri mocks must exist before these load.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async () => null,
	SERIALIZE_TO_IPC_FN: Symbol("ipc"),
	Channel: class {},
	Resource: class {},
	convertFileSrc: (p: string) => p,
	transformCallback: () => 0,
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async () => () => {},
	once: async () => () => {},
	emit: async () => {},
	emitTo: async () => {},
	TauriEvent: {},
}));
await (await import("../../../test/uiKit.ts")).installUiKit();
const { store } = await import("#lib/stores/projects.svelte.ts");

const BODY = "x".repeat(16 * 1024);
const lines = (from: number, n: number, color = false) =>
	Array.from({ length: n }, (_, i) => ({
		name: "web",
		line: `${color ? "\x1b[31m" : ""}${from + i} ${BODY}`,
		stream: "stdout",
		ts: from + i,
	}));
/** Characters the buffer keeps alive: the text, and the coloured original when there is one. */
const held = (id: string) =>
	store.logs(id).items.reduce((n, l) => n + l.line.length + (l.raw?.length ?? 0), 0);
const LIMIT = 36 * 1024 * 1024; // 32 Mi characters (64 MB of UTF-16) plus the trim slack

test("long lines cannot grow a project's log buffer without bound; the oldest go first", () => {
	store.live.p = { services: [], events: [], logRev: 0, logsLoaded: true };
	for (let i = 0; i < 40; i++) store.apply("p", { t: "logs", lines: lines(i * 100, 100) });
	const ring = store.logs("p");
	expect(held("p")).toBeLessThanOrEqual(LIMIT);
	expect(ring.items.at(-1).ts).toBe(3999);
	expect(ring.items[0].ts).toBe(ring.base);
	expect(ring.length + ring.base).toBe(4000);
});

test("a replayed history and coloured lines count against the same budget", () => {
	store.live.q = { services: [], events: [], logRev: 0, logsLoaded: false, runs: { runs: [] } };
	store.apply("q", { t: "snapshot", services: [], logs: lines(0, 3000, true), events: [] });
	expect(held("q")).toBeLessThanOrEqual(LIMIT);
	expect(store.logs("q").items.at(-1).ts).toBe(2999);
});

test("short lines keep the whole line cap", () => {
	store.live.r = { services: [], events: [], logRev: 0, logsLoaded: true };
	store.apply("r", {
		t: "logs",
		lines: Array.from({ length: 50_000 }, (_, i) => ({
			name: "web",
			line: "ready",
			stream: "stdout",
			ts: i,
		})),
	});
	expect(store.logs("r").length).toBe(50_000);
});
