// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { parsePeople } from "#lib/crew/people/people.ts";
import { tauriMock } from "../../../../test/tauri.ts";

// #1316: who wrote a message and who answered a card. The records are the ones hostd writes (testdata/crew); the contract with
// #1317 is that an `end_user` author reads "Eduardo (via Koatla)" with nothing else to build.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => ({}) }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const { answeredLine, answeredByOther } = await import("./answeredBy.ts");
const { answererAsAuthor, authorName, authorNamed, isShared, parseAnsweredBy, parseAuthor } =
	await import("./authors.ts");
const { hereLine, parsePresencePush, typingLine } = await import("./presence.ts");
const { hasOwners, mineOf, parseAttention } = await import("#lib/crew/attention.ts");

const fx = (name: string) =>
	JSON.parse(readFileSync(new URL(`../../../../../../testdata/crew/${name}`, import.meta.url), "utf8"));
// Ana (operator, asks) and Vi (viewer) on a server with members; the asker is Ana.
const people = parsePeople(fx("member_list_people.json").as_member);

describe("who wrote a message", () => {
	test("a member is named as the People list has them now; the asker is You", () => {
		const ana = { kind: "member", id: people.me, name: "Old name" };
		expect(authorName(ana, people)).toBe("You");
		expect(authorNamed(ana, people)).toBe(people.members.find((m) => m.id === people.me).name);
		const vi = people.members.find((m) => m.id !== people.me && m.id !== "owner");
		expect(authorName({ kind: "member", id: vi.id, name: "Was called this" }, people)).toBe(vi.name);
		// One who left keeps the name they had.
		expect(authorName({ kind: "member", id: "m-gone", name: "Cy" }, people)).toBe("Cy");
	});

	test("a person outside the crew reads 'Eduardo (via Koatla)', never 'You', whatever their id", () => {
		const eduardo = parseAuthor({ kind: "end_user", id: people.me, name: "Eduardo", via: "Koatla" });
		expect(eduardo).toEqual({ kind: "end_user", id: people.me, name: "Eduardo", via: "Koatla" });
		expect(authorName(eduardo, people)).toBe("Eduardo (via Koatla)");
		expect(authorName({ kind: "end_user", id: "u1", name: "Eduardo" }, people)).toBe("Eduardo");
	});

	test("an author with no name is no author, and an unknown kind is a member", () => {
		expect(parseAuthor({ kind: "member", id: "x", name: "" })).toBeNull();
		expect(parseAuthor(null)).toBeNull();
		expect(parseAuthor({ kind: "robot", id: "x", name: "R" }).kind).toBe("member");
	});

	test("the chat is shared only when someone besides the owner is on the server", () => {
		expect(isShared(people)).toBe(true);
		expect(isShared({ ...people, active: false })).toBe(false);
		expect(isShared({ ...people, members: people.members.slice(0, 1) })).toBe(false);
		expect(isShared(null)).toBe(false);
	});
});

describe("who answered, and from where", () => {
	const by = fx("approval_done_answered_by.json");

	test("hostd's record keeps the device, and an unknown one is dropped, not guessed", () => {
		expect(parseAnsweredBy(by.answered_by)).toMatchObject({ name: "Ana", device: "telegram" });
		expect(parseAnsweredBy({ ...by.answered_by, device: "fax" }).device).toBeUndefined();
		expect(parseAnsweredBy({ member: "x", name: "", at: 1 })).toBeNull();
		expect(
			answererAsAuthor(
				parseAnsweredBy({ member: "u", name: "Eduardo", at: 1, kind: "end_user", via: "Koatla" }),
			),
		).toEqual({ kind: "end_user", id: "u", name: "Eduardo", via: "Koatla" });
	});

	test("a call another person answered says where, and a server from before the device says nothing of it", () => {
		const other = answeredByOther(by);
		expect(other.answer.device).toBe("telegram");
		expect(answeredLine({ allow: true, by: "Ana", device: "phone" }, "12:00")).toBe(
			"Answered by Ana · 12:00 · phone · Allowed",
		);
		expect(answeredLine({ allow: false, by: "Ana", device: "desktop" }, "12:00")).toBe(
			"Answered by Ana · 12:00 · computer · Denied",
		);
		expect(answeredLine({ allow: true, by: "Ana" }, "12:00")).toBe("Answered by Ana · 12:00 · Allowed");
	});
});

describe("who has the chat open", () => {
	const here = [
		{ id: "m-vi", name: "Vi", device: "phone", typing: true },
		{ id: people.me, name: "Ana", device: "desktop", typing: false },
		{ id: "m-cy", name: "Cy", device: "desktop", typing: true },
	];
	const nameOf = (h) => h.name;

	test("a push is read as the people of one crewmate's chat; anything else is not one", () => {
		expect(parsePresencePush({ ev: "crew_presence", crewmate_id: "c1", people: here }).people).toHaveLength(
			3,
		);
		expect(parsePresencePush({ ev: "crew_presence", crewmate_id: "c1", people: "x" }).people).toEqual([]);
		expect(parsePresencePush({ ev: "crewmate_task", crewmate_id: "c1" })).toBeNull();
	});

	test("the lines never name the asker, and they count the rest", () => {
		expect(hereLine(here, people.me, nameOf)).toBe("Vi and Cy are here");
		expect(typingLine(here, people.me, nameOf)).toBe("Vi and Cy are typing…");
		expect(typingLine(here.slice(0, 2), people.me, nameOf)).toBe("Vi is typing…");
		expect(typingLine([here[1]], people.me, nameOf)).toBe("");
		const many = [...here, { id: "m-di", name: "Di", device: "phone", typing: false }];
		expect(hereLine(many, people.me, nameOf)).toBe("Vi and 2 others are here");
	});
});

describe("Needs you: Mine and Everyone", () => {
	const entry = (id, forMember) => ({ id, ...(forMember ? { forMember } : {}) });

	test("Mine keeps what is for the asker and what no one owns; Everyone keeps all", () => {
		const list = [entry("a", "m-ana"), entry("b", "m-vi"), entry("c")];
		expect(mineOf(list, "m-ana").map((e) => e.id)).toEqual(["a", "c"]);
		expect(hasOwners(list)).toBe(true);
		expect(hasOwners([entry("c")])).toBe(false);
	});

	test("hostd's `for` and `asked_by` are read from the entry", () => {
		const [e] = parseAttention({
			entries: [
				{
					id: "card:t1",
					kind: "card",
					crewmate_id: "c1",
					crewmate_name: "Pat",
					task_id: "t1",
					since: 1,
					age_s: 2,
					answer: { via: "crewmate_action_answer" },
					for: "m-ana",
					asked_by: { kind: "member", id: "m-ana", name: "Ana" },
				},
			],
		});
		expect(e.forMember).toBe("m-ana");
		expect(e.askedBy).toEqual({ kind: "member", id: "m-ana", name: "Ana" });
	});
});
