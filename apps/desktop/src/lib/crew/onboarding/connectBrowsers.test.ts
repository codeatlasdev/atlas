// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, mock, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import keyFixture from "../../../../../../testdata/crew/crew_key_lookup.json";

// The crew-server install offers the capture browsers as an opt-in (off by default). Against the real `Onboarding`
// and the real `ConnectStep`/`InstallChecklist`; only the Tauri boundary is stubbed, so what `crew_server_install`
// receives is what the Rust command parses (`browsers`, next to `target`, `port`, `sudoPassword`).
// The stores `Onboarding` pulls in call Tauri at import time; there is no Tauri in a test.
window.__TAURI_INTERNALS__ = { invoke: async () => null, transformCallback: () => 0 };
// `agents.svelte.ts` loads the real `@tauri-apps/api/window`, whose `dpi.js` links `SERIALIZE_TO_IPC_FN` from
// `api/core`: this file's `core` mock (`{ invoke }` only, module mocks are process-wide) would make that link fail.
// The onboarding never touches the window, so the window module is replaced.
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let lineHandler: ((e: { payload: { line: string; is_err: boolean } }) => void) | undefined;
/** What `crew_server_install` prints (to the `crew://install-line` listener) before it returns. */
let installLines: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown>) => {
		calls.push({ cmd, args });
		if (cmd === "crew_server_install") {
			for (const line of installLines) lineHandler?.({ payload: { line, is_err: false } });
			return {};
		}
		if (cmd === "crew_servers_list") return [];
		if (cmd === "ssh_key_resolve") return keyFixture.found;
		if (cmd === "ssh_hosts_list") return [];
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name: string, cb: typeof lineHandler) => {
		if (name === "crew://install-line") lineHandler = cb;
		return () => {};
	},
}));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Checkbox", "CopyButton", "Button", "TextField", "ToggleGroup/SegmentedControl");

// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts and the module mocks above must exist
// before these modules load.
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ConnectStep } = await import("./ConnectStep.svelte");
const { default: InstallChecklist } = await import("./InstallChecklist.svelte");
const { Onboarding } = await import("./onboarding.svelte.ts");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());

let done: (() => void) | undefined;
beforeEach(() => {
	// What was typed stays for the next opening of the setup.
	Object.assign(crewOnboarding, { address: "", port: "22" });
	calls.length = 0;
	lineHandler = undefined;
	installLines = [];
});
afterEach(() => {
	done?.();
	done = undefined;
});

const settle = async () => {
	for (let i = 0; i < 20; i++) {
		for (let j = 0; j < 10; j++) await Promise.resolve();
		flushSync();
		await tick();
	}
};

function render(Component, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Component, { target, props }));
	done = () => (unmount(app), target.remove());
	return target;
}

async function connectStep() {
	const ob = new Onboarding(() => {});
	ob.step = "connect";
	ob.checkSshKey();
	ob.sshTarget = "ubuntu@srv";
	const t = render(ConnectStep, { ob });
	await settle();
	return { ob, t };
}

/** The command behind "Prefer the terminal?": a small link opens it over the form. */
async function terminal(t) {
	const link = [...t.querySelectorAll("button")].find((b) => b.textContent.includes("Prefer the terminal?"));
	if (!t.querySelector(".popover")) link.click();
	await settle();
	return t.querySelector(".popover .code-block code").textContent;
}

const installCall = () => calls.find((c) => c.cmd === "crew_server_install");

describe("the browsers opt-in on the connect step", () => {
	test("is offered, says why and what it costs, and is off by default", async () => {
		const { ob, t } = await connectStep();
		const box = t.querySelector('input[type="checkbox"]');
		expect(box).not.toBeNull();
		expect(box.checked).toBe(false);
		expect(ob.browsers).toBe(false);
		const text = t.textContent;
		expect(text).toContain("Screenshots for UI work");
		expect(text).toContain("its own Node.js");
		expect(text).toContain("1 GB");
	});

	// The primary button keeps its place and size while busy; only its label says what is happening.
	test("the primary action says Installing… while the install runs and Add crew server otherwise", async () => {
		const { ob } = await connectStep();
		expect(ob.primary.label).toBe("Add crew server");
		ob.installRunning = true;
		ob.install = { done: new Set(), active: "install", user: "" };
		expect(ob.primary.label).toBe("Installing…");
		expect(ob.primary.busy).toBe(true);
		// `step: done` ticks everything; hostd is registered after it.
		ob.install = { done: new Set(["done"]), active: null, user: "" };
		expect(ob.primary.label).toBe("Connecting…");
	});

	test("a first install without the opt-in does not ask for browsers", async () => {
		const { ob } = await connectStep();
		await ob.launchServer();
		expect(installCall().args.browsers).toBe(false);
	});

	test("ticking it passes the flag, with the port and the sudo password the install already took", async () => {
		const { ob, t } = await connectStep();
		t.querySelector('input[type="checkbox"]').click();
		await settle();
		expect(ob.browsers).toBe(true);
		ob.sshPort = 2222;
		await ob.launchServer("s3cret");
		expect(installCall().args).toEqual({
			target: "ubuntu@srv",
			port: 2222,
			browsers: true,
			identity: "/Users/me/.ssh/id_ed25519",
			sudoPassword: "s3cret",
		});
	});

	test("the terminal command the disclosure offers matches the opt-in", async () => {
		const { ob, t } = await connectStep();
		expect(await terminal(t)).toBe("atlas crew install ubuntu@srv");
		t.querySelector('input[type="checkbox"]').click();
		await settle();
		expect(await terminal(t)).toBe("atlas crew install ubuntu@srv --browsers");
	});

	test("the checkbox is locked while the install runs", async () => {
		const { ob, t } = await connectStep();
		ob.installRunning = true;
		await settle();
		expect(t.querySelector('input[type="checkbox"]').disabled).toBe(true);
	});
});

// The crew is installed before the browsers step runs: a failure of the browsers alone (no route to nodejs.org, a full
// disk) must not look like a failed install. The CLI says so with `browsers: failed: <why>` and exits 0; the checklist
// ticks everything but the browsers, the server is added, and the flow waits for the person (no 900 ms auto-advance) with
// the reason and where to retry on screen.
describe("a browsers failure after a good crew install", () => {
	const browsersFailed = "browsers: failed: Downloading Node.js 24.24.0 from nodejs.org on ubuntu@srv failed";
	const all = ["step: check", "step: install", "step: user", "step: service", "step: ssh", "step: browsers"];

	test("the server is added, the install is done, and only the browsers step is marked as failed", async () => {
		const { ob, t } = await connectStep();
		ob.browsers = true;
		installLines = [...all, browsersFailed, "step: done"];
		await ob.launchServer();
		await settle();
		expect(ob.installDone).toBe(true);
		expect(ob.failure).toBeNull();
		expect(calls.some((c) => c.cmd === "crew_servers_add")).toBe(true);
		expect(ob.failedPhase).toBe("browsers");
		expect(ob.install.done.has("browsers")).toBe(false);
		expect(ob.install.done.has("ssh")).toBe(true);
		expect(ob.browsersFailure).toContain(
			"Downloading Node.js 24.24.0 from nodesource".replace("nodesource", "nodejs.org"),
		);
		const notice = t.querySelector('[data-testid="browsers-failure"]');
		expect(notice.textContent).toContain("The browsers for screenshots could not be installed");
		expect(notice.textContent).toContain("Settings");
		// The person reads it: nothing moves on by itself, Continue does.
		await new Promise((r) => setTimeout(r, 1000));
		expect(ob.step).toBe("connect");
		expect(ob.primary.label).toBe("Continue");
		expect(ob.primary.disabled).toBe(false);
		ob.primary.run();
		expect(ob.step).not.toBe("connect");
	});

	test("a clean install still moves on by itself and shows no notice", async () => {
		const { ob, t } = await connectStep();
		ob.browsers = true;
		installLines = [...all, "step: done"];
		await ob.launchServer();
		await settle();
		expect(ob.browsersFailure).toBeNull();
		expect(ob.failedPhase).toBeNull();
		expect(t.querySelector('[data-testid="browsers-failure"]')).toBeNull();
		await new Promise((r) => setTimeout(r, 1000));
		expect(ob.step).not.toBe("connect");
	});
});

describe("the install checklist", () => {
	const labels = (t) => [...t.querySelectorAll(".sr-only")].map((e) => e.textContent);

	test("has a browsers step only when the install includes it", async () => {
		const base = render(InstallChecklist, { done: new Set(), active: null, failed: null });
		expect(labels(base)).not.toContain("Installing screenshot browsers");
		done();
		const withBrowsers = render(InstallChecklist, {
			done: new Set(),
			active: "browsers",
			failed: null,
			browsers: true,
		});
		const l = labels(withBrowsers);
		expect(l.indexOf("Installing screenshot browsers")).toBe(l.indexOf("Connecting") - 1);
		expect(withBrowsers.querySelector(".checklist-row.active .sr-only").textContent).toBe(
			"Installing screenshot browsers",
		);
	});

	// The rail reads in the real install order, one line, the active step named under it (the two-column version
	// read "Signing in, Installing Atlas, Starting the service, Connecting" first).
	test("lists the phases in the order the install runs them, and names the active one", async () => {
		const t = render(InstallChecklist, { done: new Set(["signin"]), active: "check", failed: null });
		expect(labels(t)).toEqual([
			"Signing in",
			"Checking the server",
			"Installing Atlas",
			"Creating the service user",
			"Starting the service",
			"Configuring SSH access",
			"Connecting",
		]);
		expect(t.querySelector(".now b").textContent).toBe("Checking the server");
		expect(t.querySelector('[aria-current="step"]')).not.toBeNull();
	});
});

// The install keeps the address the user typed (`user@host`, and the port when it is not 22) in the registry for
// Settings; the password the install may have taken is not part of it.
describe("the install records the admin address", () => {
	const addCall = () => calls.find((c) => c.cmd === "crew_servers_add");

	test("target and port, under the service user's host", async () => {
		const { ob } = await connectStep();
		ob.sshPort = 2222;
		await ob.launchServer("s3cret");
		expect(addCall().args.host).toBe("atlas-crew@srv");
		expect(addCall().args.admin).toEqual({
			target: "ubuntu@srv",
			port: 2222,
			identity: "/Users/me/.ssh/id_ed25519",
		});
		expect(JSON.stringify(addCall().args)).not.toContain("s3cret");
	});

	test("no port when it is the default 22", async () => {
		const { ob } = await connectStep();
		await ob.launchServer();
		expect(addCall().args.admin).toEqual({ target: "ubuntu@srv", identity: "/Users/me/.ssh/id_ed25519" });
	});
});
