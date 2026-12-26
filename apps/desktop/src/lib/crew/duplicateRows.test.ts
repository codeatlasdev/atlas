// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A crew server that says a row twice must not take a screen down: every list a view keys its `{#each}` by comes in
// with one row per key (#1437).
import { describe, expect, test } from "bun:test";
import { parseAccounts } from "#lib/crew/accounts/accounts.ts";
import { parseEndpoint } from "#lib/crew/agui.ts";
import { parseDevices } from "#lib/crew/access/devices.ts";
import { parseAttention } from "#lib/crew/attention.ts";
import { parseReport } from "#lib/crew/dryRun.ts";
import { parseSecretNames } from "#lib/crew/groupConfig.ts";
import { parseStatus } from "#lib/crew/githubApp.ts";
import { parseGroups } from "#lib/crew/groups.ts";
import { parseKnowledge } from "#lib/crew/knowledge.ts";
import { parseTeamPolicy } from "#lib/crew/org.ts";
import { parseCrewList } from "#lib/crew/pause.ts";
import { parseInvites } from "#lib/crew/people/invitesWire.ts";
import { parsePeople } from "#lib/crew/people/people.ts";
import { parsePrs } from "#lib/crew/prs/prs.ts";
import { parseSecrets } from "#lib/crew/secrets.ts";
import { parseAudit } from "#lib/crew/settings/audit.ts";
import { normalizeTask, parseTasks } from "#lib/crew/wire.ts";

const twice = <T>(row: T): T[] => [row, structuredClone(row)];
const ids = (rows: { id: unknown }[]) => rows.map((r) => r.id);

describe("one row per key, where the data comes in", () => {
	test("crewmates, their triggers and the newest of two rows that differ", () => {
		const mate = (name: string, ts: number) => ({
			id: "c1",
			name,
			state: "idle",
			last: { state: "done", ts },
			triggers: twice({ id: "tr1", kind: "interval" }),
		});
		const { crewmates } = parseCrewList({ crewmates: [mate("new", 20), mate("old", 10)] as never });
		expect(crewmates.map((c) => c.name)).toEqual(["new"]);
		expect(crewmates[0].triggers).toHaveLength(1);
	});

	test("tasks, the one further along winning", () => {
		const t = (state: string, finished_at?: number) => ({ id: "t1", ts: 5, state, finished_at });
		expect(parseTasks([t("done", 9), t("running")] as never).map((x) => x.state)).toEqual(["done"]);
	});

	test("what a task carries: the calls, the accounts and the changed files", () => {
		const task = (action: unknown) =>
			normalizeTask({ id: "t1", ts: 1, state: "waiting_action", action } as never);
		const calls = task({ kind: "uncertain_call", calls: twice({ call_id: "k1" }) });
		expect(calls.action).toMatchObject({ calls: [{ call_id: "k1" }] });
		const limit = task({ kind: "engine_limit", accounts: twice({ id: "default" }) });
		expect(limit.action).toMatchObject({ accounts: [{ id: "default" }] });
		const review = normalizeTask({
			id: "t1",
			ts: 1,
			state: "done",
			review: { files: twice({ path: "a.ts" }), files_total: 1, captures: twice({ name: "wide.png" }) },
		} as never);
		expect(review.review!.files).toHaveLength(1);
		expect(review.review!.captures).toHaveLength(1);
	});

	test("groups and their teams", () => {
		const team = { id: "m", name: "Team" };
		const groups = parseGroups({ groups: twice({ id: "g", name: "G", teams: twice(team) }) });
		expect(ids(groups)).toEqual(["g"]);
		expect(ids(groups[0].teams)).toEqual(["m"]);
	});

	test("people, their devices, former members and roles", () => {
		const owner = { id: "owner", name: "O", role: "owner", devices: twice({ node_id: "n1", name: "d" }) };
		const people = parsePeople({
			me: "owner",
			members: twice(owner),
			former: twice({ id: "x", name: "X", role: "viewer" }),
			roles: twice({ role: "viewer", can: ["a", "a"], cannot: [] }),
		})!;
		expect(ids(people.members)).toEqual(["owner"]);
		expect(people.members[0].devices).toHaveLength(1);
		expect(people.former).toHaveLength(1);
		expect(people.roles).toHaveLength(1);
	});

	test("invites, phones, secrets, audit lines, pull requests and policy rules", () => {
		expect(parseInvites({ invites: twice({ id: "i", role: "viewer" }) })).toHaveLength(1);
		expect(parseDevices(twice({ node_id: "n" }) as never)).toHaveLength(1);
		expect(parseSecrets(twice({ name: "K", scope: "crewmate" }))).toHaveLength(1);
		expect(parseAudit({ entries: twice({ seq: 1, ts: 1, kind: "k" }) })).toHaveLength(1);
		expect(parsePrs(twice({ url: "https://x/pr/1" }))).toHaveLength(1);
		expect(parseTeamPolicy({ id: "m", rules: twice({ id: "r" }) })!.rules).toHaveLength(1);
	});

	test("knowledge records and what they conflict with", () => {
		const record = {
			id: "k",
			text: "t",
			scope: "crew",
			status: "active",
			conflicts: twice({ id: "c", text: "x" }),
		};
		const list = parseKnowledge({ records: twice(record), scopes: twice({ scope: "crew" }) })!;
		expect(ids(list.records)).toEqual(["k"]);
		expect(list.records[0].conflicts).toHaveLength(1);
		expect(list.scopes).toHaveLength(1);
	});

	test("the attention list, GitHub installations and engine accounts", () => {
		expect(parseAttention({ entries: twice({ id: "a", kind: "approval" }) })).toHaveLength(1);
		const app = parseStatus({ app: { slug: "s", installations: twice({ id: 7 }) } })!;
		expect(app.installations).toHaveLength(1);
		const engine = { engine: "claude", accounts_supported: true, accounts: twice({ id: "default" }) };
		const accounts = parseAccounts({ engines: twice(engine) });
		expect(accounts).toHaveLength(1);
		expect(accounts[0].accounts).toHaveLength(1);
	});

	test("a group's secret names, AG-UI tokens and dry-run steps", () => {
		expect(parseSecretNames({ names: ["K", "K"] })).toEqual(["K"]);
		expect(parseEndpoint({ tokens: twice({ id: "tok" }) }).tokens).toHaveLength(1);
		expect(parseReport({ steps: twice({ n: 1, kind: "tool" }) }).steps).toHaveLength(1);
	});
});
