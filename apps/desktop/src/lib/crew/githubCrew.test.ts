// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The real store; only the Tauri boundary is scripted: what hostd answers to each `crew_github_*` command.
const calls: { cmd: string; host: string }[] = [];
let answers: Record<string, () => Promise<unknown>>;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: { cmd?: string; args?: { host?: string } }) => {
		if (cmd !== "host_call") return null;
		const name = (args as { cmd: string }).cmd;
		calls.push({ cmd: name, host: (args as { args: { host: string } }).args?.host });
		return answers[name]?.();
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
const { githubCrew } = await import("./githubCrew.svelte.ts");

const never = () => new Promise<never>(() => {});
const later = <T>(v: T, ms = 20) => new Promise<T>((r) => setTimeout(() => r(v), ms));

beforeEach(() => {
	calls.length = 0;
	answers = {};
	githubCrew.stopPolling("ssh:a");
	calls.length = 0;
});

describe("connecting a server to GitHub", () => {
	test("a second click while the first is starting does not start a second login", async () => {
		answers.crew_github_login_start = () =>
			later({ user_code: "ABCD-1234", verification_uri: "https://github.com/login/device" });
		const first = githubCrew.startLogin("ssh:a");
		expect(githubCrew.isStarting("ssh:a")).toBe(true);
		await githubCrew.startLogin("ssh:a");
		await first;
		expect(calls.filter((c) => c.cmd === "crew_github_login_start")).toHaveLength(1);
		expect(githubCrew.isStarting("ssh:a")).toBe(false);
		expect(githubCrew.flows.get("ssh:a")?.user_code).toBe("ABCD-1234");
		// With the code on screen, a click is still not a second login.
		await githubCrew.startLogin("ssh:a");
		expect(calls.filter((c) => c.cmd === "crew_github_login_start")).toHaveLength(1);
	});

	test("a poll that fails ends the login: no code block left waiting, the reason is kept", async () => {
		answers.crew_github_login_start = async () => ({ user_code: "ABCD-1234", verification_uri: "u" });
		answers.crew_github_login_poll = async () => {
			throw new Error("ssh: connection reset");
		};
		await githubCrew.startLogin("ssh:a");
		expect(githubCrew.isPolling("ssh:a")).toBe(true);
		await githubCrew["_poll"]("ssh:a");
		expect(githubCrew.flows.has("ssh:a")).toBe(false);
		expect(githubCrew.isPolling("ssh:a")).toBe(false);
		expect(githubCrew.errors.get("ssh:a")).toContain("connection reset");
	});

	test("cancel tells the server to end the login it started", async () => {
		answers.crew_github_login_start = async () => ({ user_code: "ABCD-1234", verification_uri: "u" });
		await githubCrew.startLogin("ssh:a");
		githubCrew.stopPolling("ssh:a");
		expect(githubCrew.flows.has("ssh:a")).toBe(false);
		expect(calls.some((c) => c.cmd === "crew_github_login_cancel" && c.host === "ssh:a")).toBe(true);
	});
});

describe("reading the status of the servers", () => {
	test("a server with no known status is loading, not logged out, until it answers", async () => {
		answers.crew_github_status = () => later({ installed: true, login: "zoro" });
		const done = githubCrew.loadServers(["ssh:s1"]);
		expect(githubCrew.isLoading("ssh:s1")).toBe(true);
		expect(githubCrew.statuses.has("ssh:s1")).toBe(false);
		await done;
		expect(githubCrew.isLoading("ssh:s1")).toBe(false);
		expect(githubCrew.statuses.get("ssh:s1")?.login).toBe("zoro");
	});

	test("a server that cannot be reached says so instead of reading as logged out", async () => {
		answers.crew_github_status = async () => {
			throw new Error("timed out");
		};
		await githubCrew.loadServers(["ssh:s2"]);
		expect(githubCrew.statuses.has("ssh:s2")).toBe(false);
		expect(githubCrew.errors.get("ssh:s2")).toContain("timed out");
	});

	test("servers already read are not read again", async () => {
		answers.crew_github_status = async () => ({ installed: true, login: null });
		await githubCrew.loadServers(["ssh:s3"]);
		await githubCrew.loadServers(["ssh:s3"]);
		expect(calls.filter((c) => c.cmd === "crew_github_status")).toHaveLength(1);
	});
});
