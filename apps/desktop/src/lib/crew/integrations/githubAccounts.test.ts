// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";

// The GitHub card of the integrations page against the real store: each crew server asks `crew_github_status` for
// itself, and the card never says "Not connected" for a server it has not heard from.
// The store is one per process and remembers each server's status: every test gets a server of its own.
let HOST = "";
let n = 0;
const calls: string[] = [];
let status: () => Promise<unknown>;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_c: string, a: { cmd: string }) => {
		calls.push(a.cmd);
		if (a.cmd === "crew_github_status") return status();
		if (a.cmd === "crew_github_logout") return {};
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Skeleton");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: GithubAccounts } = await import("./GithubAccounts.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");

let done: () => void;
beforeEach(() => {
	calls.length = 0;
	HOST = `ssh:atlas-crew@box${++n}`;
	crew.servers = [{ key: HOST, name: "box", ok: true, crewmates: [] }];
});
afterEach(() => {
	done?.();
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
});
const settle = async () => {
	for (let i = 0; i < 10; i++) {
		await Promise.resolve();
		flushSync();
		await tick();
	}
};
function show() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(GithubAccounts, { target }));
	done = () => (unmount(app), target.remove());
	return target;
}
const button = (t: Element, text: string) =>
	[...t.querySelectorAll("button")].find((b) => b.textContent.trim().includes(text));

test("a server already signed in shows its account after a skeleton, never 'Not connected'", async () => {
	let answer;
	status = () => new Promise((r) => (answer = r));
	const t = show();
	await settle();
	expect(calls).toContain("crew_github_status");
	expect(t.textContent).not.toContain("Not connected");
	answer({ installed: true, login: "zoro" });
	await settle();
	expect(t.textContent).toContain("@zoro");
	expect(t.textContent).not.toContain("Not connected");
});

test("a server that cannot be asked says so with a Retry instead of offering to log in again", async () => {
	let fail = true;
	status = async () => {
		if (fail) throw new Error("ssh: timed out");
		return { installed: true, login: null };
	};
	const t = show();
	await settle();
	expect(t.textContent).toContain("ssh: timed out");
	expect(t.textContent).not.toContain("Not connected");
	fail = false;
	button(t, "Retry").click();
	await settle();
	expect(t.textContent).toContain("Not connected");
});

test("Disconnect asks first (it signs the whole server out) and confirms when done", async () => {
	status = async () => ({ installed: true, login: "nami" });
	const t = show();
	await settle();
	button(t, "Disconnect").click();
	await until(() => ask.current, "the question");
	expect(ask.current.title).toContain("every crewmate".replace("every", "Every"));
	expect(calls).not.toContain("crew_github_logout");
	ask.current.resolve(true);
	ask.current = null;
	await settle();
	expect(calls).toContain("crew_github_logout");
	expect(t.textContent).toContain("Not connected");
});
