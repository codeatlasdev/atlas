// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import type { PtySummary } from "#lib/host.ts";
import type { Tab } from "#lib/stores/workspace.svelte.ts";
import { returnedIn } from "./returned.ts";

const tab = (id: string, over: Partial<Tab> = {}) =>
	({ id, pty: id, kind: "terminal", label: id, ...over }) as Tab;
const pty = (kind: "resume" | "typed" | "none", restored = true) =>
	({ returned: { restored, command: { kind, line: kind === "none" ? "" : "cmd --x" } } }) as PtySummary;

test("only a registered command or the agent's own session is offered to go on", () => {
	const tabs = [
		tab("registered"),
		tab("typed"),
		tab("agent", { agent: "codex", session: "s1" }),
		tab("alive"),
		tab("watched", { watch: { host: "local" } }),
	];
	const got = returnedIn(tabs, {
		registered: pty("resume"),
		typed: pty("typed"),
		agent: pty("typed", false),
		alive: {} as PtySummary,
		watched: pty("resume"),
	});
	expect(got.map((r) => [r.pty, r.how, r.line])).toEqual([
		["registered", "run", "cmd --x"],
		["typed", "none", ""],
		["agent", "session", ""],
	]);
});
