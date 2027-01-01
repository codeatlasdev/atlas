// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";
import { m } from "#lib/i18n/m.ts";

// The way in, from the first screen to the message box: the real steps and stores over what the backend answers.
const calls = [];
let projects, models;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		calls.push([cmd, args]);
		if (cmd === "projects_list") return projects;
		if (cmd === "host_call" && args.cmd === "chat_models") return { engines: models };
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Checkbox", "Spinner");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Welcome } = await import("./Welcome.svelte");
const { welcome } = await import("./firstRunState.svelte.ts");
const { engines } = await import("#lib/projectChat/chats.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");

let app;
let finished, skipped;
const open = (phase) => {
	welcome.phase = phase;
	app = mount(Welcome, {
		target: document.body,
		props: { onfinish: () => finished++, onskip: () => skipped++ },
	});
	flushSync();
};
const press = (name) =>
	[...document.querySelectorAll("button")].find((b) => b.textContent.includes(name)).click();

beforeEach(() => {
	calls.length = finished = skipped = 0;
	engines.list = [];
	agents.defaultAgent = "omp";
});
afterEach(() => {
	unmount(app);
	welcome.reset();
	document.body.innerHTML = "";
});

test("the agent that is signed in is offered first, and the one picked is the one new chats use", async () => {
	models = {
		omp: { status: "missing" },
		claude: { status: "signed_out" },
		codex: { status: "ok", models: [] },
	};
	open("agent");
	await until(() => document.querySelectorAll("[role=radio]").length === 2, "the installed agents");
	const on = () => document.querySelector("[role=radio][aria-checked=true]").textContent;
	expect(on()).toContain("Codex");
	expect(document.body.textContent).toContain(m.onboarding_agent_signed_out());
	press("Claude Code");
	flushSync();
	expect(on()).toContain("Claude Code");
	press(m.onboarding_agent_begin());
	await until(() => finished === 1, "the welcome ends");
	expect(agents.defaultAgent).toBe("claude");
});

test("with no agent installed it says how to get one, and the person can still go on", async () => {
	models = { claude: { status: "missing" }, codex: { status: "missing" } };
	open("agent");
	await until(() => document.body.textContent.includes(m.onboarding_agent_none()), "the way out");
	expect(document.querySelectorAll("[role=radio]")).toHaveLength(0);
	press(m.onboarding_hero_skip_for_now());
	expect(skipped).toBe(1);
});
