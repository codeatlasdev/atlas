// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import people from "../../../../../../testdata/crew/member_list_people.json" with { type: "json" };
import former from "../../../../../../testdata/crew/member_list_former.json" with { type: "json" };

// The parser over the REAL replies of hostd (written by its serializer: `UPDATE_FIXTURES=1 cargo test -p atlas-host
// crew::tests::members`), never a hand-made shape.
const { canChangeRole, canRemove, displayName, canRevoke, isOwner, myRole, nameOf, ordered, parsePeople } =
	await import("#lib/crew/people/people.ts");
const { canSentence, cannotSentence } = await import("#lib/crew/people/roleText.ts");

test("an owner who named themselves is shown by their name: hostd's placeholder is the only one worded in the app's language", () => {
	const named = structuredClone(people.as_owner);
	named.members[0] = { ...named.members[0], name: "Dani Costa", named: true };
	expect(displayName(parsePeople(named).members[0])).toBe("Dani Costa");
	// The stored record of a named owner has `created_at` 0 as the placeholder does: only `named` tells them apart.
	expect(parsePeople(named).members[0].created_at).toBe(0);
	expect(displayName(parsePeople(people.as_owner).members[0])).toBe("Owner");
});

test("the owner's reply: everyone with their devices, the owner first, and who may do what", () => {
	const p = parsePeople(people.as_owner);
	expect(p.me).toBe("owner");
	expect(isOwner(p)).toBe(true);
	expect(ordered(p).map((x) => x.name)).toEqual(["Owner", "Ana", "Vi"]);
	const ana = p.members.find((x) => x.name === "Ana");
	expect(ana).toMatchObject({ role: "operator", github: { login: "octocat", id: 5 }, invited_by: "owner" });
	expect(ana.devices.map((d) => d.node_id)).toEqual(["node-a"]);
	expect(ana.last_active).toBe(1_700_003_600);
	// Vi never connected: no time was made up.
	expect(p.members.find((x) => x.name === "Vi").last_active).toBeUndefined();
	for (const who of p.members.filter((x) => x.id !== "owner")) {
		expect([canChangeRole(p, who), canRemove(p, who), canRevoke(p, who)]).toEqual([true, true, true]);
	}
	// The owner is none of: a crew has one owner, who cannot be removed or given another role.
	const owner = p.members[0];
	expect([canChangeRole(p, owner), canRemove(p, owner)]).toEqual([false, false]);
});

test("a member's reply: their own entry first, only their devices, and nothing to change but those", () => {
	const p = parsePeople(people.as_member);
	expect(isOwner(p)).toBe(false);
	expect(myRole(p)).toBe("operator");
	expect(ordered(p).map((x) => x.name)).toEqual(["Ana", "Owner", "Vi"]);
	const [me, owner, vi] = ordered(p);
	// "Not shown" is not "none": the other people carry no `devices` at all.
	expect(me.devices).toHaveLength(1);
	expect(owner.devices).toBeUndefined();
	expect(vi.devices).toBeUndefined();
	expect([canChangeRole(p, vi), canRemove(p, vi), canRevoke(p, vi), canRevoke(p, me)]).toEqual([
		false,
		false,
		false,
		true,
	]);
});

test("a person who left is still named for what they did, and an id nobody knows is not made up", () => {
	const p = parsePeople(former);
	expect(p.members.map((x) => x.id)).toEqual(["owner"]);
	expect(nameOf(p, "m-aaaaaaaa")).toBe("Ana");
	expect(p.former[0]).toMatchObject({ role: "operator", name: "Ana" });
	expect(nameOf(p, "m-ffffffff")).toBeNull();
});

test("a reply that is not a list of people is refused, never read as nobody", () => {
	expect(parsePeople({})).toBeNull();
	expect(parsePeople(null)).toBeNull();
	expect(parsePeople({ me: "owner", members: [] })).toBeNull();
	expect(parsePeople({ me: "owner", members: [{ id: "m-1", name: "x", role: "emperor" }] })).toBeNull();
});

test("the role table is worded from hostd's own: what each role can and cannot do", () => {
	const p = parsePeople(people.as_owner);
	const [owner, operator, viewer] = ["owner", "operator", "viewer"].map((r) =>
		p.roles.find((x) => x.role === r),
	);
	expect(canSentence(viewer)).toBe("see crewmates, tasks and the audit");
	expect(canSentence(operator)).toContain("answer cards and approvals");
	expect(cannotSentence(operator)).toContain("manage secrets");
	expect(cannotSentence(operator)).not.toContain("answer cards");
	expect(cannotSentence(owner)).toBe("");
	// Every ability the server lists for a role has a sentence: none is dropped for a word this app lacks.
	const abilities = people.as_owner.abilities.length;
	expect(owner.can).toHaveLength(abilities);
});
