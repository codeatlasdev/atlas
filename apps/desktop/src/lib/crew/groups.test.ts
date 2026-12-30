// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: Atlas Desktop lists crewmates by group across every crew server, from the REAL `group_list` reply and
// `crewmate_list` entries hostd's serializer wrote (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::groups),
// never a hand-written mock. #804 acceptance: with two crew servers the sidebar lists crewmates by group, each group
// naming its server; a server with no groups looks as it does today; a build from before groups keeps showing the
// crewmates.
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/crew_groups.json" with { type: "json" };
import {
	GROUP_CONFIG_CAP,
	GROUP_STATUS_CAP,
	GROUPS_CAP,
	groupActions,
	GroupsReader,
	hasGroupConfig,
	hasGroups,
	hasGroupStatus,
	parseDefaults,
	layout,
	parseGroups,
	parseProjectsInput,
	visibleGroups,
} from "./groups.ts";
import { isSecretName, parseSecretNames } from "./groupConfig.ts";
import { shortcutOrder } from "./crewmateOrder.ts";
import { groupSections } from "./sidebar.ts";
import { normalizeCrewmate } from "./wire.ts";

const A = "crewmate-fixture-a";
const B = "crewmate-fixture-b";
const C = "crewmate-fixture-c";
const crewmateOf = (id: string) =>
	[fixture.crewmate_in_group, fixture.set_group, fixture.crewmate_in_default_group].find((c) => c.id === id);
const entry = (hostKey: string, id: string) => ({ hostKey, crewmate: normalizeCrewmate(crewmateOf(id)) });
const names = { "ssh:one": "box one", "ssh:two": "box two", "ssh:plain": "plain box" };
const hostName = (k: string) => names[k];

// Two crew servers that both made groups (the same shape twice: a group named like another's on the other server is
// the point) and one that never did.
const groups = parseGroups(fixture.group_list);
const servers = [
	{ key: "ssh:one", name: "box one", groups },
	{ key: "ssh:two", name: "box two", groups: groups.slice(0, 1) },
	{ key: "ssh:plain", name: "plain box" },
];
const all = [
	entry("ssh:one", A),
	entry("ssh:one", B),
	entry("ssh:one", C),
	entry("ssh:two", A),
	entry("ssh:plain", C),
];

describe("the real group_list reply", () => {
	test("is read whole: id, name, repositories and members", () => {
		expect(groups).toEqual([
			{
				id: "group-fixture-a",
				name: "Alpha",
				projects: ["https://github.com/acme/alpha"],
				projectKeys: ["github.com/acme/alpha"],
				members: [A, B],
				status: "active",
				defaults: { mode: "edits", engine: { kind: "claude", model: "opus-9" }, authors: ["owner"] },
				teams: [],
			},
			{
				id: "group-fixture-b",
				name: "Beta",
				projects: [],
				projectKeys: [],
				members: [],
				status: "active",
				defaults: {},
				teams: [],
			},
		]);
	});

	test("an unknown key is ignored and a malformed entry or reply is skipped, never thrown on", () => {
		const future = {
			groups: [
				{ ...fixture.group_list.groups[0], max_agents: 2, from_the_future: { x: 1 } },
				{ name: "no id" },
				null,
				7,
			],
		};
		expect(parseGroups(future).map((g) => g.id)).toEqual(["group-fixture-a"]);
		for (const bad of [undefined, null, 7, "x", {}, { groups: "no" }]) expect(parseGroups(bad)).toEqual([]);
	});

	test("the capability gates the call: a crew server without it is not asked", () => {
		expect(hasGroups({ caps: ["crew", GROUPS_CAP] })).toBe(true);
		expect(hasGroups({ caps: ["crew"] })).toBe(false);
		expect(hasGroups(null)).toBe(false);
	});
});

describe("a crewmate of the real crewmate_list", () => {
	test("carries its group only when it is in one", () => {
		expect(fixture.crewmate_in_group.group).toBe("group-fixture-a");
		expect("group" in fixture.crewmate_in_default_group).toBe(false);
		expect(normalizeCrewmate(fixture.crewmate_in_group).group).toBe("group-fixture-a");
	});
});

describe("the sidebar layout with two crew servers", () => {
	const l = layout(all, servers, hostName);

	test("lists every group of every server, each naming its server", () => {
		expect(l.groups.map((g) => [g.hostName, g.name])).toEqual([
			["box one", "Alpha"],
			["box one", "Beta"],
			["box two", "Alpha"],
		]);
	});

	test("a group's crewmates are the ones in it on that server, and the same group name on two servers stays two groups", () => {
		const one = l.groups.find((g) => g.hostKey === "ssh:one" && g.name === "Alpha");
		const two = l.groups.find((g) => g.hostKey === "ssh:two" && g.name === "Alpha");
		expect(one.crewmates.map((c) => c.crewmate.id)).toEqual([A, B]);
		expect(two.crewmates.map((c) => [c.hostKey, c.crewmate.id])).toEqual([["ssh:two", A]]);
	});

	test("a group with no member is still listed", () => {
		const beta = l.groups.find((g) => g.name === "Beta");
		expect(beta.crewmates).toEqual([]);
	});

	test("crewmates of the default group stay under their server, with nothing of the groups", () => {
		expect(
			l.sections.map((s) => [s.hostName, s.projects.flatMap((p) => p.crewmates.map((c) => c.crewmate.id))]),
		).toEqual([
			["box one", [C]],
			["plain box", [C]],
		]);
	});

	test("every crewmate shows exactly once", () => {
		const shown = [
			...l.groups.flatMap((g) => g.crewmates),
			...l.sections.flatMap((s) => s.projects.flatMap((p) => p.crewmates)),
		];
		expect(shown.length).toBe(all.length);
		expect(new Set(shown.map((c) => c.hostKey + c.crewmate.id)).size).toBe(all.length);
	});
});

describe("a server with no groups looks as it does today", () => {
	test("the layout is the sections the sidebar always built, and no group", () => {
		const plain = [entry("ssh:plain", C), entry("ssh:plain", A)];
		const only = [{ key: "ssh:plain", name: "plain box" }];
		const l = layout(plain, only, hostName);
		expect(l.groups).toEqual([]);
		expect(l.sections).toEqual(groupSections(plain, only));
	});

	// A phone or desktop from before groups, or a hostd whose group file cannot be read: the crewmate says it is in a
	// group the list does not know. It must still be listed, under its server.
	test("a crewmate that names a group the server did not list is shown under its server, never hidden", () => {
		const l = layout(
			[entry("ssh:plain", A)],
			[{ key: "ssh:plain", name: "plain box", groups: [] }],
			hostName,
		);
		expect(l.groups).toEqual([]);
		expect(l.sections[0].projects[0].crewmates.map((c) => c.crewmate.id)).toEqual([A]);
	});
});

describe("the order of ⌘1…⌘9 follows what the sidebar shows", () => {
	test("the first mate, then the groups, then the servers' own crewmates", () => {
		const l = layout(all, servers, hostName);
		const order = shortcutOrder(null, l.sections, l.groups).map((e) => `${e.hostKey}/${e.crewmateId}`);
		expect(order).toEqual([`ssh:one/${A}`, `ssh:one/${B}`, `ssh:two/${A}`, `ssh:one/${C}`, `ssh:plain/${C}`]);
	});
});

describe("the hero is left out of the list but not out of its group", () => {
	test("a group keeps its place and says whether it is empty or only has the first mate", () => {
		const l = layout(all, servers, hostName);
		// The first mate of each server is the hero: it is not in the list, whichever group it is in.
		const shown = all.filter((e) => e.crewmate.id !== A);
		const v = visibleGroups(l.groups, shown);
		expect(v.map((g) => [g.hostName, g.name, g.crewmates.length, g.empty])).toEqual([
			["box one", "Alpha", 1, false],
			["box one", "Beta", 0, true],
			["box two", "Alpha", 0, false],
		]);
	});
});

describe("a paused group", () => {
	test("the real group_pause reply says paused, and a status this build does not know holds like a pause", () => {
		const [g] = parseGroups({ groups: [fixture.group_pause] });
		expect(g.status).toBe("paused");
		const future = { ...fixture.group_pause, status: "quarantined" };
		expect(parseGroups({ groups: [future] })[0].status).toBe("paused");
		// A server before group statuses sends none.
		const { status: _, ...old } = fixture.group_pause;
		expect(parseGroups({ groups: [old] })[0].status).toBe("active");
	});

	test("the header offers the one action that undoes the status, and nothing without the capability", () => {
		expect(groupActions("active", true)).toEqual(["pause"]);
		expect(groupActions("paused", true)).toEqual(["resume"]);
		expect(groupActions("paused", false)).toEqual([]);
		expect(hasGroupStatus({ caps: ["crew", GROUP_STATUS_CAP] })).toBe(true);
		expect(hasGroupStatus({ caps: ["crew", GROUPS_CAP] })).toBe(false);
	});

	test("the layout carries the status of each group to its section", () => {
		const paused = parseGroups({ groups: [fixture.group_pause] });
		const l = layout([entry("ssh:one", A)], [{ key: "ssh:one", name: "box one", groups: paused }], hostName);
		expect(l.groups[0].status).toBe("paused");
	});
});

describe("GroupsReader", () => {
	const upgraded = { caps: [GROUPS_CAP] };
	const gate = () => {
		let open: (v: unknown) => void = () => {};
		const p = new Promise((r) => (open = r));
		return { p, open };
	};

	// A server that was upgraded to groups while the window stayed open shows its groups after it reconnects.
	test("asks the capability again after a reset, and not before", async () => {
		const reader = new GroupsReader();
		let info = { caps: [] as string[] };
		let infoCalls = 0;
		const read = () =>
			reader.read(
				async () => (infoCalls++, info),
				async () => fixture.group_list,
			);
		expect(await read()).toEqual([]);
		info = upgraded;
		expect(await read()).toEqual([]);
		expect(infoCalls).toBe(1);
		reader.reset();
		expect(await read()).toEqual(parseGroups(fixture.group_list));
		expect(infoCalls).toBe(2);
	});

	// The pause button is offered from what the same `info` reply said, and forgotten with it on a reset.
	test("reports group_status from the info reply it read, and forgets it on reset", async () => {
		const reader = new GroupsReader();
		const list = async () => fixture.group_list;
		await reader.read(async () => ({ caps: [GROUPS_CAP, GROUP_STATUS_CAP] }), list);
		expect(reader.statusCap).toBe(true);
		reader.reset();
		expect(reader.statusCap).toBe(false);
		await reader.read(async () => ({ caps: [GROUPS_CAP] }), list);
		expect(reader.statusCap).toBe(false);
	});

	// Two overlapping reads: the older one answers last and must not replace the newer one's list.
	test("a reply that arrives after a newer read started is dropped", async () => {
		const reader = new GroupsReader();
		const slow = gate();
		const older = reader.read(
			async () => upgraded,
			() => slow.p,
		);
		const newer = await reader.read(
			async () => upgraded,
			async () => ({ groups: [{ id: "g2", name: "New" }] }),
		);
		expect(newer?.map((g) => g.id)).toEqual(["g2"]);
		slow.open({ groups: [{ id: "g1", name: "Old" }] });
		expect(await older).toBeNull();
	});

	test("a failing call throws and leaves the capability unasked", async () => {
		const reader = new GroupsReader();
		await expect(
			reader.read(
				async () => {
					throw new Error("down");
				},
				async () => ({}),
			),
		).rejects.toThrow("down");
		expect(
			await reader.read(
				async () => upgraded,
				async () => fixture.group_list,
			),
		).toHaveLength(parseGroups(fixture.group_list).length);
	});
});

// #805: what a group carries for its members, from the replies hostd's own serializer wrote.
describe("group instructions, secrets and defaults (#805)", () => {
	test("group_instructions is the text and nothing else; group_secrets lists names and never a value", () => {
		expect(fixture.group_instructions).toEqual({ id: "group-fixture-a", text: "Reports are in Portuguese." });
		expect(parseSecretNames(fixture.group_secrets)).toEqual(["GITHUB_TOKEN"]);
		expect(JSON.stringify(fixture)).not.toContain("fixture-never-in-a-reply");
	});

	test("the defaults a set command answers are the ones the list shows", () => {
		expect(parseGroups({ groups: [fixture.group_defaults_set] })[0].defaults).toEqual(groups[0].defaults);
	});

	test("a server before group config sends no defaults: none, not a crash", () => {
		const old = { groups: [{ id: "g", name: "G" }] };
		expect(parseGroups(old)[0].defaults).toEqual({});
		expect(hasGroupConfig({ caps: ["crew", GROUPS_CAP] })).toBe(false);
		expect(hasGroupConfig({ caps: ["crew", GROUP_CONFIG_CAP] })).toBe(true);
	});

	test("a default of an unexpected type is dropped, never trusted", () => {
		expect(parseDefaults({ mode: "yolo", engine: { kind: 3 }, authors: ["owner", 7] })).toEqual({
			authors: ["owner"],
		});
		for (const bad of [undefined, null, 7, "x"]) expect(parseDefaults(bad)).toEqual({});
		expect(parseSecretNames({ names: ["A", 1, null] })).toEqual(["A"]);
		expect(parseSecretNames(null)).toEqual([]);
	});

	test("a secret name is an environment variable name, as hostd checks it", () => {
		for (const ok of ["GITHUB_TOKEN", "_x", "a1"]) expect(isSecretName(ok)).toBe(true);
		for (const bad of ["", "1A", "has space", "A-B", "x".repeat(129)]) expect(isSecretName(bad)).toBe(false);
	});

	test("the reader learns the capability from info and forgets it on reset", async () => {
		const reader = new GroupsReader();
		const info = async () => ({ caps: [GROUPS_CAP, GROUP_STATUS_CAP, GROUP_CONFIG_CAP] });
		await reader.read(info, async () => fixture.group_list);
		expect(reader.configCap).toBe(true);
		reader.reset();
		expect(reader.configCap).toBe(false);
	});
});

// #806: what the owner types in the group's repositories question becomes the list hostd normalizes and checks.
test("the repositories a person types: spaces or commas separate them, a lone dash is the empty list", () => {
	expect(
		parseProjectsInput("https://github.com/a/b  git@github.com:a/c.git,https://github.com/a/d\n"),
	).toEqual(["https://github.com/a/b", "git@github.com:a/c.git", "https://github.com/a/d"]);
	expect(parseProjectsInput("-")).toEqual([]);
	expect(parseProjectsInput("  ")).toEqual([]);
	expect(parseProjectsInput("https://github.com/a/-")).toEqual(["https://github.com/a/-"]);
});
