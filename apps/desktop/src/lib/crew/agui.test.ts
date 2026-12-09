import { describe, expect, test } from "bun:test";
import endpointFixture from "../../../../../testdata/crew/crew_agui_get.json" with { type: "json" };
import engineFixture from "../../../../../testdata/crew/crew_agui_engine.json" with { type: "json" };
import { liveTokens, parseEndpoint, parseEngine, parseToken } from "./agui.ts";

describe("what the crew server says about AG-UI", () => {
	test("an endpoint reply is read as hostd writes it, and a reply from a server without the command is an empty, off endpoint", () => {
		const e = parseEndpoint({
			listener: {
				enabled: true,
				bind: "127.0.0.1",
				port: 4780,
				running: true,
				addr: "127.0.0.1:4780",
				error: null,
			},
			tokens: [
				{
					id: "t1",
					name: "dash",
					prefix: "atlas_agui_ab12cd",
					scopes: ["read", "act", "bogus"],
					crewmates: ["*"],
					trusted: true,
					created_at: 5,
					last_used: 9,
					revoked: false,
				},
				{ no: "id" },
			],
		});
		expect(e.listener).toEqual({
			enabled: true,
			bind: "127.0.0.1",
			port: 4780,
			running: true,
			addr: "127.0.0.1:4780",
			error: undefined,
		});
		expect(e.tokens).toHaveLength(1);
		expect(e.tokens[0].scopes).toEqual(["read", "act"]);
		const none = parseEndpoint(undefined);
		expect(none.listener.enabled).toBe(false);
		expect(none.listener.bind).toBe("127.0.0.1");
		expect(none.tokens).toEqual([]);
	});

	test("the real replies of hostd (testdata/crew, written by its tests) read as the settings show them", () => {
		const e = parseEndpoint(endpointFixture);
		expect(e.listener.running).toBe(true);
		expect(e.listener.bind).toBe("127.0.0.1");
		expect(e.tokens).toHaveLength(1);
		expect(e.tokens[0]).toMatchObject({ name: "dash", scopes: ["act"], trusted: true, revoked: false });
		expect(e.tokens[0].prefix.startsWith("atlas_agui_")).toBe(true);
		const g = parseEngine(engineFixture);
		expect(g.configured).toBe(true);
		expect(g.host).toBe("127.0.0.1");
		expect(g.status).toMatchObject({ ok: true, code: "ok" });
		// The credential is a name, never a value.
		expect(JSON.stringify(engineFixture)).not.toContain("hunter2");
	});

	test("the agent of a crewmate shows its host and its credential's NAME, never a value, and how the last run went", () => {
		const e = parseEngine({
			configured: true,
			url: "https://agents.example.com/a",
			host: "agents.example.com",
			auth: { header: "Authorization", scheme: "Bearer", secret: "AGENT_TOKEN" },
			status: { at: 7, ok: false, code: "unreachable", message: "x" },
		});
		expect(e).toEqual({
			configured: true,
			url: "https://agents.example.com/a",
			host: "agents.example.com",
			secret: "AGENT_TOKEN",
			status: { at: 7, ok: false, code: "unreachable" },
		});
		expect(parseEngine({ configured: false, error: "no agent" })).toEqual({
			configured: false,
			status: undefined,
		});
	});

	test("revoked tokens are not listed and the newest comes first", () => {
		const t = (id: string, createdAt: number, revoked = false) => ({
			...parseToken({ id }),
			createdAt,
			revoked,
		});
		expect(liveTokens([t("a", 1), t("b", 3), t("c", 2, true)]).map((x) => x.id)).toEqual(["b", "a"]);
	});
});
