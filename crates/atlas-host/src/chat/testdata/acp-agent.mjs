// A small ACP v1 agent for the tests: `acp-agent.mjs <log folder> [flags]`. What a turn does is what the message says.
// Flags: `--v2` answers protocol version 2, `--no-load` cannot take a session back, `--signed-out` wants a sign-in.
// What it was sent is logged in `<log folder>/acp.log`.
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const [dir, ...flags] = process.argv.slice(2);
const has = (flag) => flags.includes(flag);
const send = (v) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...v })}\n`);
let session = `sess-${process.pid}`;
let cwd = "";
let cancelled = () => {};
let asked = 0;
const waiting = new Map();
const request = (method, params) =>
  new Promise((done) => {
    const id = `agent-${++asked}`;
    waiting.set(id, done);
    send({ id, method, params: { sessionId: session, ...params } });
  });
const update = (u) => send({ method: "session/update", params: { sessionId: session, update: u } });
const say = (text, messageId = "m") => update({ sessionUpdate: "agent_message_chunk", messageId, content: { type: "text", text } });
const call = (toolCallId, title, kind, more) => update({ sessionUpdate: "tool_call", toolCallId, title, kind, status: "pending", ...more });
const ended = (toolCallId, status, more) => update({ sessionUpdate: "tool_call_update", toolCallId, status, ...more });

const turns = {
  async edit() {
    const file = path.join(cwd, "a.txt");
    update({ sessionUpdate: "plan", entries: [{ content: "Edit the file", priority: "high", status: "in_progress" }] });
    update({ sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "secret thought" } });
    say("I will edit.", "before");
    const content = [{ type: "diff", path: file, oldText: "one\ntwo\n", newText: "one\nTWO\n" }];
    call("edit-1", "Edit a.txt", "edit", { content, locations: [{ path: file }] });
    const reply = await request("session/request_permission", {
      toolCall: { toolCallId: "edit-1" },
      options: [
        { optionId: "yes", name: "Allow", kind: "allow_once" },
        { optionId: "no", name: "Reject", kind: "reject_once" },
      ],
    });
    if (reply.result.outcome.optionId !== "yes") {
      ended("edit-1", "failed");
      return say("not edited");
    }
    await request("fs/write_text_file", { path: file, content: "one\nTWO\n" });
    ended("edit-1", "completed");
    say("edited");
  },
  async run() {
    const made = await request("terminal/create", { command: process.execPath, args: ["-e", "console.log('from the terminal')"], cwd });
    const terminalId = made.result.terminalId;
    call("run-1", "Run node", "execute", { rawInput: { command: "node -e" }, content: [{ type: "terminal", terminalId }] });
    const exit = await request("terminal/wait_for_exit", { terminalId });
    const out = await request("terminal/output", { terminalId });
    await request("terminal/release", { terminalId });
    ended("run-1", exit.result.exitCode === 0 ? "completed" : "failed");
    say(`printed ${out.result.output.trim()}`);
  },
  async outside() {
    const read = await request("fs/read_text_file", { path: path.join(cwd, "..", "secret") });
    say(read.error ? "refused" : `read ${read.result.content}`);
  },
  async wait() {
    say("working");
    call("long-1", "A long command", "execute", { rawInput: { command: "sleep" } });
    await new Promise((done) => (cancelled = done));
    return "cancelled";
  },
  async die() {
    say("half an ans");
    process.stderr.write("agent fell over\n", () => process.exit(1));
    await new Promise(() => {});
  },
};

async function prompt(id, params) {
  const text = params.prompt[0].text;
  const turn = turns[text.split("\n").at(-1)];
  let stopReason = "end_turn";
  if (turn) stopReason = (await turn()) ?? stopReason;
  else say(`heard: ${text.split("\n").at(-1)}`);
  send({ id, result: { stopReason } });
}

const setup = () => ({
  modes: { currentModeId: "ask", availableModes: [{ id: "ask", name: "Ask" }, { id: "code", name: "Code" }] },
});

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  fs.appendFileSync(`${dir}/acp.log`, `${line}\n`);
  const v = JSON.parse(line);
  if (!v.method) return waiting.get(v.id)?.(v);
  const { id, params } = v;
  switch (v.method) {
    case "initialize":
      return send({
        id,
        result: {
          protocolVersion: has("--v2") ? 2 : 1,
          agentCapabilities: { loadSession: !has("--no-load"), promptCapabilities: {} },
          authMethods: [{ id: "login", name: "Browser sign-in" }],
        },
      });
    case "session/new":
      if (has("--signed-out")) return send({ id, error: { code: -32000, message: "Authentication required" } });
      cwd = params.cwd;
      return send({ id, result: { sessionId: session, ...setup() } });
    case "session/load":
      session = params.sessionId;
      cwd = params.cwd;
      // The history is replayed before the answer: a client that has it shows none of this again.
      say("REPLAYED", "old");
      return send({ id, result: setup() });
    case "session/set_mode":
      return send({ id, result: {} });
    case "session/prompt":
      return prompt(id, params);
    case "session/cancel":
      return cancelled();
  }
});
