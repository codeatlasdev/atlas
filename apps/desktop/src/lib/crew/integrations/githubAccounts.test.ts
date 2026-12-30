// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { until } from "../../../../test/until.ts";
// What a real hostd answered (Rust: the_github_status_over_the_wire_and_its_fixture).
import fixture from "../../../../../../testdata/crew/crew_github_status.json" with { type: "json" };

// The GitHub card of the integrations page against the real store: each crew server asks `crew_github_status` for
// itself, and the card never says "Not connected" for a server it has not heard from.
// The store is one per process and remembers each server's status: every test gets a server of its own.
let HOST = "";
let n = 0;
const calls: string[] = [];
const sent: { cmd: string; args?: Record<string, unknown> }[] = [];
const opened: string[] = [];
let status: () => Promise<unknown>;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (c: string, a: { cmd: string; url?: string; args?: Record<string, unknown> }) => {
		sent.push(a);
		if (c === "open_url") opened.push(a.url!);
		calls.push(a.cmd);
		if (a.cmd === "crew_github_status") return status();
		if (a.cmd === "crew_github_logout") return {};
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("Button", "Skeleton", "Switch");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: GithubAccounts } = await import("./GithubAccounts.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { ask } = await import("#lib/stores/ask.svelte.ts");

let done: () => void;
beforeEach(() => {
	calls.length = 0;
	opened.length = 0;
	sent.length = 0;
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
	const app = flushSync(() => mount(GithubAccounts, { target, props: { onclose: () => {} } }));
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
	status = async () => (calls.includes("crew_github_logout") ? fixture.logged_out : fixture.logged_in);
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

const marks = (t: Element) =>
	[...t.querySelectorAll('[role="img"]')].map((e) => e.getAttribute("aria-label"));

test("a connected server ticks all four and offers nothing to fix", async () => {
	status = async () => fixture.logged_in;
	const t = show();
	await settle();
	expect(marks(t)).toEqual(["Works", "Works", "Works", "Works"]);
	expect(button(t, "Check again")).toBeUndefined();
	expect(t.textContent).not.toContain("Coming soon");
});

test("an organization that has not approved says which one, and its button opens GitHub's page", async () => {
	status = async () => fixture.org_approval;
	const t = show();
	await settle();
	expect(marks(t)).toEqual(Array(4).fill("Does not work yet"));
	expect(t.textContent).toContain("organization of acme/web has not approved");
	// Said once, not once per line.
	expect(t.textContent.split("has not approved")).toHaveLength(2);
	button(t, "Ask for approval").click();
	await settle();
	expect(opened).toEqual([fixture.org_approval.can.clone.url]);
});

test("a read-only account keeps three ticks, and a missing scope signs in again", async () => {
	status = async () => fixture.read_only;
	const t = show();
	await settle();
	expect(marks(t)).toEqual(["Works", "Does not work yet", "Works", "Works"]);
	// The reason and its button are on the row that does not work.
	const row = [...t.querySelectorAll("li")][1];
	expect(row.textContent).toContain("only read acme/web");
	expect(button(row, "Open repository")).toBeDefined();
	done();
	HOST = `ssh:atlas-crew@box${++n}`;
	crew.servers = [{ key: HOST, name: "box", ok: true, crewmates: [] }];
	status = async () => fixture.scope_missing;
	const again = show();
	await settle();
	button(again, "Sign in again").click();
	await settle();
	expect(calls).toContain("crew_github_login_start");
});

test("a server connected through its app names it, and an uncovered repository opens the install page", async () => {
	status = async () => fixture.app_not_installed;
	const t = show();
	await settle();
	expect(t.textContent).toContain("GitHub App atlas-crew-box");
	expect(t.textContent).not.toContain("Not connected");
	button(t, "Install the app").click();
	await settle();
	expect(opened).toEqual(["https://github.com/apps/atlas-crew-box/installations/new"]);
});

test("an older server says it must be updated, never that something is coming soon", async () => {
	status = async () => ({ installed: true, login: "zoro" });
	const t = show();
	await settle();
	expect(t.textContent).toContain("Update this server");
	expect(marks(t)).toEqual([]);
});

const logins = () => sent.filter((c) => c.cmd === "crew_github_login_start").map((c) => c.args?.workflows);

test("changing workflow files is off unless the person turns it on before signing in", async () => {
	status = async () => fixture.logged_out;
	const t = show();
	await settle();
	button(t, "Connect").click();
	await settle();
	expect(logins()).toEqual([false]);
});

test("a refused workflow push says so and signs in again with the permission", async () => {
	status = async () => ({ ...fixture.logged_in, workflow_refused: { by: "login", repo: "acme/web" } });
	const t = show();
	await settle();
	expect(t.textContent).toContain("workflow file in acme/web was refused");
	button(t, "Sign in again with workflow files").click();
	await settle();
	expect(logins()).toEqual([true]);
});
