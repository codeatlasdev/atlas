// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import people from "../../../../../../testdata/crew/member_list_people.json" with { type: "json" };
import { tauriMock } from "../../../../test/tauri.ts";

// A template reads `sharedPeople(host)?.people` in a `$derived` before anything asked for them, and the read finishes later: the
// screen must then show the list. (The store used to be made by that first read, inside the derived; state made there belongs
// to it, so the read ending afterwards was refused as `state_unsafe_mutation` and the chat never learned who was on the server.)
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		if (cmd !== "host_call") return {};
		if (args.cmd === "info") return { caps: ["crew_people"] };
		if (args.cmd === "member_list") return people.as_member;
		throw "unexpected " + args.cmd;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Harness } = await import("../../../../test/SharedPeopleHarness.svelte");
const { forgetSharedPeople, loadSharedPeople } = await import("#lib/crew/people/people.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	forgetSharedPeople();
});

test("people read after the first template asked for them reach that template", async () => {
	const target = document.createElement("div");
	document.body.append(target);
	const errors: unknown[] = [];
	const onerror = (e: ErrorEvent) => errors.push(e.error ?? e.message);
	window.addEventListener("error", onerror);
	const app = flushSync(() => mount(Harness, { target, props: { hostKey: "srv-1" } }));
	done = () => (unmount(app), target.remove(), window.removeEventListener("error", onerror));
	expect(target.textContent.trim()).toBe("unread");
	await loadSharedPeople("srv-1");
	await tick();
	flushSync();
	expect(errors).toEqual([]);
	expect(target.textContent.trim()).toBe(`${people.as_member.me}:${people.as_member.members.length}`);
});
