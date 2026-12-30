// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// Regression (#849): on the Crew screen with no crew server, Skip on the Atlas Crew setup replaced the whole window with
// the error boundary ("The object can not be found here."): the overlay's teardown put its node back before a sibling
// that Svelte had already removed. Real overlay, real Lazy, real `{#if}` host.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../../test/uiKit.ts")).useRealKit("Kbd");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: Harness } = await import("../../../../test/CrewOnboardingHostHarness.svelte");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");

let h;
let target;
beforeEach(() => {
	localStorage.clear();
	target = document.createElement("div");
	target.id = "app";
	document.body.append(target);
});
afterEach(() => {
	if (h) unmount(h);
	h = undefined;
	document.body.innerHTML = "";
	crewOnboarding.open = false;
});

const settle = async () => (flushSync(), await tick(), flushSync());
const overlay = () => document.querySelector('[data-testid="crew-onboarding"]');
const skip = () => overlay().querySelector(".skip-btn");

for (const opensFirst of [true, false]) {
	test(`Skip closes the crew setup and leaves the window intact (${opensFirst ? "open on first render" : "opened later"})`, async () => {
		crewOnboarding.open = opensFirst;
		h = flushSync(() => mount(Harness, { target }));
		if (!opensFirst) {
			crewOnboarding.open = true;
			flushSync();
		}
		await until(overlay, "the crew setup is up");
		expect(overlay().parentElement).toBe(document.body);
		expect(document.querySelector("#app").hasAttribute("inert")).toBe(true);

		skip().click();
		await until(() => !overlay(), "the crew setup is gone");
		await settle();

		expect(overlay()).toBeNull();
		expect(document.querySelector("#app").hasAttribute("inert")).toBe(false);
		expect(document.querySelector("#workspace").children.length).toBe(2);
		expect(localStorage.getItem("crew:onboarding:seen")).toBe("1");
	});
}

// Skip is one press beside the main button: an address typed before it was gone when the setup was opened again.
test("the address typed for a server is still there after Skip, and gone once a server was added", async () => {
	const { Onboarding } = await import("./onboarding.svelte.ts");
	const first = new Onboarding(() => {});
	first.sshTarget = "me@box";
	first.portText = "2222";
	first.sshPassword = "secret";
	first.finish();
	const again = new Onboarding(() => {});
	expect([again.sshTarget, again.portText, again.sshPassword]).toEqual(["me@box", "2222", ""]);
	again.launchedNow = "ssh:atlas-crew@box";
	again.finish();
	const next = new Onboarding(() => {});
	expect([next.sshTarget, next.portText]).toEqual(["", "22"]);
});
