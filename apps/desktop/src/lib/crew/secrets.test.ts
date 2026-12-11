// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Secrets as leases (R8, #705): the replies the settings read are the ones a real hostd sent
// (`testdata/crew/crew_secrets.json`, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::secrets`).
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/crew_secrets.json" with { type: "json" };
import { envRows, isSecretName, parseCrewmateSecrets, parseSecrets } from "./secrets.ts";

describe("what a crewmate sees", () => {
	const s = parseCrewmateSecrets(fixture.crewmate_secrets)!;

	test("its own secrets with their delivery, and the group's apart", () => {
		expect(s.own.map((r) => [r.name, r.mode, r.revoked])).toEqual([
			["LEGACY_API_KEY", "env", false],
			["OLD_TOKEN", "lease", true],
			["STRIPE_KEY", "lease", false],
		]);
		expect(s.inherited.map((r) => [r.name, r.scope, r.allowPrint, r.description])).toEqual([
			["NPM_TOKEN", "group", true, "publishes @acme/*"],
		]);
	});

	test("the banner offers to move only what is in the environment and not revoked", () => {
		expect(envRows(s.own).map((r) => r.name)).toEqual(["LEGACY_API_KEY"]);
	});

	test("no row carries a value", () => {
		expect(JSON.stringify(fixture)).not.toMatch(/Aa0001|Bb0002|Cc0003|Dd0004/);
	});
});

describe("a server from before leases", () => {
	test("group_secrets has names only: no rows, so the controls stay hidden", () => {
		expect(parseSecrets({ names: ["GITHUB_TOKEN"] }["secrets" as never])).toBeNull();
		expect(parseSecrets(undefined)).toBeNull();
		expect(parseCrewmateSecrets({})).toBeNull();
	});

	test("the new group_secrets keeps `names` for a client that reads only those", () => {
		expect(fixture.group_secrets.names).toEqual(["NPM_TOKEN"]);
		expect(parseSecrets(fixture.group_secrets.secrets)?.[0].mode).toBe("lease");
	});
});

test("a move of everything reports the secrets that changed; an unknown name is a coded failure", () => {
	expect(fixture.mode_set_all.moved).toEqual(["LEGACY_API_KEY"]);
	expect(fixture.unknown.code).toBe("crew.secret.unknown");
});

test("secret names are environment variable names", () => {
	expect(isSecretName("NPM_TOKEN")).toBe(true);
	expect(isSecretName("github:acme/web")).toBe(false);
	expect(isSecretName("1X")).toBe(false);
});
