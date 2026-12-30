// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The recruit panel against the real components: a project the crew server cannot open leaves the question on screen
 * with the box to answer again (it used to leave nothing), and the offer card's Recruit button is the only thing that
 * creates the crewmate.
 */
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

const HOST = "ssh:atlas-crew@box";
let calls: string[] = [];
let offline = false;

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name: string, a: Record<string, unknown> = {}) => {
		if (name === "crew_agent_check" && offline) throw "ssh: connect to host box port 22: Operation timed out";
		if (name === "crew_agent_check")
			return { installed: a.agentId === "omp", signed_in: a.agentId === "omp" };
		if (name !== "host_call") return null;
		calls.push(a.cmd);
		if (a.cmd === "fs_stat") throw new Error("No such file or directory");
		if (a.cmd === "crewmate_create") return { id: "new1" };
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button", "Dialog", "ChipGroup", "RadioGroup");
Element.prototype.animate = () => ({
	cancel() {},
	finish() {},
	pause() {},
	play() {},
	finished: Promise.resolve(),
	currentTime: 0,
});
Element.prototype.scrollTo ??= () => {};

const { flushSync, mount, unmount, tick } = await import("svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { default: Panel } = await import("./RecruitPanel.svelte");

let done: () => void;
let opened: unknown[];
beforeEach(() => {
	calls = [];
	offline = false;
	opened = [];
	crewNav.recruiting = null;
	crew.servers = [{ key: HOST, name: "box", ok: true, crewmates: [] }];
	spyOn(crewNav, "openChat").mockImplementation(async (...a) => void opened.push(a));
});
// `crewNav` is a singleton every later file of a run shares: its stubbed `openChat` goes back when each test ends.
afterEach(() => {
	mock.restore();
	done?.();
	crewNav.recruiting = null;
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
});

/** Wait for the real thing (the crewmate "types" for half a second before each question), then let Svelte paint. */
async function until_(cond: () => unknown, what: string) {
	await until(() => (flushSync(), cond()), what);
	await tick();
}
function open() {
	const target = document.createElement("div");
	document.body.append(target);
	const closed = [];
	const app = flushSync(() =>
		mount(Panel, { target, props: { seed: { hostKey: HOST }, onclose: () => closed.push(1) } }),
	);
	done = () => (unmount(app), target.remove());
	return { target, closed };
}
const button = (t: Element, text: string) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.trim().includes(text));
const type = (t: Element, text: string) => {
	const box = t.querySelector("textarea");
	box.value = text;
	box.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};

const looks = (t: Element) => [...t.querySelectorAll<HTMLButtonElement>("[role=radio]")];
/** What the nameplate under the big face says: the value of each chip ("?" while nothing settled it). */
const plate = (t: Element) =>
	Object.fromEntries(
		[...t.querySelectorAll(".plate-chip")].map((c) => [
			c.classList[1],
			c.querySelector(".plate-value").textContent,
		]),
	);

async function toLook(target: Element, role: string, name: string) {
	for (const answer of [role, "No project yet", name]) {
		await until_(() => button(target, answer), answer);
		button(target, answer).click();
	}
	await until_(() => looks(target).length === 4, "the four looks");
}

async function toOffer(target: Element, role: string, name: string) {
	await toLook(target, role, name);
	looks(target)[0].click();
	await until_(() => target.querySelector("[data-testid=offer-card]"), "the offer card");
}

test("a bad project shows the reason in the question and keeps the box to answer again", async () => {
	const { target } = open();
	await until_(() => button(target, "Fix failing CI"), "the role question");
	button(target, "Fix failing CI").click();
	await until_(() => target.textContent.includes("Which project do I work on?"), "the project question");

	type(target, "/srv/nowhere");
	target.querySelector(".send").click();
	await until_(() => target.querySelector("[role=alert]"), "the reason");

	expect(target.querySelector("[role=alert]").textContent).toContain("/srv/nowhere");
	expect(target.textContent, "the question is still there").toContain("Which project do I work on?");
	expect(target.querySelector("textarea"), "and the box to answer in").not.toBeNull();
	expect(calls).not.toContain("crewmate_create");
}, 20_000);

test("Recruit on the offer card creates the crewmate once; before that nothing exists", async () => {
	const { target } = open();
	await toOffer(target, "Fix failing CI", "Chopper");

	expect(target.querySelector("[data-testid=offer-card]")).not.toBeNull();
	expect(calls).not.toContain("crewmate_create");

	button(target, "Recruit").click();
	await until_(() => opened.length, "the chat opening");
	expect(calls.filter((c) => c === "crewmate_create")).toHaveLength(1);
	expect(opened).toEqual([[HOST, "new1"]]);
}, 20_000);

// Real app, 2026-12-30: the thread went to its end before the card had loaded, and Recruit was 500 px below the window.
test("the thread goes to its end again once the offer card is there", async () => {
	const { target } = open();
	const withCard = [];
	target.querySelector(".thread").scrollTo = () =>
		withCard.push(!!target.querySelector("[data-testid=offer-card]"));
	await toOffer(target, "Fix failing CI", "Chopper");
	await tick();
	expect(withCard.at(-1)).toBe(true);
}, 20_000);

test("Cancel on the offer card closes the panel and creates nothing", async () => {
	const { target, closed } = open();
	await toOffer(target, "Review every PR", "Zoro");
	const cancel = [...target.querySelectorAll("[data-testid=offer-card] button")].find(
		(b) => b.textContent.trim() === "Cancel",
	);
	cancel.click();
	// Answers would be thrown away: it asks first.
	const { ask } = await import("#lib/stores/ask.svelte.ts");
	ask.current.resolve(true);
	ask.current = null;
	await until_(() => closed.length === 1, "closed");
	expect(calls).not.toContain("crewmate_create");
}, 20_000);

// The VPN is off: the panel used to vanish and open the first-run onboarding (which can install a duplicate server).
test("an unreachable server says so in the chat with a Retry, and the panel stays", async () => {
	offline = true;
	const { target, closed } = open();
	await until_(() => target.querySelector("[role=alert]"), "the crewmate's message");
	// Regression: picture 105, the raw English error was the message itself.
	expect(target.querySelector("[role=alert]").textContent).not.toContain("Operation timed out");
	expect(target.querySelector("details").textContent).toContain("Operation timed out");
	expect(closed, "the panel did not close").toHaveLength(0);
	expect(document.querySelector("[data-testid=crew-onboarding]")).toBeNull();

	offline = false;
	button(target, "Retry").click();
	await until_(() => button(target, "Fix failing CI"), "the first question after the retry");
	expect(target.querySelector("[role=alert]")).toBeNull();
}, 20_000);

// The sidebar reads a failed server again by itself; the conversation waiting on it follows, without a click.
test("an unreachable server that answers again picks the conversation up by itself", async () => {
	crew.servers = [{ key: HOST, name: "box", ok: false, conn: "unreachable", crewmates: [] }];
	const { target } = open();
	await until_(() => target.querySelector("[role=alert]"), "the crewmate's message");
	crew.servers = [{ key: HOST, name: "box", ok: true, conn: "ok", crewmates: [] }];
	await until_(() => button(target, "Fix failing CI"), "the first question after the retry");
	expect(target.querySelector("[role=alert]")).toBeNull();
}, 20_000);

test("the nameplate under the face fills with name, job and project as the conversation settles them", async () => {
	const { target } = open();
	await until_(() => button(target, "Fix failing CI"), "the role question");
	expect(plate(target), "empty at first: a question mark each").toEqual({
		name: "?",
		role: "?",
		project: "?",
	});

	button(target, "Fix failing CI").click();
	await until_(() => button(target, "No project yet"), "the project question");
	expect(plate(target)).toEqual({ name: "?", role: "Fix failing CI", project: "?" });

	button(target, "No project yet").click();
	await until_(() => button(target, "Chopper"), "the name question");
	expect(plate(target).project, "a project turned down reads as such").toBe("No project yet");

	button(target, "Chopper").click();
	await until_(() => looks(target).length === 4, "the look step");
	expect(plate(target)).toEqual({ name: "Chopper", role: "Fix failing CI", project: "No project yet" });
	expect(target.querySelector(".plate").getAttribute("aria-label")).not.toBeNull();
	expect(target.querySelector(".plate-chip.name .sr").textContent).toContain("Name: Chopper");

	// The offer card says all of it again, editable: the plate gives way to it instead of repeating it above.
	looks(target)[0].click();
	await until_(() => target.querySelector("[data-testid=offer-card]"), "the offer card");
	expect(target.querySelector(".plate")).toBeNull();
}, 20_000);

test("the look step shows four faces to try on: pointing at one puts it on the big face, clicking picks it, no text box", async () => {
	const { target } = open();
	await toLook(target, "Fix failing CI", "Chopper");
	expect(target.querySelector("textarea"), "the step takes no typing").toBeNull();
	expect(target.querySelector("[role=radiogroup]")).not.toBeNull();
	const faces = looks(target);
	expect(faces.map((f) => f.getAttribute("aria-label"))).toEqual(["Look 1", "Look 2", "Look 3", "Look 4"]);

	const section = target.querySelector(".recruit") as HTMLElement;
	const worn = section.style.getPropertyValue("--crew");
	faces[2].dispatchEvent(new Event("pointerenter"));
	flushSync();
	expect(section.style.getPropertyValue("--crew"), "tried on").toBe(
		faces[2].style.getPropertyValue("--look"),
	);
	faces[2].dispatchEvent(new Event("pointerleave", { bubbles: true }));
	flushSync();
	expect(section.style.getPropertyValue("--crew"), "and taken off again").toBe(worn);
	expect(calls).not.toContain("crewmate_create");

	const colors = faces.map((f) => f.style.getPropertyValue("--look"));
	button(target, "Shuffle").click();
	await until_(
		() => looks(target).every((f, i) => f.style.getPropertyValue("--look") !== colors[i]),
		"new looks",
	);

	looks(target)[3].click();
	await until_(() => target.querySelector("[data-testid=offer-card]"), "the offer card");
	expect(looks(target)).toHaveLength(0);
}, 20_000);

test("the arrow keys move between the looks, and the one with focus is tried on", async () => {
	const { target } = open();
	await toLook(target, "Review every PR", "Zoro");
	const faces = looks(target);
	expect(faces.map((f) => f.tabIndex)).toEqual([0, -1, -1, -1]);
	faces[0].focus();
	faces[0].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
	flushSync();
	expect(document.activeElement).toBe(faces[1]);
	const section = target.querySelector(".recruit") as HTMLElement;
	expect(section.style.getPropertyValue("--crew")).toBe(faces[1].style.getPropertyValue("--look"));
}, 20_000);

test("the offer says nothing is created until Recruit, under the button", async () => {
	const { target } = open();
	await toOffer(target, "Fix failing CI", "Chopper");
	const offer = target.querySelector("[data-testid=offer-card]");
	expect(offer.textContent).toContain("Nothing is created until you recruit me.");
}, 20_000);

// Flow audit, row 17: the conversation was disposed with the panel, so a click on another crewmate (or Cancel) lost
// every answer.
test("leaving in the middle of the conversation and coming back finds the answers", async () => {
	const first = open();
	await until_(
		() => button(first.target, "Code reviewer") ?? first.target.querySelector("textarea"),
		"the role",
	);
	type(first.target, "a release manager");
	first.target
		.querySelector("textarea")
		.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
	await until_(() => button(first.target, "No project yet"), "the next question");
	done();
	const second = open();
	await until_(() => button(second.target, "No project yet"), "the same question again");
	expect(second.target.textContent).toContain("a release manager");
});

test("Cancel asks before it throws the answers away", async () => {
	const { ask } = await import("#lib/stores/ask.svelte.ts");
	const { target, closed } = open();
	await until_(() => target.querySelector("textarea"), "the role");
	type(target, "a release manager");
	target
		.querySelector("textarea")
		.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
	await until_(() => button(target, "No project yet"), "the next question");
	button(target, "Cancel").click();
	flushSync();
	expect(closed).toEqual([]);
	ask.current.resolve(true);
	ask.current = null;
	await until_(() => closed.length === 1, "closed");
	done();
	const again = open();
	await until_(() => again.target.querySelector("textarea"), "a fresh conversation");
	expect(again.target.textContent).not.toContain("a release manager");
});

test("words typed before the first answer are still there after leaving the panel", async () => {
	const first = open();
	await until_(() => button(first.target, "Fix failing CI"), "the role question");
	type(first.target, "Triage the issues");
	done();
	const again = open();
	await until_(() => button(again.target, "Fix failing CI"), "the role question");
	expect(again.target.querySelector("textarea").value).toBe("Triage the issues");
});

test("the offer card's open edit is still there after leaving", async () => {
	const first = open();
	await toOffer(first.target, "Fix failing CI", "Chopper");
	first.target.querySelector<HTMLButtonElement>("[data-testid=offer-card] .editable.name").click();
	flushSync();
	const field = (t: Element) => t.querySelector<HTMLInputElement>("[data-testid=offer-card] .edit .input");
	field(first.target).value = "Robin";
	field(first.target).dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	done();
	const again = open();
	await until_(() => again.target.querySelector("[data-testid=offer-card]"), "the offer card again");
	expect(field(again.target)?.value).toBe("Robin");
});

test("a form left in one project is not resumed in another, where the crewmate would be made in the first", () => {
	const at = (name) => {
		done?.();
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() =>
			mount(Panel, {
				target,
				props: { seed: { hostKey: HOST, project: { name, path: `/p/${name}` } }, onclose: () => {} },
			}),
		);
		done = () => (unmount(app), target.remove());
		return target;
	};
	at("a");
	crewNav.recruiting.input = "a reviewer";
	const kept = crewNav.recruiting;
	at("a");
	expect(crewNav.recruiting).toBe(kept);
	at("b");
	expect(crewNav.recruiting).not.toBe(kept);
});
