// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: the desktop reads teams, charters and `reports_to` (#698) from the REAL `group_list`, `crewmate_list` and
// `crew_policy_get` payloads hostd's serializer wrote (`UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::org`),
// never a hand-written mock. A key of an unexpected type is dropped, never trusted; a server that predates the
// capability keeps working unchanged.
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/crew_org.json" with { type: "json" };
import { GroupsReader, parseGroups } from "./groups.ts";
import {
	ORG_CAP,
	charterOf,
	hasOrg,
	parseCharter,
	parseOrg,
	parseTeamPolicy,
	parseTeams,
	teamHasBudget,
} from "./org.ts";
import { normalizeCrewmate } from "./wire.ts";

const byName = (name: string) => fixture.crewmate_list.crewmates.find((c) => c.name === name);

describe("the real group_list: mission and teams", () => {
	const [atlas] = parseGroups(fixture.group_list);

	test("a group carries its mission and its teams with their members and a summary of their policy", () => {
		expect(atlas.mission).toBe("Keep Atlas shipping.");
		expect(atlas.teams).toHaveLength(1);
		const [builders] = atlas.teams;
		expect(builders.name).toBe("Builders");
		expect(builders.members.sort()).toEqual(["crewmate-aria", "crewmate-bo"]);
		expect(builders.policy).toEqual({ rules: 1, budget: true });
	});

	test("a group of a server that predates teams has none, and no mission", () => {
		const [old] = parseGroups({ groups: [{ id: "g", name: "Old", members: [], projects: [] }] });
		expect(old.teams).toEqual([]);
		expect(old.mission).toBeUndefined();
	});

	test("an entry without an id or a name is skipped and an unreadable policy is said", () => {
		expect(parseTeams([{ name: "x" }, { id: "t" }, null, 3])).toEqual([]);
		const [t] = parseTeams([
			{ id: "t", name: "T", members: ["a", 3], policy: { rules: 0, budget: false, error: "bad" } },
		]);
		expect(t.members).toEqual(["a"]);
		expect(t.policy.error).toBe("bad");
	});
});

describe("the real crewmate_list: where a crewmate sits", () => {
	test("team, manager and charter come through as hostd wrote them", () => {
		expect(parseOrg(byName("Aria").org)).toEqual({
			team: "team-builders",
			reports_to: "crewmate-boss",
			charter: { mission: "Own the phone app.", owns: ["apps/mobile/**"], escalation: "Ask the boss first." },
		});
		expect(parseOrg(byName("Boss").org)).toEqual({ charter: { mission: "Lead the crew.", owns: [] } });
	});

	test("a crewmate with none has none, on a server that sends no org at all too", () => {
		expect(byName("Lone").org).toBeUndefined();
		expect(normalizeCrewmate(byName("Lone")).org).toBeUndefined();
	});

	test("normalizing a listed crewmate keeps its org and drops a malformed one", () => {
		expect(normalizeCrewmate(byName("Bo")).org).toEqual({
			team: "team-builders",
			reports_to: "crewmate-aria",
		});
		const bad = normalizeCrewmate({ ...byName("Bo"), org: { team: 3, reports_to: "", charter: "x" } });
		expect(bad.org).toBeUndefined();
	});
});

describe("the team policy a crewmate's settings show", () => {
	test("the real crew_policy_get of a crewmate carries its team's rules and budget", () => {
		const t = parseTeamPolicy(fixture.crewmate_policy_team);
		expect(t.name).toBe("Builders");
		expect(t.rules).toEqual([
			{ id: "no-ship", label: "no-ship", effect: "deny", reason: "the team says no" },
		]);
		expect(teamHasBudget(t)).toBe(true);
	});

	test("a crewmate in no team has none", () => {
		expect(parseTeamPolicy(null)).toBeUndefined();
		expect(parseTeamPolicy({})).toBeUndefined();
	});
});

describe("the capability and the editors", () => {
	test("crew_org in info.caps", () => {
		expect(hasOrg({ caps: ["crew", ORG_CAP] })).toBe(true);
		expect(hasOrg({ caps: ["crew"] })).toBe(false);
		expect(hasOrg(null)).toBe(false);
	});

	test("the reader says whether the server has it, read once with the groups", async () => {
		const reader = new GroupsReader();
		const groups = await reader.read(
			async () => ({ caps: ["crew_groups", "crew_org"] }),
			async () => fixture.group_list,
		);
		expect(groups).toHaveLength(1);
		expect(reader.orgCap).toBe(true);
		reader.reset();
		expect(reader.orgCap).toBe(false);
	});

	test("a typed charter: one path per line, blanks dropped, an empty one takes it off", () => {
		expect(charterOf(" Own it ", "apps/**\n\n docs/** \n", "")).toEqual({
			mission: "Own it",
			owns: ["apps/**", "docs/**"],
		});
		expect(charterOf("  ", "\n", " ")).toBeNull();
		expect(parseCharter({ owns: [], mission: "" })).toBeUndefined();
	});
});
