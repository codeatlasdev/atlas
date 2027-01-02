// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The Add a crew server screen while "Join with a code or link" is chosen must stop telling the SSH install story:
// its own subtitle, its own illustration (no `atlas crew install`, no authorized_keys, no install steps) and a progress
// bar that does not count an engine step a join never has. Real `CrewOnboarding`; only the Tauri boundary is fake.
window.__TAURI_INTERNALS__ = { invoke: async () => null, transformCallback: () => 0 };
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string) => {
		if (cmd === "crew_servers_list" || cmd === "ssh_hosts_list") return [];
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit(
	"Checkbox",
	"Dialog",
	"CopyButton",
	"Button",
	"TextField",
	"ToggleGroup/SegmentedControl",
);

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: SetupHost } = await import("./SetupHost.svelte");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { inLocale } = await import("../../../../test/locale.ts");
const { until } = await import("../../../../test/until.ts");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => {
	for (let i = 0; i < 10; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

async function connectScreen() {
	// The first run: no crew server yet (the store is shared by every test file of the process).
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true, conn: "ok" }];
	window.__atlas = {};
	crewOnboarding.discard();
	crewOnboarding.openAt("intro");
	crewOnboarding.start = "connect";
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SetupHost, { target }));
	done = () => (unmount(app), target.remove());
	await until(() => document.querySelector('[data-testid="crew-onboarding"]'), "the wizard is up");
	await settle();
	return { ob: window.__atlas.crewOb, el: document.querySelector('[data-testid="crew-onboarding"]') };
}

const bar = (el) => Number(el.querySelector('[role="progressbar"]').getAttribute("aria-valuenow"));

test("the SSH way keeps the install subtitle, scene and progress", async () => {
	const { el } = await connectScreen();
	expect(el.textContent).toContain("Your crewmates live and work on it");
	expect(el.querySelector('[data-testid="connect-scene"]')).not.toBeNull();
	expect(el.querySelector('[data-testid="join-art"]')).toBeNull();
	expect(el.textContent).toContain("authorized_keys");
	expect(bar(el)).toBe(60);
});

test("joining has its own subtitle and illustration, and nothing of the SSH install is on screen", async () => {
	const { ob, el } = await connectScreen();
	ob.mode = "join";
	await settle();
	expect(el.textContent).toContain("nothing is installed on the server");
	expect(el.textContent).not.toContain("SSH into");
	expect(el.textContent).not.toContain("systemd");
	expect(el.querySelector('[data-testid="join-art"]')).not.toBeNull();
	expect(el.querySelector('[data-testid="connect-scene"]')).toBeNull();
	for (const install of [
		"authorized_keys",
		"atlas crew install",
		"Ready when you are",
		"Nothing on the server changes until",
	]) {
		expect(el.textContent).not.toContain(install);
	}
	// A join ends at this step: the bar is not the five-step install flow.
	expect(bar(el)).toBe(75);
	// And back to SSH puts the install story back.
	ob.mode = "ssh";
	await settle();
	expect(el.querySelector('[data-testid="connect-scene"]')).not.toBeNull();
	expect(bar(el)).toBe(60);
});

/** The smallest ancestor of `input` that also holds its label text: the field as a person sees it. */
function fieldOf(el, name: string, label: string) {
	let node = el.querySelector(`input[name="${name}"]`);
	while (node && !node.textContent.includes(label)) node = node.parentElement;
	return node;
}

test("the join field shows the invite link a person is given, and the code, in the language of the app", async () => {
	const { ob, el } = await connectScreen();
	ob.mode = "join";
	await settle();
	const input = () => el.querySelector('input[name="join-input"]');
	// Not the phone's `atlas-mobile://pair` scheme: what an invite gives is `atlas://crew/join` and a code like ABCD-EFGH.
	expect(input().placeholder).toBe("K7QF2-M9XTP, or paste a link");
	await inLocale("pt-BR", async () => {
		await settle();
		expect(input().placeholder).toBe("K7QF2-M9XTP, ou cole um link");
	});
});

test("the join name field says optional once, never in the label and again in the hint", async () => {
	const { ob, el } = await connectScreen();
	ob.mode = "join";
	await settle();
	const optionals = (t: string) => t.match(/optional|opcional/gi)?.length ?? 0;
	expect(optionals(fieldOf(el, "join-name", "Name in your list").textContent)).toBe(1);
	await inLocale("pt-BR", async () => {
		await settle();
		// The kit's "(opcional)" follows the app language too: no "(optional)" left in a Portuguese screen.
		const text = fieldOf(el, "join-name", "Nome na sua lista").textContent;
		expect(optionals(text)).toBe(1);
		expect(text).not.toContain("optional");
	});
});

test("the SSH password field names the account when there is one, else just says Password", async () => {
	const { ob, el } = await connectScreen();
	ob.chooseMethod("password");
	const field = () => el.querySelector('input[name="ssh-password"]');
	ob.sshTarget = "ubuntu@my-server.com";
	await settle();
	expect(field().placeholder).toBe("Password for ubuntu");
	// A bare host has no user part: "Password of my-server.com" would name the machine as the account.
	ob.sshTarget = "my-server.com";
	await settle();
	expect(field().placeholder).toBe("Password");
	ob.sshTarget = "";
	await settle();
	expect(field().placeholder).toBe("Password");
	ob.sshTarget = "ubuntu@my-server.com";
	await inLocale("pt-BR", async () => {
		await settle();
		expect(field().placeholder).toBe("Senha de ubuntu");
	});
});
