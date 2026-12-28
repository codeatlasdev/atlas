// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import report from "../__fixtures__/machine-why.json";

const calls = [];
let reply = () => report;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push([cmd, args]);
		if (cmd === "machine_why") return reply();
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

await (await import("../../../test/uiKit.ts")).useRealKit("Button");
const { flushSync, mount, unmount } = await import("svelte");
const { machine } = await import("./machine.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { overwriteGetLocale, getLocale } = await import("#lib/paraglide/runtime.js");
const { default: Section } = await import("./PressureSection.svelte");

const english = getLocale;
let done;
afterEach(() => {
	done?.();
	done = undefined;
	overwriteGetLocale(english);
	machine.why = null;
	machine.whyFailed = false;
	reply = () => report;
	calls.length = 0;
});

function show() {
	const target = document.body.appendChild(document.createElement("div"));
	const app = mount(Section, { target });
	flushSync();
	done = () => (unmount(app), target.remove());
	return target;
}
const text = (t) => t.textContent.replace(/\s+/g, " ").trim();
const said = (t) => t.querySelector('[role="status"], [role="alert"]');
const stops = (t) => [...t.querySelectorAll("button[aria-label]")].map((b) => b.getAttribute("aria-label"));
const settle = async () => {
	for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
	flushSync();
};

const STATES = [
	[
		"loading",
		null,
		false,
		"status",
		"Reading what is using this computer",
		"Lendo o que está usando este computador",
	],
	["error", null, true, "alert", "Atlas could not read", "O Atlas não conseguiu ler"],
	["no data", { short: null, known: false, owners: [] }, false, "status", "does not say", "não informa"],
	["all good", { short: null, known: true, owners: [] }, false, "status", "All good", "Tudo certo"],
	[
		"memory short",
		report,
		false,
		"status",
		"short of memory. omp is using the most",
		"pouca memória. omp é quem mais",
	],
];
for (const [name, why, failed, role, en, pt] of STATES)
	for (const [locale, words] of [
		["en", en],
		["pt-BR", pt],
	])
		test(`the ${name} state says so in ${locale}, announced to a screen reader`, () => {
			overwriteGetLocale(() => locale);
			machine.why = why;
			machine.whyFailed = failed;
			const t = show();
			expect(said(t).getAttribute("role")).toBe(role);
			expect(text(said(t))).toContain(words);
			expect(t.querySelector("section").getAttribute("aria-label")).not.toBe("");
		});

test("a sentence comes first, then the owners; Stop is only on what Atlas started and can end", () => {
	machine.why = report;
	ws.doc.tabs = [{ id: "tab-1", pty: "pty-1", worktreeId: "w", groupId: "g", kind: "terminal" }];
	const t = show();
	expect([...t.querySelectorAll("li .name")].map(text)).toEqual([
		"omp",
		"web",
		"chrome",
		"guessed",
		"Xcode",
		"Atlas",
	]);
	expect(stops(t)).toEqual(["Stop omp", "Stop web"]);
});

test("Atlas itself is never said to be outside Atlas, and has nothing to close", () => {
	const atlas = { ...report.owners.at(-1), kind: "atlas", name: "Atlas", outside: false, project: null };
	machine.why = { short: null, known: true, owners: [atlas] };
	const t = show();
	expect([...t.querySelectorAll("li .name")].map(text)).toEqual(["Atlas"]);
	expect(text(t)).not.toContain("outside Atlas");
});

test("twenty owners show the heaviest and the rest one press away", () => {
	const owners = Array.from({ length: 20 }, (_, i) => ({ ...report.owners[4], name: `p${i}` }));
	machine.why = { short: null, known: true, owners };
	const t = show();
	expect(t.querySelectorAll("li .name")).toHaveLength(5);
	const more = [...t.querySelectorAll("button")].find((b) => b.textContent.includes("15"));
	more.click();
	flushSync();
	expect(t.querySelectorAll("li .name")).toHaveLength(20);
});

test("Stop asks first, and stops only after a yes", async () => {
	machine.why = report;
	ws.doc.tabs = [];
	const t = show();
	// The terminal has no tab here: only the service can be stopped.
	expect(stops(t)).toEqual(["Stop web"]);
	const press = async (answer) => {
		t.querySelector("button[aria-label]").click();
		await settle();
		expect(calls.filter(([c]) => c === "service_cmd")).toEqual([]);
		ask.current.resolve(answer);
		ask.current = null;
		await settle();
	};
	await press(false);
	expect(calls.filter(([c]) => c === "service_cmd")).toEqual([]);
	await press(true);
	expect(calls.filter(([c]) => c === "service_cmd")).toEqual([
		["service_cmd", { id: "p1", cmd: "stop_service", service: "web" }],
	]);
});

// Seen on a real instance: a legend of 10 + 8.8 + 0.7 GB beside 14 GB free, on a 24 GB computer.
test("when programs hold more than the memory in use the legend gives no sizes that pass the total", () => {
	machine.why = report;
	machine.report = { mem_total_bytes: 16 * 2 ** 30, mem_available_pct: 50, services: [] } as never;
	const t = show();
	const sizes = [...t.querySelectorAll(".legend b")].map(text);
	machine.report = null;
	expect(sizes).toEqual(["8.0 GB"]);
});

// Regression: "All good: the computer has memory and processor to spare" beside "Processor 11.0 of 12 cores".
test("a busy processor is not said to be all good, and the line under it gives the same figure", () => {
	machine.why = { short: null, busy: true, load: 11, cores: 12, known: true, owners: [] } as never;
	const t = show();
	expect(text(said(t))).not.toContain("All good");
	expect(text(said(t))).toContain("busy");
});
