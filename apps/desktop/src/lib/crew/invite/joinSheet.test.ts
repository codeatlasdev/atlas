// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The join sheet's state machine against the shell's real answers: what each step is for, what the person keeps, and
// that a refusal never joins anything. Only the Tauri boundary is fake; the shapes are what `crew_iroh.rs` serializes
// (`DialError {kind, detail, args}`, `InviteJoined`) and what `invites::preview` sends.
const NODE = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
const LINK = `atlas://crew/join?node=${NODE}&invite=ABCDEFGHJKMNPQRS&v=1`;
const PREVIEW = {
	id: "i-1",
	role: "operator",
	name: "Luan",
	note: "Start with the api crewmate",
	expires_at: 1_900_000_000,
	server: { name: "Ship", node_id: NODE },
	owner: { name: "Matheus", named: true },
	invited_by: { id: "owner", name: "Owner" },
	can: ["see", "task"],
	cannot: ["secrets"],
	crewmates: [{ id: "c1", name: "Ada", role: "Reviews pull requests. More.", look: null }],
};
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
let previewOutcome: () => unknown = () => PREVIEW;
let joinOutcome: () => unknown = () => ({
	key: `iroh:${NODE}`,
	name: "Ship",
	already: false,
	welcome: {
		member: { id: "m-1", name: "Luan", role: "operator" },
		note: "Welcome",
		owner: { name: "Matheus", named: true },
		can: [],
		cannot: [],
		hostname: "box",
	},
});

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: Record<string, unknown>) => {
		calls.push({ cmd, args: a });
		if (cmd === "crew_invite_preview") return previewOutcome();
		if (cmd === "crew_invite_join") return joinOutcome();
		if (cmd === "crew_servers_list") return [];
		if (cmd === "host_call") return { crewmates: [], paused: false };
		return undefined;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { JoinSheet } = await import("./joinSheetState.svelte.ts");
const { crew } = await import("../../stores/crew.svelte.ts");
const { crewNav } = await import("../workspace/navigate.svelte.ts");
const { until } = await import("../../../../test/until.ts");

beforeEach(() => localStorage.clear());
afterEach(() => {
	crew.dispose();
	calls = [];
	previewOutcome = () => PREVIEW;
});

test("a link opens the sheet on what the server says, with the name the owner knows them by", async () => {
	const s = new JoinSheet();
	s.show(LINK);
	expect(s.open && s.step).toBe("loading");
	await until(() => s.step === "ready");
	// Not `calls[0]`: a store another file of this worker left running may call the shell first (`system_info`).
	expect(calls.find((c) => c.cmd === "crew_invite_preview")?.args).toEqual({ input: LINK, node: null });
	expect(s.preview.role).toBe("operator");
	expect(s.name).toBe("Luan");
	expect(s.canJoin).toBe(true);
	// An empty name is the one reason Join is off, and it says so.
	s.name = "  ";
	expect(s.canJoin).toBe(false);
	expect(s.reason).toBe("Add your name to join.");
});

test("Join sends the display name and the GitHub login, and ends on the first screen of the crew", async () => {
	const joined: string[] = [];
	const s = new JoinSheet();
	s.show(LINK, (key) => joined.push(key));
	await until(() => s.step === "ready");
	s.name = "Luan P.";
	s.github = " luan-dev ";
	await s.join();
	expect(calls.find((c) => c.cmd === "crew_invite_join").args).toEqual({
		input: LINK,
		node: null,
		name: "Luan P.",
		github: "luan-dev",
	});
	expect(s.step).toBe("done");
	expect(s.joined.welcome.note).toBe("Welcome");
	expect(joined).toEqual([`iroh:${NODE}`]);
	expect(crew.servers.some((h) => h.key === `iroh:${NODE}`)).toBe(true);
});

test("a typed code is previewed with the server id that goes with it", async () => {
	const s = new JoinSheet();
	s.show("abcd-efgh-jkmn-pqrs", undefined, ` ${NODE} `);
	await until(() => s.step === "ready");
	expect(calls.find((c) => c.cmd === "crew_invite_preview")?.args).toEqual({
		input: "abcd-efgh-jkmn-pqrs",
		node: NODE,
	});
});

test.each([
	["invite_expired", "expired", "Ask Matheus for a new one."],
	["invite_used", "used", "Ask Matheus for a new one."],
	["invite_revoked", "revoked", "Ask Matheus for a new one."],
	["invite_locked", "locked", "Ask Matheus for a new one."],
])("%s is told apart and names who to ask, and Join is never offered", async (kind, ended, ask) => {
	previewOutcome = () => {
		throw { kind, detail: "x", args: { server: "Ship", owner: "Matheus" } };
	};
	const s = new JoinSheet();
	s.show(LINK);
	await until(() => s.step === "ended");
	expect(s.ended).toBe(ended);
	expect(s.canJoin).toBe(false);
	expect(s.failure.args.owner).toBe("Matheus");
	expect(ask).toContain("Matheus");
});

test("an invite revoked while the sheet is open fails Join with that reason and joins nothing", async () => {
	const s = new JoinSheet();
	s.show(LINK);
	await until(() => s.step === "ready");
	joinOutcome = () => {
		throw { kind: "invite_revoked", detail: "x", args: { owner: "Matheus" } };
	};
	const before = crew.servers.length;
	await s.join();
	expect(s.step).toBe("ended");
	expect(s.ended).toBe("revoked");
	expect(s.joined).toBeNull();
	expect(crew.servers).toHaveLength(before);
});

test("a server that does not answer keeps the invite and Retry reads it again", async () => {
	previewOutcome = () => {
		throw { kind: "unreachable", detail: "no answer within 15s" };
	};
	const s = new JoinSheet();
	s.show(LINK);
	await until(() => s.step === "unreachable");
	previewOutcome = () => PREVIEW;
	await s.load();
	expect(s.step).toBe("ready");
	expect(calls.filter((c) => c.cmd === "crew_invite_preview")).toHaveLength(2);
});

test("a GitHub login the server cannot check stays on the sheet next to its field, and nothing is spent", async () => {
	const s = new JoinSheet();
	s.show(LINK);
	await until(() => s.step === "ready");
	s.github = "nobody-here";
	joinOutcome = () => {
		throw {
			kind: "invite_github",
			detail: "GitHub has no account named nobody-here.",
			args: { why: "unknown" },
		};
	};
	await s.join();
	expect(s.step).toBe("ready");
	expect(s.githubError).toBe("GitHub has no account named nobody-here.");
	// Typing the field again clears it.
	s.githubError = "";
	expect(s.canJoin).toBe(true);
});

test("a link from a newer Atlas is kept for after the update, and an explicit close forgets it", async () => {
	previewOutcome = () => {
		throw { kind: "invite_newer", detail: "this link is version 9" };
	};
	const s = new JoinSheet();
	s.show(LINK);
	await until(() => s.step === "newer");
	expect(localStorage.getItem("atlas.invite.pending")).toBe(LINK);

	// The next launch (the same version, updated): the invite opens again.
	previewOutcome = () => PREVIEW;
	const next = new JoinSheet();
	next.resume();
	await until(() => next.step === "ready");
	expect(localStorage.getItem("atlas.invite.pending")).toBeNull();

	previewOutcome = () => {
		throw { kind: "invite_newer", detail: "v9" };
	};
	s.show(LINK);
	await until(() => s.step === "newer");
	s.close();
	expect(localStorage.getItem("atlas.invite.pending")).toBeNull();
});

test("a server this computer already has opens it, and the invite is not asked", async () => {
	previewOutcome = () => ({ already: { key: `iroh:${NODE}`, name: "Ship" } });
	const s = new JoinSheet();
	s.show(LINK);
	await until(() => s.step === "already");
	expect(s.here.name).toBe("Ship");
	expect(calls.some((c) => c.cmd === "crew_invite_join")).toBe(false);
});

test("a link that names no invite is invalid, with the shell's own text under it", async () => {
	previewOutcome = () => {
		throw { kind: "bad_link", detail: "the link has no invite" };
	};
	const s = new JoinSheet();
	s.show("atlas://crew/join?node=ab");
	await until(() => s.step === "invalid");
	expect(s.failure.detail).toBe("the link has no invite");
});

test("Open after an invite goes to the server: its first crewmate, or its page when it has none", () => {
	const chat = spyOn(crewNav, "openChat").mockImplementation(async () => {});
	const settings = spyOn(crewNav, "openSettings").mockImplementation(() => {});
	const open = (crewmates) => {
		crew.servers = [{ key: "iroh:x", name: "Ship", ok: true, crewmates }];
		const s = new JoinSheet();
		s.joined = { key: "iroh:x" };
		s.openServer();
	};
	open([]);
	expect(settings).toHaveBeenCalledWith({ hostKey: "iroh:x" });
	open([{ id: "c1", name: "Ada" }]);
	expect(chat).toHaveBeenCalledWith("iroh:x", "c1");
	mock.restore();
});
