// A fake omp for the journal's tests: loads the REAL status extension (`atlas_status.ts`, the one `atlas setup omp`
// installs) and emits one `tool_call` the way omp does: it waits for every handler of the event before it runs the
// tool. "Running the tool" is writing to SEEN what the task's journal holds at that moment.
import { copyFileSync, existsSync, mkdtempSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const copy = join(mkdtempSync(join(tmpdir(), "status-ext-")), "atlas_status.ts");
copyFileSync(process.env.STATUS_EXT, copy);
const handlers = [];
const mod = await import(pathToFileURL(copy).href);
mod.default({ on: (event, handler) => event === "tool_call" && handlers.push(handler) });

// hostd writes the hook endpoint a moment after it starts the agent: wait for it, as a real agent's first hook would
// find it there (the extension is inert until it exists).
for (let i = 0; i < 200 && !existsSync(process.env.ATLAS_HOOK_ENDPOINT); i++) await new Promise((r) => setTimeout(r, 50));

const event = { type: "tool_call", toolCallId: "c1", toolName: "bash", input: { command: process.env.CALL } };
for (const handler of handlers) await handler(event, {});

const task = process.env.ATLAS_PANE_KEY.split(":")[2];
const journal = join(process.env.RUNS, `${task}.jsonl`);
// Written whole and put in place by a rename: the test polls for the file, and must never read it half written.
writeFileSync(`${process.env.SEEN}.tmp`, existsSync(journal) ? readFileSync(journal, "utf8") : "");
renameSync(`${process.env.SEEN}.tmp`, process.env.SEEN);
