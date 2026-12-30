// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The join form against the shell's real answers: what it needs before Join is on, what a refusal turns into, and that
// a join that worked ends the onboarding on the server it joined. Only the Tauri boundary is fake.
const NODE = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
let joinCalls: Record<string, unknown>[] = [];
let codeKind: () => unknown = () => "pair";
let outcome: () => unknown = () => ({ key: `iroh:${NODE}`, name: "Ship", already: false });

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: Record<string, unknown>) => {
		if (cmd === "crew_servers_join") {
			joinCalls.push(a);
			return outcome();
		}
		if (cmd === "crew_code_kind") return codeKind();
		if (cmd === "host_call") return { crewmates: [], paused: false };
		return undefined;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { JoinForm } = await import("./joinForm.svelte.ts");

afterEach(() => {
	joinCalls = [];
	codeKind = () => "pair";
	outcome = () => ({ key: `iroh:${NODE}`, name: "Ship", already: false });
});

test("Join is off with a reason until the field holds a link, or a code and the server's id", () => {
	const f = new JoinForm(() => {});
	expect(f.canSubmit).toBe(false);
	expect(f.reason).toContain("Paste the link");
	f.input = "hello";
	expect(f.reason).toContain("not a code or a link");
	f.input = "012 345";
	expect(f.needsNode).toBe(true);
	expect(f.canSubmit).toBe(false);
	expect(f.reason).toContain("server ID");
	f.node = NODE;
	expect(f.canSubmit).toBe(true);
	f.input = `atlas-mobile://pair?node=${NODE}&code=012345`;
	f.node = "";
	expect(f.needsNode).toBe(false);
	expect(f.canSubmit).toBe(true);
});

test("a join that works hands the server's key on, sending the id only with a bare code", async () => {
	const keys: string[] = [];
	const f = new JoinForm((k) => keys.push(k));
	f.input = "012345";
	f.node = NODE;
	await f.submit();
	expect(joinCalls).toEqual([{ input: "012345", node: NODE, name: null }]);
	expect(keys).toEqual([`iroh:${NODE}`]);
	expect(f.busy).toBe(false);

	const g = new JoinForm(() => {});
	g.input = `atlas-mobile://pair?node=${NODE}&code=012345`;
	g.node = "left over from a code";
	await g.submit();
	expect(joinCalls[1].node).toBeNull();
});

test("a refusal stays on the form in plain words, with the shell's own text under it, and typing clears it", async () => {
	outcome = () => {
		throw { kind: "code_expired", detail: "no pairing in progress" };
	};
	const keys: string[] = [];
	const f = new JoinForm((k) => keys.push(k));
	f.input = `atlas-mobile://pair?node=${NODE}&code=012345`;
	await f.submit();
	expect(keys).toEqual([]);
	// The field holds a link, so it is the link that has run out.
	expect(f.failure.title).toBe("That link is wrong or has run out");
	expect(f.failure.detail).toBe("no pairing in progress");
	expect(f.failure.retry).toBe(false);
	f.edited();
	expect(f.failure).toBeNull();
});

test("an unreachable server offers Retry, and the same form can try again", async () => {
	let fail = true;
	outcome = () => {
		if (fail) throw { kind: "unreachable", detail: "no answer within 15s" };
		return { key: `iroh:${NODE}`, name: "Ship", already: false };
	};
	const keys: string[] = [];
	const f = new JoinForm((k) => keys.push(k));
	f.input = `atlas-mobile://pair?node=${NODE}&code=012345`;
	await f.submit();
	expect(f.failure.title).toBe("Can't reach the server");
	expect(f.failure.retry).toBe(true);
	fail = false;
	await f.submit();
	expect(f.failure).toBeNull();
	expect(keys).toEqual([`iroh:${NODE}`]);
});

test("a wrong code is worded by what the field holds: a pasted link says the link is wrong", async () => {
	outcome = () => {
		throw { kind: "bad_code", detail: "bad code" };
	};
	const f = new JoinForm(() => {});
	f.input = `atlas-mobile://pair?node=${NODE}&code=012345`;
	await f.submit();
	expect(f.failure.title).toBe("That link is wrong or has run out");
	expect(f.failure.body).toContain("new link");
	f.input = "012 345";
	f.node = NODE;
	await f.submit();
	expect(f.failure.title).toBe("That code is wrong");
	expect(f.failure.body).toContain("six digits");
});

test("an invite pasted here is read on the join sheet, not paired as a code, and the server's id goes with a typed code", async () => {
	const { joinSheet } = await import("../invite/joinSheetState.svelte.ts");
	const keys: string[] = [];
	const f = new JoinForm((k) => keys.push(k));
	f.input = `atlas://crew/join?node=${NODE}&invite=ABCDEFGHJKMNPQRS&v=1`;
	expect(f.canSubmit).toBe(true);
	await f.submit();
	expect(joinCalls).toEqual([]);
	expect(joinSheet.open && joinSheet.link).toBe(f.input.trim());
	expect(f.busy).toBe(false);
	joinSheet.close();

	// An invite's own code is told from the six digits, and needs the server's id like they do.
	const g = new JoinForm(() => {});
	g.input = "abcd-efgh-jkmn-pqrs";
	expect(g.kind).toBe("invite_code");
	expect(g.needsNode).toBe(true);
	expect(g.canSubmit).toBe(false);
	g.node = NODE;
	expect(g.canSubmit).toBe(true);
	await g.submit();
	expect(joinSheet.node).toBe(NODE);
	joinSheet.close();
});

test("a short code joins with no server id; one that stands for an invite opens the sheet", async () => {
	const keys: string[] = [];
	const f = new JoinForm((k) => keys.push(k));
	f.input = "k7qf2 m9xtp";
	expect(f.needsNode).toBe(false);
	expect(f.canSubmit).toBe(true);
	f.node = "left over";
	await f.submit();
	expect(joinCalls).toEqual([{ input: "k7qf2 m9xtp", node: null, name: null }]);
	expect(keys).toEqual([`iroh:${NODE}`]);

	const { joinSheet } = await import("../invite/joinSheetState.svelte.ts");
	codeKind = () => "invite";
	await f.submit();
	expect(joinCalls).toHaveLength(1);
	expect(joinSheet.open && joinSheet.link).toBe("k7qf2 m9xtp");
	joinSheet.close();
});

test("each way a short code fails is said with what to do", async () => {
	const f = new JoinForm(() => {});
	f.input = "K7QF2-M9XTP";
	const failing = async (kind: string) => {
		codeKind = () => {
			throw { kind, detail: "" };
		};
		await f.submit();
		return f.failure;
	};
	expect(await failing("code_unknown")).toMatchObject({ title: "No computer shows that code", retry: false });
	expect(await failing("offline")).toMatchObject({ title: "This computer is offline", retry: true });
	expect(await failing("unreachable")).toMatchObject({ title: "Can't reach the server", retry: true });
	expect(await failing("bad_link")).toMatchObject({ title: "That code is for something else" });
	expect(joinCalls).toEqual([]);
});
