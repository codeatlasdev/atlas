// What hostd emits, checked by the protocol's own tools: every golden stream (written by hostd's Rust projection,
// `crates/atlas-host/src/crew/agui/project.rs`, `UPDATE_FIXTURES=1`) validates against the hash-pinned 1.0 schema with
// Ajv 2020-12 and is consumed by the official `HttpAgent`; the streams that must be refused are refused by the same
// two tools. Nothing here is hand-written producer output but the three negative cases at the bottom.
import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { HttpAgent } from "@ag-ui/client";
import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";

const root = join(import.meta.dir, "../..");
const schemaPath = join(root, "crates/atlas-host/data/agui/schema-1.0.json");
const schemaText = readFileSync(schemaPath, "utf8");
const pinned = readFileSync(join(root, "crates/atlas-host/data/agui/PINNED"), "utf8").match(/^sha256:\s*(\w+)/m)![1];

const ajv = new Ajv2020({ strict: false, allErrors: true });
addFormats(ajv);
const validate = ajv.compile(JSON.parse(schemaText));

const streamsDir = join(root, "testdata/agui/streams");
const golden = readdirSync(streamsDir)
	.filter((f) => f.endsWith(".json"))
	.map((f) => [f.replace(/\.json$/, ""), JSON.parse(readFileSync(join(streamsDir, f), "utf8")) as Record<string, unknown>[]] as const);

type Ev = Record<string, unknown>;

/** Serve `events` as SSE and read them with the official client; the run's error, if the client refused the stream. */
async function consume(events: Ev[]): Promise<{ error?: string; types: string[] }> {
	const srv = Bun.serve({
		port: 0,
		fetch: () =>
			new Response(
				new ReadableStream({
					start(c) {
						const enc = new TextEncoder();
						c.enqueue(enc.encode(": keep-alive\n\n"));
						events.forEach((e, i) => c.enqueue(enc.encode(`id: ${i + 1}\ndata: ${JSON.stringify(e)}\n\n`)));
						c.close();
					},
				}),
				{ headers: { "content-type": "text/event-stream" } },
			),
	});
	const types: string[] = [];
	try {
		const agent = new HttpAgent({ url: `http://localhost:${srv.port}/`, threadId: "t" });
		await agent.runAgent({ runId: "r" }, { onEvent: ({ event }) => void types.push(event.type) });
		return { types };
	} catch (e) {
		return { error: String((e as Error).message), types };
	} finally {
		srv.stop(true);
	}
}

test("the vendored schema is the pinned one", () => {
	expect(createHash("sha256").update(schemaText).digest("hex")).toBe(pinned);
});

test("hostd's projection has golden streams for the scenarios that matter", () => {
	const names = golden.map(([n]) => n);
	for (const n of ["done", "failed", "cancelled", "choose", "owner_action", "held_call"]) expect(names).toContain(n);
});

for (const [name, events] of golden) {
	test(`golden stream ${name}: valid against the schema, no null, consumed by the official client`, async () => {
		for (const e of events) {
			const ok = validate(e);
			expect(ok, `${name}: ${JSON.stringify(validate.errors)} in ${JSON.stringify(e)}`).toBe(true);
			// Absent means absent: no event of ours has a null property.
			for (const [k, v] of Object.entries(e)) {
				if (k === "metadata" || k === "snapshot" || k === "value" || k === "event") continue;
				expect(v, `${name}: ${k} is null in ${e.type}`).not.toBeNull();
			}
		}
		const r = await consume(events);
		expect(r.error, `${name}: the official client refused it`).toBeUndefined();
		expect(r.types.length).toBeGreaterThan(0);
	});
}

test("the schema and the official client refuse what the protocol says they refuse", async () => {
	const started = { type: "RUN_STARTED", threadId: "t", runId: "r" };
	// A null optional field.
	const nulled = { type: "TOOL_CALL_START", toolCallId: "c", toolCallName: "x", parentMessageId: null };
	expect(validate(nulled)).toBe(false);
	// An interrupt outcome with nothing to answer.
	const empty = { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "interrupt", interrupts: [] } };
	expect(validate(empty)).toBe(false);
	// A call left open at the end of the run.
	const open = [started, { type: "TOOL_CALL_START", toolCallId: "c", toolCallName: "x" }, { type: "RUN_FINISHED", threadId: "t", runId: "r" }];
	expect((await consume(open)).error).toContain("tool calls are still active");
});
