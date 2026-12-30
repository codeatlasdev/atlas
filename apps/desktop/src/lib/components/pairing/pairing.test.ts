// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// Showing and typing a short code, as a person meets it: the real components and the kit's real field and buttons.
let calls: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => {
		calls.push(cmd);
		return undefined;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "TextField", "CopyButton", "Alert", "Spinner");

const { flushSync, mount, unmount } = await import("svelte");
const { default: ShortCode } = await import("./ShortCode.svelte");
const { default: CodeField } = await import("./CodeField.svelte");
const { default: ComputerPair } = await import("#lib/crew/settings/ComputerPair.svelte");
const { recognize } = await import("./recognize.ts");
const { addFailure } = await import("#lib/computers/view.ts");
const { until } = await import("../../../../test/until.ts");

let undo: (() => void)[] = [];
function show(component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	undo.push(() => (unmount(app), target.remove()));
	return target;
}
afterEach(() => {
	undo.splice(0).forEach((f) => f());
	calls = [];
});

test("the field says what it was given, for every kind of input, and what will not work here", () => {
	for (const where of ["join", "computers"] as const) {
		expect(recognize("k7qf2 m9xtp", where).text).toContain("K7QF2-M9XTP");
		expect(recognize("K7QF2-M9XTP", where)).toMatchObject({ complete: true });
		expect(recognize("atlas-mobile://pair?node=ab&code=012345&name=build+box", where).text).toContain(
			"build box",
		);
		expect(recognize("K7QF2-M9XTO", where).warn).toBe(true);
		expect(recognize("", where)).toBeNull();
	}
	expect(recognize("012 345", "join")).toMatchObject({ text: expect.stringContaining("server ID") });
	expect(recognize("012 345", "computers").warn).toBe(true);
	expect(recognize("abcd-efgh-jkmn-pqrs", "computers").warn).toBe(true);
	expect(recognize("atlas://crew/join?node=a&invite=b&v=1", "join")).toMatchObject({ complete: true });
	expect(recognize("atlas://crew/join?node=a&invite=b&v=1", "computers").warn).toBe(true);
	expect(recognize("atlas-computer://pair?node=ab&code=012345", "join").warn).toBe(true);
	expect(recognize("https://example.com", "join").warn).toBe(true);
	expect(recognize("me@box", "computers")).toEqual({ text: expect.stringContaining("me@box") });
	// Ten lower case letters may be a host's name: said, and not acted on by itself.
	expect(recognize("devbexqaaa", "computers").complete).toBeUndefined();
});

test("a paste of a whole code goes on by itself; typing and a paste of part of one do not", async () => {
	let went = 0;
	const props = { where: "join", label: "Code", placeholder: "", value: "", onsubmit: () => went++ };
	const el = show(CodeField, props);
	const input = el.querySelector("input")!;
	const put = (whole: string, pasted?: string) => {
		if (pasted !== undefined) {
			const e = new Event("paste", { bubbles: true });
			e.clipboardData = { getData: () => pasted };
			input.dispatchEvent(e);
		}
		input.value = whole;
		input.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
	};
	put("K7QF2-M9XTP");
	put("K7QF2-M9", "K7QF2-M9");
	put("xxK7QF2-M9XTP", "K7QF2-M9XTP");
	await new Promise((r) => setTimeout(r, 5));
	expect(went).toBe(0);
	put("k7qf2 m9xtp", "k7qf2 m9xtp");
	await until(() => went === 1);
});

test("a code counts down and, ended, offers one button for a new one", async () => {
	let renewed = 0;
	const el = show(ShortCode, { code: "K7QF2-M9XTP", expiresAt: Date.now() + 1200, onrenew: () => renewed++ });
	expect(el.querySelector('[role="timer"]')!.textContent).toContain("0:0");
	await until(() => !el.querySelector('[role="timer"]'), { timeout: 4000 });
	expect(el.textContent).toContain("The code expired");
	const again = [...el.querySelectorAll("button")].find((b) => b.textContent!.includes("New code"))!;
	again.click();
	expect(renewed).toBe(1);
});

const pairing = (more = {}) => ({
	p: {
		node_id: "ab".repeat(32),
		code: "012345",
		expires_in_s: 120,
		addrs: [],
		relay_url: null,
		hostname: "ship",
		...more,
	},
	at: Date.now(),
});
const computerPair = (more) => ({
	pairing: pairing(more),
	now: Date.now(),
	busy: false,
	error: null,
	onstart() {},
});

test("a server with a short code shows it first, with the link behind and no server id", () => {
	const el = show(ComputerPair, computerPair({ short_code: "K7QF2-M9XTP", short_expires_in_s: 600 }));
	expect(el.querySelector('[data-testid="short-code"]')!.textContent).toContain("K7QF2");
	expect(el.querySelector('details [data-testid="pair-link"]')).not.toBeNull();
	expect(el.querySelector('[data-testid="pair-server-id"]')).toBeNull();
});

test("a server without one shows what it did before: link, six digits and server id, nothing folded", () => {
	const el = show(ComputerPair, computerPair({}));
	expect(el.querySelector('[data-testid="short-code"]')).toBeNull();
	expect(el.querySelector("details")).toBeNull();
	expect(el.querySelector('[data-testid="pair-link"]')!.textContent).toContain("atlas-mobile://pair?");
	expect(el.textContent).toContain("012 345");
	expect(el.querySelector('[data-testid="pair-server-id"]')!.textContent).toBe("ab".repeat(32));
});

test("adding a computer says in words what a code that found nothing means", () => {
	const unknown = addFailure({ code: "computer.code_unknown" }, "K7QF2-M9XTP");
	expect(unknown).toContain("No computer shows that code");
	expect(addFailure({ code: "computer.offline" }, "K7QF2-M9XTP")).toContain("offline");
	expect(addFailure({ code: "computer.unreachable" }, "K7QF2-M9XTP")).toStartWith(
		"The other computer did not answer",
	);
	expect(addFailure({ code: "computer.unreachable" }, "me@box")).toStartWith("me@box did not answer");
});
