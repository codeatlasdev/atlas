// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

// The owner's dialog against hostd's real shapes: what `invite_create` is sent, what the table hint reads, and that a
// refusal (a role that cannot) stays on the form with its cause.
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
let create: () => unknown;
let caps: unknown;
const CREATED = {
	invite: {
		id: "i-1",
		role: "viewer",
		created_at: 1,
		expires_at: 1_900_000_000,
		created_by: "owner",
		state: "pending",
	},
	token: "ABCDEFGHJKMNPQRS",
	code: "ABCD-EFGH-JKMN-PQRS",
	link: "https://atlas.codeatlas.com.br/join#invite=ABCDEFGHJKMNPQRS",
	app_link: "atlas://crew/join?invite=ABCDEFGHJKMNPQRS",
	node: "ab",
	can: ["see"],
	cannot: ["task"],
	owner: { name: "Owner", named: false },
};

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd: string, a: { cmd?: string; args?: Record<string, unknown> }) => {
		if (cmd !== "host_call") return undefined;
		calls.push({ cmd: a.cmd, args: a.args });
		if (a.cmd === "invite_create") return create();
		if (a.cmd === "info") return { caps };
		if (a.cmd === "member_list") return { roles: [{ role: "viewer", can: ["see"], cannot: ["task"] }] };
		return {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { InviteForm } = await import("./inviteForm.svelte.ts");

afterEach(() => {
	calls = [];
});

test("the choices are what hostd is sent, with an empty name and note left out", async () => {
	create = () => CREATED;
	const got: string[] = [];
	const f = new InviteForm(
		() => "ssh:atlas-crew@box",
		() => "Ship",
		(c) => got.push(c.code),
	);
	f.role = "viewer";
	f.expiry = 7 * 24 * 3600;
	await f.create();
	expect(calls).toEqual([
		{
			cmd: "invite_create",
			args: { host: "ssh:atlas-crew@box", role: "viewer", expires_in_s: 604800 },
		},
	]);
	expect(f.phase).toBe("done");
	expect(got).toEqual(["ABCD-EFGH-JKMN-PQRS"]);
	expect(f.message).toContain("I'm inviting you to Ship on Atlas as viewer.");

	f.again();
	f.name = " Luan ";
	f.note = "Hello";
	await f.create();
	expect(calls[1].args).toMatchObject({ name: "Luan", note: "Hello", role: "viewer" });
});

// hostd takes a role or projects: with both, or a role beside the project, an older server would give the whole of it.
test("an invite to a project is sent with the role in it and no role on the server", async () => {
	create = () => CREATED;
	caps = ["crew_invites", "project_members"];
	const f = new InviteForm(
		() => "ssh:x@y",
		() => "Ship",
	);
	f.project = "g-ac";
	await f.loadCaps();
	await f.create();
	expect(calls.at(-1)).toEqual({
		cmd: "invite_create",
		args: { host: "ssh:x@y", projects: [{ group: "g-ac", role: "operator" }], expires_in_s: 86400 },
	});
	// One that cannot keep a person to a project is not asked to: the form says so and goes back to the server.
	caps = ["crew_invites"];
	await f.loadCaps();
	expect([f.perProject, f.project]).toEqual([false, ""]);
});

test("the default is Operator for a day, and the hint under the role is read from hostd's table", async () => {
	create = () => CREATED;
	const f = new InviteForm(
		() => "ssh:x@y",
		() => "Ship",
	);
	expect([f.role, f.expiry]).toEqual(["operator", 86400]);
	await f.loadRoles();
	expect(f.roles).toEqual([{ role: "viewer", can: ["see"], cannot: ["task"] }]);
});

test("a refusal stays on the form with its cause, nothing is shown as made, and Try again keeps the choices", async () => {
	create = () => {
		throw new Error("only the owner can manage members: your role on this crew is operator");
	};
	const f = new InviteForm(
		() => "iroh:ab",
		() => "Ship",
	);
	f.name = "Luan";
	await f.create();
	expect(f.phase).toBe("failed");
	expect(f.created).toBeNull();
	expect(f.error).toContain("only the owner");
	expect(f.name).toBe("Luan");
	create = () => CREATED;
	await f.create();
	expect(f.phase).toBe("done");
});

test("a second click while the invite is being made makes no second invite", async () => {
	let release: (v: unknown) => void;
	create = () => new Promise((r) => (release = r));
	const f = new InviteForm(
		() => "iroh:ab",
		() => "Ship",
	);
	const first = f.create();
	await f.create();
	expect(calls.filter((c) => c.cmd === "invite_create")).toHaveLength(1);
	release(CREATED);
	await first;
	expect(f.phase).toBe("done");
});
