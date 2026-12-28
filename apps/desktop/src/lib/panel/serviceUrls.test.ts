// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, afterAll, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";
import realRow from "../__fixtures__/service-port-conflict.json";

// #880: two worktrees of one project each run a `web` service; their cards must show (and open) their own name,
// `web.shop.localhost` vs `web.shop--coral.localhost`, not the `localhost:<port>` both used to share. The real grid,
// card, stores and kit; only the Tauri bridge is a recorder.
const calls: { cmd: string; args: unknown }[] = [];
const copied: string[] = [];
const invoke = async (cmd: string, args: unknown) => {
	calls.push({ cmd, args });
	return cmd === "ssh_forward" ? 41999 : null;
};
tauriMock("@tauri-apps/api/core", () => ({ invoke }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Tooltip");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: SpaceHarness } = await import("../../../test/SpaceHarness.svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { browserPrefs } = await import("#lib/stores/browser.svelte.ts");
const { serviceRows } = await import("./overview.ts");

const WT = (id: string, extra = {}) => ({
	id,
	repoId: "shop",
	path: `/repo/${id}`,
	branch: id,
	baseRef: "main",
	name: id,
	isMain: false,
	archived: false,
	pinned: false,
	unread: false,
	portOffset: 0,
	createdAt: 0,
	lastActivityAt: 0,
	...extra,
});
const def = (port = 3000) => ({
	name: "web",
	port,
	enabled: true,
	kind: "web",
	open_key: null,
	http: true,
	target: { how: "browser", url: `http://localhost:${port}` },
	command: null,
	dir: null,
	depends_on: [],
});
const live = (url: string | null, hostname: string | null) => ({
	name: "web",
	state: "running",
	exit_code: null,
	restarts: 0,
	note: null,
	hostname,
	url,
});

let mounted: { app: object; target: HTMLElement }[] = [];
function grid(worktree, rows) {
	const target = document.createElement("div");
	document.body.append(target);
	const services = serviceRows([def()], rows, true);
	const app = flushSync(() =>
		mount(SpaceHarness, {
			target,
			props: {
				worktree,
				projectId: worktree.id,
				services,
				running: true,
				tickers: {},
				colors: { cpu: "#000000", mem: "#000000" },
				onlogs: () => {},
			},
		}),
	);
	mounted.push({ app, target });
	// Addresses and ports are in each row's details.
	for (const b of target.querySelectorAll(".card [aria-expanded=false]")) b.click();
	flushSync();
	return target;
}
const settle = async () => {
	for (let i = 0; i < 4; i++) await tick();
	await new Promise((r) => setTimeout(r, 0));
};
const byLabel = (t: HTMLElement, label: RegExp) =>
	[...t.querySelectorAll("button")].find((b) => label.test(b.getAttribute("aria-label") ?? ""));
const browserTabs = (id: string) =>
	ws
		.tabsOf(id)
		.filter((t) => t.kind === "browser")
		.map((t) => t.url);

const MAIN_URL = "http://web.shop.localhost:7980";
const CORAL_URL = "http://web.shop--coral.localhost:7980";

// The stub below must not outlive this file.
const realClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
afterAll(() => {
	if (realClipboard) Object.defineProperty(navigator, "clipboard", realClipboard);
	else delete navigator.clipboard;
});

beforeEach(() => {
	calls.length = 0;
	copied.length = 0;
	ws.doc.worktrees = [WT("main"), WT("coral"), WT("box", { hostId: "ssh:devbox" })];
	ws.doc.tabs = [];
	ws.doc.groups = [];
	browserPrefs.openIn = "atlas";
	Object.defineProperty(navigator, "clipboard", {
		value: { writeText: async (s: string) => void copied.push(s) },
		configurable: true,
	});
});
afterEach(() => {
	for (const { app, target } of mounted) (unmount(app), target.remove());
	mounted = [];
});

test("each worktree's web service shows its own name and opens exactly that URL in the app's browser", async () => {
	const main = grid(ws.worktree("main"), [live(MAIN_URL, "web.shop.localhost")]);
	const coral = grid(ws.worktree("coral"), [live(CORAL_URL, "web.shop--coral.localhost")]);
	expect(main.textContent).toContain(MAIN_URL);
	expect(main.textContent).not.toContain("coral");
	expect(coral.textContent).toContain(CORAL_URL);

	byLabel(main, /open .*in atlas/i).click();
	byLabel(coral, /open .*in atlas/i).click();
	await settle();
	expect(browserTabs("main")).toEqual([MAIN_URL]);
	expect(browserTabs("coral")).toEqual([CORAL_URL]);
	expect(calls.filter((c) => c.cmd === "ssh_forward")).toEqual([]);
});

test("the system-browser button hands the named URL to the OS, and copy puts it on the clipboard", async () => {
	const t = grid(ws.worktree("coral"), [live(CORAL_URL, "web.shop--coral.localhost")]);
	byLabel(t, /system browser/i).click();
	byLabel(t, /copy/i).click();
	await settle();
	expect(calls.filter((c) => c.cmd === "open_url").map((c) => c.args)).toEqual([{ url: CORAL_URL }]);
	expect(copied).toEqual([CORAL_URL]);
	expect(browserTabs("coral")).toEqual([]);
});

test("a closed row's open button goes to the service's named URL in the app's browser", async () => {
	const t = grid(ws.worktree("main"), [live(MAIN_URL, "web.shop.localhost")]);
	t.querySelector(".card [aria-expanded=true]").click();
	flushSync();
	byLabel(t, new RegExp(`^open ${MAIN_URL.replaceAll(".", "\\.")}$`, "i")).click();
	await settle();
	expect(browserTabs("main")).toEqual([MAIN_URL]);
});

// `*.localhost` resolves to the viewer's own machine, so an SSH worktree shows neither the name nor the URL buttons:
// it keeps the open button on the port, which goes through the same ssh -L forward the Ports tab uses.
test("a remote worktree hides the .localhost name and opens its port through the ssh forward", async () => {
	const t = grid(ws.worktree("box"), [live(MAIN_URL, "web.shop.localhost")]);
	expect(t.textContent).not.toContain("localhost:7980");
	expect(t.textContent).not.toContain("web.shop");
	expect(byLabel(t, /system browser|in atlas|copy/i)).toBeUndefined();
	expect(t.textContent).toContain(":3000");
	byLabel(t, /^open http:\/\/localhost:3000$/i).click();
	await settle();
	expect(calls.filter((c) => c.cmd === "ssh_forward").map((c) => c.args)).toEqual([
		{ alias: "devbox", port: 3000 },
	]);
	expect(browserTabs("box")).toEqual(["http://localhost:41999"]);
});

test("a service without a URL keeps the port button and shows no URL actions", async () => {
	const t = grid(ws.worktree("main"), [live(null, null)]);
	expect(byLabel(t, /copy|system browser|in atlas/i)).toBeUndefined();
	expect(t.textContent).toContain(":3000");
});

// Contract (#880): the fixture is the REAL `service_json` row the runner sends (atlas-tui wire.rs writes it with
// UPDATE_FIXTURES=1). It goes through the store reducer and `serviceRows`, the path the panel reads, then to a card.
// The test stack has no proxy, so the producer's own `url` is `http://localhost:4321` and its `hostname` `t.localhost`.
test("the runner's real service row reaches the card with its url, and a later state event moves it to the named URL", async () => {
	expect(typeof realRow.url).toBe("string");
	expect(typeof realRow.hostname).toBe("string");
	store.live.contract = { services: [], tunnel: null, events: [], runs: {}, logRev: 0 };
	store.apply("contract", { t: "rows", services: [realRow], tunnel: null });
	const rows = () => serviceRows([{ ...def(4321), name: realRow.name }], store.live.contract.services, true);
	const first = rows()[0];
	expect([first.url, first.hostname]).toEqual([realRow.url, realRow.hostname]);

	const t = grid(ws.worktree("main"), rows());
	expect(t.textContent).toContain(realRow.url);
	byLabel(t, /open .*in atlas/i).click();
	await settle();
	expect(browserTabs("main")).toEqual([realRow.url]);

	// The proxy came up: same service, new address, delivered as a `state` event.
	store.apply("contract", { t: "state", ...realRow, url: MAIN_URL, hostname: "web.shop.localhost" });
	expect(rows()[0].url).toBe(MAIN_URL);
});
