// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The engine step of the onboarding against the real `Onboarding`: only the Tauri boundary is scripted.
const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let answers: Record<string, (args: Record<string, unknown>) => unknown> = {};
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
		calls.push({ cmd, args });
		const key = cmd === "host_call" ? (args as { cmd: string }).cmd : cmd;
		if (answers[key]) return answers[key](args);
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.installUiKit();

const { Onboarding } = await import("./onboarding.svelte.ts");
const { crewOnboarding } = await import("#lib/crew/crewOnboarding.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { crew } = await import("#lib/stores/crew.svelte.ts");

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
let ob: InstanceType<typeof Onboarding>;
beforeEach(() => {
	calls.length = 0;
	answers = {};
	agents.list = [
		{ id: "omp", label: "omp", installed: true, path: null, version: null, custom: false },
		{ id: "claude", label: "Claude Code", installed: true, path: null, version: null, custom: false },
	];
	crew.servers = [{ key: "ssh:atlas-crew@box", name: "box", ok: true, crewmates: [] }];
	crewOnboarding.discard();
	crewOnboarding.open = true;
	ob = new Onboarding();
	ob.step = "engine";
	ob.launchedNow = "ssh:atlas-crew@box";
});
afterEach(() => {
	// What was typed is kept for a server not added yet: the next file starts blank.
	crewOnboarding.discard();
	ob.dispose();
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
});

describe("picking a ready engine", () => {
	// Clicking a Ready card holds 560 ms so the selection shows, then moves on. Continue in that time used to add a
	// second advance: engine -> ready -> done, closing the onboarding without ever opening the recruit conversation.
	test("Continue inside the pause lands on the ready step, not past it", async () => {
		ob.engineStatus = { omp: { phase: "ready" } };
		ob.handleEngineCardClick("omp");
		ob.continueWithReadyEngine();
		expect(ob.step).toBe("ready");
		await sleep(650);
		expect(ob.step, "the pending advance was cancelled").toBe("ready");
		expect(crewOnboarding.open, "the setup was not closed").toBe(true);
	});

	test("a double click advances once", async () => {
		ob.engineStatus = { omp: { phase: "ready" } };
		ob.handleEngineCardClick("omp");
		ob.handleEngineCardClick("omp");
		await sleep(650);
		expect(ob.step).toBe("ready");
		expect(crewOnboarding.open, "the setup was not closed").toBe(true);
	});

	test("Back inside the pause cancels the advance", async () => {
		ob.engineStatus = { omp: { phase: "ready" } };
		ob.handleEngineCardClick("omp");
		ob.back();
		await sleep(650);
		expect(ob.step).not.toBe("ready");
	});
});

describe("a check that failed", () => {
	test("is not 'not installed': the card says so and Check again asks that engine only", async () => {
		let n = 0;
		answers.crew_agent_check = (a) => {
			if (a.agentId === "omp" && n++ === 0) throw "ssh: connection reset";
			return { installed: true, signed_in: true };
		};
		ob.checkEngines();
		await sleep(20);
		expect(ob.engineStatus.omp.phase).toBe("check_error");
		expect(ob.engineStatus.omp.error).toContain("connection reset");
		expect(ob.engineStatus.claude.phase).toBe("ready");
		// No install was started on a flaky link.
		expect(calls.some((c) => c.cmd === "crew_agent_install")).toBe(false);

		const before = calls.filter((c) => c.cmd === "crew_agent_check").length;
		ob.handleEngineCardClick("omp");
		await sleep(20);
		expect(ob.engineStatus.omp.phase).toBe("ready");
		expect(calls.filter((c) => c.cmd === "crew_agent_check").length - before).toBe(1);
	});
});

describe("the sign-in terminal", () => {
	const ptyKills = () =>
		calls.filter((c) => c.cmd === "host_call" && (c.args as { cmd?: string }).cmd === "pty_kill");

	test("is killed when the panel closes, when another engine is picked and when the onboarding ends", () => {
		ob.signinActive = "omp";
		ob.signinPtyId = "p1";
		ob.closeSignin();
		expect(ob.signinPtyId).toBeNull();

		ob.engineStatus = { omp: { phase: "needs_signin" }, claude: { phase: "needs_signin" } };
		ob.signinPtyId = "p2";
		ob.signinActive = "omp";
		ob.handleEngineCardClick("claude");
		ob.signinPtyId = "p3";
		ob.finish();
		const ptys = ptyKills().map((c) => (c.args as { args: { pty: string } }).args.pty);
		expect(ptys).toEqual(["p1", "p2", "p3"]);
	});

	test("a terminal that finishes opening after the panel closed is killed at once", async () => {
		let release;
		const gate = new Promise((r) => (release = r));
		answers.crew_signin_argv = async () => (await gate, ["ssh", "-t", "box", "--", "omp"]);
		answers.pty_create = () => ({ pty: "late" });
		const opening = ob.openSignInTerminal("omp");
		ob.closeSignin();
		release();
		await opening;
		await sleep(10);
		expect(ob.signinPtyId).toBeNull();
		expect(ptyKills().map((c) => (c.args as { args: { pty: string } }).args.pty)).toContain("late");
	});

	test("a terminal that cannot be opened says why and can be tried again", async () => {
		answers.crew_signin_argv = () => {
			throw "no ssh on this computer";
		};
		await ob.openSignInTerminal("omp");
		expect(ob.signinActive).toBe("omp");
		expect(ob.signinError).toContain("no ssh");
		answers.crew_signin_argv = () => ["ssh", "-t", "box", "--", "omp"];
		answers.pty_create = () => ({ pty: "p9" });
		ob.retrySignin();
		await sleep(20);
		expect(ob.signinPtyId).toBe("p9");
		expect(ob.signinError).toBe("");
	});
});

describe("the SSH port field", () => {
	test("can be emptied and retyped: blank is the default, a bad port blocks the form", () => {
		ob.sshTarget = "ubuntu@203.0.113.7";
		ob.portText = "";
		expect(ob.sshPort).toBe(22);
		expect(ob.portInvalid).toBe(false);
		ob.portText = "2222";
		expect(ob.sshPort).toBe(2222);
		for (const bad of ["0", "70000", "22x", "2.5"]) {
			ob.portText = bad;
			expect(ob.portInvalid, bad).toBe(true);
			expect(ob.targetValid, bad).toBe(false);
		}
		ob.portText = "443";
		expect(ob.targetValid).toBe(true);
	});

	test("starting on the connect step skips the tour", () => {
		expect(new Onboarding("connect").step).toBe("connect");
	});
});
