// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { inLocale } from "../../../../test/locale.ts";
import { tauriMock } from "../../../../test/tauri.ts";
import byProject from "../../../../../../testdata/crew/member_list_projects.json" with { type: "json" };

// The Reach card of a crewmate's profile. A crewmate with no phone and no automation used to say "None yet" and "No
// automations yet": two of its three rows opened with an empty-state word, which the kit's dev audit reports as
// `repeated-empty` (the same empty message repeated down a card). Each row states where it stands in its own words.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string }) => {
		if (a?.cmd === "mobile_devices") return { devices: [] };
		if (a?.cmd === "crew_telegram_status") return { configured: false, chats: 0 };
		if (a?.cmd === "info") return { caps: ["crew_people"] };
		if (a?.cmd === "member_list") return byProject.as_person;
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ProfileReach } = await import("./ProfileReach.svelte");
const { forgetRoles, forgetSharedPeople, loadSharedPeople } =
	await import("#lib/crew/people/people.svelte.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
	forgetSharedPeople();
	forgetRoles();
});

// What the kit's `repeated-empty` takes for an empty state (its own pattern, in `@codeatlasdev/ui`'s dev audit).
const EMPTY_TEXT = /^(no |none\b|nobody|nothing|empty\b|nenhum|ningu[eé]m|nada\b|sem )/i;

test("a crewmate nobody reaches yet has at most one row that opens like an empty state, in both languages", async () => {
	for (const lang of ["en", "pt-BR"]) {
		await inLocale(lang, async () => {
			const target = document.createElement("div");
			document.body.append(target);
			const app = flushSync(() =>
				mount(ProfileReach, {
					target,
					props: {
						crewmate: { id: "c1", name: "Rui", triggers: [] },
						hostKey: "ssh:atlas-crew@north",
						onautomations() {},
						onserver() {},
					},
				}),
			);
			done = () => (unmount(app), target.remove());
			for (let i = 0; i < 10; i++) await tick();
			await new Promise((r) => setTimeout(r, 30));
			const hints = [...target.querySelectorAll(".row-hint")].map((h) => h.textContent.trim());
			expect(hints, lang).toHaveLength(3);
			expect(hints.filter((h) => EMPTY_TEXT.test(h)).length, `${lang}: ${hints.join(" | ")}`).toBeLessThan(2);
			done?.();
			done = undefined;
		});
	}
});

// The server's Telegram and its phones are not theirs to read: a row that could only say it was refused is not there.
test("somebody of one project is shown the crewmate's automations, not the server's chats and phones", async () => {
	await loadSharedPeople("ssh:atlas-crew@north");
	const target = document.createElement("div");
	document.body.append(target);
	const props = { crewmate: { id: "c1", name: "Rui", triggers: [] }, hostKey: "ssh:atlas-crew@north" };
	const app = flushSync(() =>
		mount(ProfileReach, { target, props: { ...props, onautomations() {}, onserver() {} } }),
	);
	done = () => (unmount(app), target.remove());
	expect([...target.querySelectorAll(".row-label")].map((l) => l.textContent.trim())).toEqual([
		"Automations",
	]);
});
