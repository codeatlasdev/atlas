// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { join } from "node:path";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";

// The crew view of the main column shows `crewNav.panel` over the current view: a crewmate's profile or the recruit flow, and takes it
// away when another crewmate or view is chosen. The two panels belong to other workstreams: here they are stand-ins that
// show the props they got.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await mockModule(
	join(import.meta.dir, "../stores/theme.svelte.ts"),
	() => ({ themes: { current: { appearance: "light" } } }),
	{ real: false },
);
// Each neighbour is the one `StandIn` component that shows the props it was given, named for what it stands in for.
const StandIn = (await import("../../../test/StandIn.svelte")).default;
const standIn = (name) => ({
	default: (anchor, props) =>
		StandIn(anchor, {
			name,
			get props() {
				return { ...props };
			},
		}),
});
await mockModule(join(import.meta.dir, "../crew/profile/CrewmateProfile.svelte"), () => standIn("profile"));
await mockModule(join(import.meta.dir, "../crew/recruit/RecruitPanel.svelte"), () => standIn("recruit"));
await mockModule(join(import.meta.dir, "../../routes/(app)/CrewmateView.svelte"), () => standIn("chat"));
await (await import("../../../test/uiKit.ts")).installUiKit();

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Workspace } = await import("./CrewMain.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { crewView } = await import("#lib/crew/crewView.svelte.ts");

const mate = (id, name) => ({ id, name, role: "", agent: "omp", approval: "ask", state: "idle", queued: 0 });
let done;
beforeEach(() => {
	localStorage.setItem("crew:onboarding:seen", "1");
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [mate("a", "Ana"), mate("b", "Bo")], ok: true },
	];
	crew.selected = { hostKey: "", crewmateId: "a", hostName: "This computer" };
	crewView.value = "chat";
	crewNav.closePanel();
});
afterEach(() => {
	done?.();
	done = undefined;
	crewNav.closePanel();
});
const settle = async () => (flushSync(), await tick(), await new Promise((r) => setTimeout(r, 30)));
const shown = (t) => [...t.querySelectorAll(".stand-in")].map((e) => e.dataset.name);
const propsOf = (t, name) => JSON.parse(t.querySelector(`.stand-in[data-name=${name}]`).textContent);
async function render() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Workspace, { target, props: {} }));
	done = () => (unmount(app), target.remove());
	await settle();
	return target;
}

// Coming back to the last crewmate read as one chosen, so the panel just asked for was closed under the person. It
// stays first in the file: the store restores once.
test("an opened panel stays when the servers answer: the last crewmate is not restored over it", async () => {
	const { saveLastOpen } = await import("#lib/crew/lastOpen.ts");
	saveLastOpen(localStorage, { hostKey: "", crewmateId: "a", hostName: "This computer" });
	crew.selected = null;
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true, conn: "loading" }];
	crewNav.openRecruit({ hostKey: "" });
	const target = await render();
	crew.servers = [{ key: "", name: "This computer", crewmates: [mate("a", "Ana")], ok: true, conn: "ok" }];
	await settle();
	expect(shown(target)).toEqual(["recruit"]);
	expect(crew.selected).toBeNull();
	// Closed, the crewmate comes back.
	crewNav.closePanel();
	await settle();
	expect(crew.selected?.crewmateId).toBe("a");
});

test("the first-run tour does not open over a panel", async () => {
	const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
	crewOnboarding.open = false;
	localStorage.removeItem("crew:onboarding:seen");
	crew.selected = null;
	crew.servers = [{ key: "ssh:box", name: "box", crewmates: [], ok: true, conn: "loading" }];
	crewNav.openRecruit({ hostKey: "ssh:box" });
	const target = await render();
	crew.servers = [{ key: "ssh:box", name: "box", crewmates: [], ok: true, conn: "ok" }];
	await settle();
	expect(shown(target)).toEqual(["recruit"]);
	expect(crewOnboarding.open).toBe(false);
	localStorage.setItem("crew:onboarding:seen", "1");
});

test("the profile panel covers the chat with the props it was opened with, and closing it brings the chat back", async () => {
	const target = await render();
	expect(shown(target)).toEqual(["chat"]);
	crewNav.openProfile("", "b", "look");
	await settle();
	expect(shown(target)).toEqual(["profile"]);
	expect(propsOf(target, "profile")).toMatchObject({ hostKey: "", crewmateId: "b", focus: "look" });
	crewNav.closePanel();
	await settle();
	expect(shown(target)).toEqual(["chat"]);
});

test("the recruit panel gets its seed; choosing another crewmate or another view takes a panel away", async () => {
	const target = await render();
	crewNav.openRecruit({ hostKey: "h1", agent: "omp" });
	await settle();
	expect(shown(target)).toEqual(["recruit"]);
	expect(propsOf(target, "recruit").seed).toMatchObject({ hostKey: "h1", agent: "omp" });
	await crew.select("", "b");
	await settle();
	expect(shown(target)).toEqual(["chat"]);

	crewNav.openProfile("", "a");
	await settle();
	expect(shown(target)).toEqual(["profile"]);
	crewView.value = "organization";
	await settle();
	expect(shown(target)).not.toContain("profile");
});

// The profile selects the crewmate it shows (its tasks and memory are read for the selection): "Profile" or
// "Customize look" on one that was not selected closed the panel it had just opened.
test("a profile stays when the crewmate it shows becomes the selected one", async () => {
	const target = await render();
	crewNav.openProfile("", "b", "look");
	await settle();
	await crew.select("", "b");
	await settle();
	expect(shown(target)).toEqual(["profile"]);
	await crew.select("", "a");
	await settle();
	expect(shown(target)).toEqual(["chat"]);
});

// SN22: the first-run check ran when the workspace was created, before the servers had answered: the crew was always
// empty then, so a person who never saw the tour (or replayed it and quit) got it over a crew that was about to load.
test("the first-run tour waits for the first read: not over a crew still loading, not over one that is unreachable", async () => {
	const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
	crewOnboarding.open = false;
	localStorage.removeItem("crew:onboarding:seen");
	crew.selected = null;
	crew.servers = [{ key: "ssh:box", name: "box", crewmates: [], ok: true, conn: "loading" }];
	await render();
	expect(crewOnboarding.open).toBe(false);

	crew.servers = [
		{ key: "ssh:box", name: "box", crewmates: [], ok: false, conn: "unreachable", error: "timeout" },
	];
	await settle();
	expect(crewOnboarding.open).toBe(false);

	crew.servers = [{ key: "ssh:box", name: "box", crewmates: [mate("a", "Ana")], ok: true, conn: "ok" }];
	await settle();
	expect(crewOnboarding.open).toBe(false);
});

test("the first-run tour opens once every server answered and the crew is empty", async () => {
	const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
	crewOnboarding.open = false;
	localStorage.removeItem("crew:onboarding:seen");
	crew.selected = null;
	crew.servers = [{ key: "ssh:box", name: "box", crewmates: [], ok: true, conn: "loading" }];
	await render();
	expect(crewOnboarding.open).toBe(false);
	crew.servers = [{ key: "ssh:box", name: "box", crewmates: [], ok: true, conn: "ok" }];
	await settle();
	expect(crewOnboarding.open).toBe(true);
	crewOnboarding.open = false;
});

test("with no crew server no tour sets one up: this computer can host a crewmate", async () => {
	const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
	crewOnboarding.open = false;
	localStorage.removeItem("crew:onboarding:seen");
	crew.selected = null;
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true, conn: "loading" }];
	await render();
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true, conn: "ok" }];
	await settle();
	expect(crewOnboarding.open).toBe(false);
});

test("the first run does not open over a server setup that was started", async () => {
	const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
	crewOnboarding.open = false;
	localStorage.removeItem("crew:onboarding:seen");
	crewOnboarding.keep({ server: "ssh:atlas-crew@box" });
	crew.servers = [
		{ key: "", name: "This computer", crewmates: [], ok: true, conn: "ok" },
		{ key: "ssh:atlas-crew@box", name: "box", crewmates: [], ok: true, conn: "ok" },
	];
	crew.selected = null;
	await render();
	expect(crewOnboarding.open).toBe(false);
	crewOnboarding.discard();
});
