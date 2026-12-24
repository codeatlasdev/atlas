import { Database } from "bun:sqlite";
import { beforeEach, describe, expect, test } from "bun:test";
import schema from "./schema.sql" with { type: "text" };
// The fixtures are written by the client's own Rust tests (crates/atlas-core/src/{report,usage}/tests.rs).
import report from "../../testdata/report/report.json";
import usage from "../../testdata/report/usage.json";

type Handler = (c: { request: Request; env: unknown }) => Promise<Response>;
const load = async (file: string) => (await import(file)) as Record<string, Handler>;
const [reports, signals, intake] = await Promise.all([load("./api/report.ts"), load("./api/usage.ts"), import("./_lib/intake.ts")]);

let db: Database;
/** The D1 calls the handlers use, over the real schema in SQLite. */
const d1 = () => ({
	prepare(sql: string) {
		let args: (string | number)[] = [];
		const q = {
			bind: (...a: (string | number)[]) => ((args = a), q),
			first: async () => db.query(sql).get(...args),
			run: async () => (db.query(sql).run(...args), {}),
		};
		return q;
	},
});
let env: { DB: ReturnType<typeof d1>; RATE_SALT?: string };
beforeEach(() => {
	db = new Database(":memory:");
	db.run(schema as unknown as string);
	env = { DB: d1(), RATE_SALT: "test" };
});

const req = (method: string, body: unknown, headers: Record<string, string> = {}) =>
	new Request("https://site.test/api", {
		method,
		body: typeof body === "string" ? body : JSON.stringify(body),
		headers: { "content-type": "application/json", "cf-connecting-ip": "203.0.113.9", ...headers },
	});
const call = async (h: Handler, method: string, body: unknown, headers?: Record<string, string>) => {
	const res = await h({ request: req(method, body, headers), env });
	return { status: res.status, body: (await res.json()) as { ok: boolean; number?: number; error?: string } };
};
const count = (table: string) => (db.query(`SELECT COUNT(*) AS n FROM ${table}`).get() as { n: number }).n;
const key = (n: number) => n.toString(16).padStart(32, "0");

describe("POST /api/report", () => {
	test("stores what the client sends and answers the same number to a retry", async () => {
		const first = await call(reports.onRequestPost, "POST", report);
		expect(first).toEqual({ status: 201, body: { ok: true, number: 1 } });
		expect((await call(reports.onRequestPost, "POST", report)).body.number).toBe(1);
		expect(count("reports")).toBe(1);
		const row = db.query("SELECT * FROM reports").get() as Record<string, string>;
		expect(JSON.parse(row.parts)).toEqual(report.parts);
		expect(row.note).toBe(report.note);
		expect(Object.values(row)).not.toContain(report.key);
	});

	test("never stores the address of who sent it", async () => {
		await call(reports.onRequestPost, "POST", report);
		for (const table of ["reports", "rate_limit"]) expect(JSON.stringify(db.query(`SELECT * FROM ${table}`).all())).not.toContain("203.0.113.9");
	});

	test.each([
		["a field nobody promised", { ...report, hostname: "ana-mbp" }],
		["an unknown part", { ...report, parts: [{ id: "env_vars", text: "x" }] }],
		["a part twice", { ...report, parts: [report.parts[0], report.parts[0]] }],
		["a part over the limit", { ...report, parts: [{ id: "error", text: "x".repeat(8193) }] }],
		["a long note", { ...report, note: "x".repeat(1001) }],
		["nothing in it", { ...report, note: "", parts: [] }],
		["a fingerprint that is SQL", { ...report, fingerprint: "1' OR '1'='1" }],
		["a number", 7],
	])("refuses %s", async (_name, body) => {
		expect((await call(reports.onRequestPost, "POST", body)).body.ok).toBe(false);
		expect(count("reports")).toBe(0);
	});

	test("refuses a browser page, another content type and a body over the limit that declares none", async () => {
		expect((await call(reports.onRequestPost, "POST", report, { origin: "https://atlas.codeatlas.com.br" })).status).toBe(403);
		expect((await call(reports.onRequestPost, "POST", report, { "content-type": "text/plain" })).status).toBe(415);
		expect((await call(reports.onRequestPost, "POST", `{"note":"${"x".repeat(200_000)}"}`)).status).toBe(413);
	});

	test("strips what would drive a terminal", async () => {
		await call(reports.onRequestPost, "POST", { ...report, note: "a\u001b[2Jb\u009b\rc\nd" });
		expect((db.query("SELECT note FROM reports").get() as { note: string }).note).toBe("a[2Jbc\nd");
	});

	test("limits one address and says so; without the salt it takes nothing", async () => {
		for (let i = 0; i < 10; i++) expect((await call(reports.onRequestPost, "POST", { ...report, key: key(i) })).status).toBe(201);
		expect((await call(reports.onRequestPost, "POST", { ...report, key: key(99) })).status).toBe(429);
		delete env.RATE_SALT;
		expect((await call(reports.onRequestPost, "POST", report)).status).toBe(503);
	});

	test("deletes past the retention, for real", async () => {
		await call(reports.onRequestPost, "POST", report);
		await call(signals.onRequestPost, "POST", usage);
		const later = Math.floor(Date.now() / 1000) + (intake.KEEP_DAYS + 1) * intake.DAY_S;
		await intake.purge(env.DB as unknown as D1Database, later);
		expect([count("reports"), count("usage"), count("rate_limit")]).toEqual([0, 0, 0]);
	});

	test("is deleted by its sender only, and its number is not given again", async () => {
		await call(reports.onRequestPost, "POST", report);
		expect((await call(reports.onRequestDelete, "DELETE", { number: 1, key: key(5) })).status).toBe(200);
		expect(count("reports")).toBe(1);
		await call(reports.onRequestDelete, "DELETE", { number: 1, key: report.key });
		expect(count("reports")).toBe(0);
		expect((await call(reports.onRequestPost, "POST", { ...report, key: key(6) })).body.number).toBe(2);
	});
});

describe("/api/usage", () => {
	test("keeps one row per id and week, and deletes them all on request", async () => {
		expect((await call(signals.onRequestPost, "POST", usage)).status).toBe(200);
		await call(signals.onRequestPost, "POST", { ...usage, version: "1.6.0" });
		expect(db.query("SELECT version, milestones FROM usage").all()).toEqual([{ version: "1.6.0", milestones: usage.milestones.join(",") }]);
		await call(signals.onRequestDelete, "DELETE", { id: usage.id });
		expect(count("usage")).toBe(0);
	});

	test.each([
		["a field nobody promised", { ...usage, project: "acme-billing" }],
		["an unknown milestone", { ...usage, milestones: ["opened_secret_repo"] }],
		["an id that is a name", { ...usage, id: "ana-macbook" }],
		["a body over 1 KB", { ...usage, version: "1".repeat(2000) }],
	])("refuses %s", async (_name, body) => {
		expect((await call(signals.onRequestPost, "POST", body)).body.ok).toBe(false);
		expect(count("usage")).toBe(0);
	});
});
