// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => undefined }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { inviteMessage, isInviteInput, endedOf, firstSentence, roleSentences, expiryLabel } =
	await import("./invite.ts");
const roleText = await import("../people/roleText.ts");

// What `invite_create` answers for an operator: ability ids from hostd's role table, never words.
const created = (owner = { name: "Matheus", named: true }) => ({
	invite: {
		id: "i-1",
		role: "operator",
		created_at: 1,
		expires_at: 1_900_000_000,
		created_by: "owner",
		state: "pending",
	},
	token: "ABCDEFGHJKMNPQRS",
	code: "ABCD-EFGH-JKMN-PQRS",
	link: "https://atlas.codeatlas.com.br/join#node=ab&invite=ABCDEFGHJKMNPQRS&v=1",
	app_link: "atlas://crew/join?node=ab&invite=ABCDEFGHJKMNPQRS&v=1",
	node: "ab",
	can: ["see", "task", "answer", "mode"],
	cannot: ["secrets", "budgets"],
	owner,
});

test("the copied message says who invites, where, what the role allows, the link and where to get Atlas", () => {
	const text = inviteMessage(created(), "Ship");
	expect(text).toContain("Matheus invites you to Ship on Atlas as operator.");
	// Written from the table's ability ids, with the app's own words for them.
	expect(text).toContain("You can see crewmates, tasks and the audit, start and cancel tasks");
	expect(text).toContain("You cannot manage secrets and budgets.");
	expect(text).toContain("https://atlas.codeatlas.com.br/join#node=ab&invite=ABCDEFGHJKMNPQRS&v=1");
	expect(text).toContain("https://atlas.codeatlas.com.br/download/");
	expect(text).not.toContain("atlas://");
});

test("an owner who never gave a name is not called Owner: the message is in the first person", () => {
	const text = inviteMessage(created({ name: "Owner", named: false }), "Ship");
	expect(text).toContain("I'm inviting you to Ship on Atlas as operator.");
	expect(text).not.toContain("Owner");
});

// "See crewmates, tasks and the audit" is what a role sees of the whole server: somebody of one project sees that project,
// never the audit, and is told that nothing else shows.
test("an invite to a project says which, that nothing else is seen, and what the role adds", () => {
	const c = created();
	const text = inviteMessage(
		{ ...c, invite: { ...c.invite, projects: [{ group: "g1", name: "AC", role: "operator" }] } },
		"Ship",
	);
	expect(text).toContain("invites you to AC on Ship on Atlas as operator.");
	expect(text).toContain("You see only AC here");
	expect(text).toContain("You can start and cancel tasks");
	expect(text).not.toContain("audit");
	const two = [
		{ group: "g1", name: "AC", role: "viewer" },
		{ group: "g2", name: "Site", role: "viewer" },
	];
	expect(roleSentences("viewer", ["see"], [], two).can).toBe(
		"You see only AC and Site here: its crewmates and their work, and nothing else of this server.",
	);
});

test("the join sheet and the invite message say what People says: one wording, from the same function", () => {
	const row = { role: "operator", can: ["see", "task", "answer"], cannot: ["secrets", "budgets"] };
	const said = roleSentences(row.role, row.can, row.cannot);
	// People shows `canSentence(row)` / `cannotSentence(row)`; the sheet and the message wrap those very lines.
	expect(said.can).toBe(`You can ${roleText.canSentence(row)}.`);
	expect(said.cannot).toBe(`You cannot ${roleText.cannotSentence(row)}.`);
	expect(inviteMessage({ ...created(), can: row.can, cannot: row.cannot }, "Ship")).toContain(said.can);
	// An ability this app does not know is left out instead of printed as an id, and nothing is said when none is left.
	expect(roleSentences("operator", ["see", "teleport"], []).can).toBe(
		`You can ${roleText.canSentence({ can: ["see"] })}.`,
	);
	expect(roleSentences("operator", ["teleport"], []).can).toBe("");
});

test("an invite is told from other pasted text by its scheme or by the join page's fragment", () => {
	for (const yes of [
		"atlas://crew/join?node=ab&invite=ABCDEFGHJKMNPQRS",
		"  ATLAS://crew/join?x=1\n",
		"https://atlas.codeatlas.com.br/join#node=ab&invite=ABCDEFGHJKMNPQRS&v=1",
	])
		expect(isInviteInput(yes)).toBe(true);
	for (const no of [
		"atlas-mobile://pair?node=ab&code=012345",
		"https://example.com/join",
		"atlas://logs/api",
		"012345",
	])
		expect(isInviteInput(no)).toBe(false);
});

test("each way an invite ends has its own kind, and the other refusals are not endings", () => {
	expect(["invite_expired", "invite_used", "invite_revoked", "invite_locked"].map(endedOf)).toEqual([
		"expired",
		"used",
		"revoked",
		"locked",
	]);
	expect(endedOf("unreachable")).toBeNull();
	expect(endedOf("invite_invalid")).toBeNull();
});

test("a crewmate's hello is the first sentence of what it does, cut when it runs on", () => {
	expect(firstSentence("Reviews pull requests. Also triages issues.")).toBe("Reviews pull requests.");
	expect(firstSentence("  Line one\n continues here  ")).toBe("Line one continues here");
	expect(firstSentence("x".repeat(300), 20)).toBe(`${"x".repeat(19)}…`);
});

test("every expiry choice has words of its own", () => {
	const labels = [3600, 86400, 259200, 604800].map(expiryLabel);
	expect(new Set(labels).size).toBe(4);
	expect(labels[1]).toBe("24 hours");
});
