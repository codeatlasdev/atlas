// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { beforeEach, describe, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import fixture from "../../../../../../testdata/crew/crew_voice.json" with { type: "json" };

// Offline, unreachable or unauthorized used to read as "Needs a newer crew server" and turned the microphone off as
// unsupported: every failure of `crew_voice_status` became `null`. Only hostd's own "unknown command" says an older
// server cannot do dictation; any other failure is a server that did not answer, said as such, with a retry.
let reply: () => unknown = () => fixture.status_on;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd: string, a: { cmd: string }) => {
		if (a.cmd === "crew_voice_status") return reply();
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { voiceStatus } = await import("./status.svelte.ts");
const { voiceStatusText } = await import("./statusText.ts");

beforeEach(() => {
	voiceStatus.byHost = {};
	voiceStatus.loaded = {};
	voiceStatus.errors = {};
	reply = () => fixture.status_on;
});

describe("crew_voice_status failures", () => {
	test("an older hostd that does not know the command is unsupported", async () => {
		reply = () => {
			throw { code: "hostd.unknown_command", args: { command: "crew_voice_status" }, message: "older" };
		};
		await voiceStatus.load("ssh:me@box");
		expect(voiceStatus.loaded["ssh:me@box"]).toBe(true);
		expect(voiceStatus.of("ssh:me@box")).toBeNull();
		expect(voiceStatus.errors["ssh:me@box"]).toBeUndefined();
	});

	test("a server that did not answer is an error with its reason, never unsupported", async () => {
		reply = () => {
			throw "ssh:me@box is unreachable: connection timed out";
		};
		await voiceStatus.load("ssh:me@box");
		expect(voiceStatus.loaded["ssh:me@box"]).toBeUndefined();
		expect(voiceStatus.errors["ssh:me@box"]).toContain("timed out");
		expect(voiceStatusText(undefined, voiceStatus.errors["ssh:me@box"])).toContain("timed out");
	});

	test("an error keeps what was known, and the next good answer clears it", async () => {
		await voiceStatus.load("");
		expect(voiceStatus.of("").enabled).toBe(true);
		reply = () => {
			throw "connection reset";
		};
		await voiceStatus.load("");
		expect(voiceStatus.of("").enabled).toBe(true);
		expect(voiceStatus.errors[""]).toContain("reset");
		reply = () => fixture.status_on;
		await voiceStatus.load("");
		expect(voiceStatus.errors[""]).toBeUndefined();
	});
});
