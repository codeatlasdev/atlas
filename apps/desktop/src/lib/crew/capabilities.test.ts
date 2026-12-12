// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: the registry screens read hostd's own `capability_list` reply (UPDATE_FIXTURES=1 cargo test -p atlas-host
// crew::tests::capabilities), never a hand-written mock.
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/capability_list.json" with { type: "json" };
import {
	crewmateEntries,
	definitionOf,
	emptyForm,
	formOf,
	hasCapabilities,
	parseCapabilities,
	serverEdit,
	serverNotice,
	toolEdit,
	toolsByGroup,
} from "./capabilities.ts";

// The reply is hostd's own: a crew grant (denies `set_ui`, allows the `docs` server), a crewmate's own file (allows
// `my-lin`, denies `capture`) and what that crewmate has as a result.
const list = parseCapabilities(fixture);
const eff = list.effective!;
const tool = (n: string) => eff.tools.find((t) => t.name === n)!;
const server = (n: string) => eff.servers.find((s) => s.name === n)!;

describe("capability_list", () => {
	test("is a capability of the server", () => {
		expect(hasCapabilities(["crew", "crew_capabilities"])).toBe(true);
		expect(hasCapabilities(["crew"])).toBe(false);
		expect(hasCapabilities(undefined)).toBe(false);
	});

	test("lists the definitions and the files that exist, by scope", () => {
		expect(list.servers.map((s) => s.name)).toEqual(["docs", "linear", "my-lin"]);
		expect(list.servers.find((s) => s.name === "my-lin")?.tools).toEqual({
			create_issue: "external",
			get_issue: "read",
		});
		expect(list.servers.find((s) => s.name === "docs")?.trustedOutput).toBe(true);
		expect(list.servers.find((s) => s.name === "linear")?.secrets).toEqual(["LINEAR_API_KEY"]);
		expect(list.servers.find((s) => s.name === "docs")?.secrets).toEqual([]);
		expect(list.grants.map((g) => g.scope)).toEqual(["crew", "crewmate"]);
		expect(list.errors).toEqual([]);
	});

	test("says which tool the crewmate lost and who decided", () => {
		expect(tool("capture")).toMatchObject({
			granted: false,
			code: "revoked",
			scope: "crewmate",
			locked: false,
		});
		// Denied by the crew's own file: the crewmate's page cannot switch it back on.
		expect(tool("set_ui")).toMatchObject({
			granted: false,
			scope: "crew",
			reason: "no UI work here",
			locked: true,
		});
		expect(tool("locate")).toMatchObject({ granted: true, locked: false });
	});

	test("the core tools are locked on and always granted", () => {
		for (const name of ["approve", "ask_user", "my_capabilities"]) {
			expect(tool(name)).toMatchObject({ core: true, granted: true, locked: true });
		}
	});

	test("servers: granted at the crewmate's scope, or by the crew, and rendered for an engine that decides every call", () => {
		expect(server("my-lin")).toMatchObject({ granted: true, rendered: true, scope: "crewmate" });
		expect(server("docs")).toMatchObject({ granted: true, rendered: true, scope: "crew" });
		expect(server("my-lin").tools.map((t) => [t.name, t.class])).toEqual([
			["create_issue", "external"],
			["get_issue", "read"],
		]);
		expect(serverNotice(server("my-lin"))).toBeNull();
	});

	test("a server whose secret the crewmate cannot lease is granted, not started, and names the secret", () => {
		expect(server("linear")).toMatchObject({ granted: true, rendered: false, code: "secret", scope: "crew" });
		expect(server("linear").secrets).toEqual([{ name: "LINEAR_API_KEY", available: false }]);
		expect(serverNotice(server("linear"))).toBe("secret");
		// A server with no secrets says none.
		expect(server("my-lin").secrets).toEqual([]);
	});

	test("tools are grouped in the order hostd lists them", () => {
		const groups = toolsByGroup(eff.tools).map((g) => g.group);
		expect(groups[0]).toBe("approval");
		expect(new Set(groups).size).toBe(groups.length);
		expect(groups).toContain("ui");
	});

	test("reads an empty or an unknown reply as nothing", () => {
		const nothing = parseCapabilities({});
		expect(nothing).toMatchObject({ servers: [], grants: [], errors: [] });
		expect(nothing.effective).toBeUndefined();
		expect(parseCapabilities(null).servers).toEqual([]);
	});
});

describe("a switch edits the crewmate's own file", () => {
	test("a tool off is a deny entry, on again removes it", () => {
		expect(toolEdit("locate", false)).toEqual({
			set: [{ id: "tool:locate", effect: "deny", tools: ["locate"] }],
			remove: [],
		});
		expect(toolEdit("locate", true)).toEqual({ set: [], remove: ["tool:locate"] });
	});

	test("a server on is an allow entry and drops the deny, off the other way round", () => {
		expect(serverEdit("my-lin", true)).toEqual({
			set: [{ id: "allow:my-lin", effect: "allow", server: "my-lin" }],
			remove: ["deny:my-lin"],
		});
		expect(serverEdit("my-lin", false)).toEqual({
			set: [{ id: "deny:my-lin", effect: "deny", server: "my-lin" }],
			remove: ["allow:my-lin"],
		});
	});

	test("the entries a switch made are the ones the file holds", () => {
		const ids = crewmateEntries(list, list.grants.find((g) => g.scope === "crewmate")!.id!).map((e) => e.id);
		expect(ids).toEqual(["allow:my-lin", "tool:capture"]);
		expect(crewmateEntries(list, "nobody")).toEqual([]);
	});
});

describe("the server form", () => {
	test("a definition round-trips through the form", () => {
		const def = list.servers.find((s) => s.name === "my-lin")!;
		const form = formOf(def);
		expect(form.tools).toBe("create_issue\nget_issue:read");
		const out = definitionOf(form);
		expect(out).toMatchObject({
			version: 1,
			name: "my-lin",
			transport: "stdio",
			command: def.command,
			args: def.args,
			tools: { create_issue: { class: "external" }, get_issue: { class: "read" } },
			trusted_output: false,
		});
	});

	test("secrets are names, one per line, and survive the form both ways", () => {
		const def = list.servers.find((s) => s.name === "linear")!;
		const form = formOf(def);
		expect(form.secrets).toBe("LINEAR_API_KEY");
		expect(definitionOf(form).secrets).toEqual(["LINEAR_API_KEY"]);
		expect(definitionOf({ ...emptyForm(), name: "x", command: "c", secrets: " A \n\nB\n" }).secrets).toEqual([
			"A",
			"B",
		]);
		expect(definitionOf({ ...emptyForm(), name: "x", command: "c" }).secrets).toEqual([]);
	});

	test("env lines keep a value's own `=` and drop what is not NAME=value", () => {
		const out = definitionOf({
			...emptyForm(),
			name: " x ",
			command: "c",
			env: "A=1\nB=x=y\nnovalue\n=bad",
		});
		expect(out.env).toEqual({ A: "1", B: "x=y" });
		expect(out.name).toBe("x");
		expect(out.label).toBe("x");
	});
});
