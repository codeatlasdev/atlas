// A fake claude or omp that answers every turn with the words of its recording, and logs what it was told to
// `<agent>.told`. The recording "!hang" takes a turn and ends it only when told to stop.
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const [recording, dir] = process.argv.slice(2);
const agent = path.basename(recording, ".jsonl");
const words = fs.readFileSync(recording, "utf8").trim();
const out = (v) => process.stdout.write(`${JSON.stringify(v)}\n`);
const told = (text) => fs.appendFileSync(`${dir}/${agent}.told`, `${text}\n`);
const session = "00000000-0000-4000-8000-00000000000a";
if (agent === "omp") out({ type: "ready", protocolVersion: 1, supportedProtocolVersions: [1, 2] });

const claude = (v) => {
	const request = v.request_id;
	if (v.type === "control_request") {
		out({ type: "control_response", response: { subtype: "success", request_id: request, response: {} } });
		if (v.request.subtype === "interrupt") end("interrupted", true);
		return;
	}
	if (v.type !== "user") return;
	told(v.message.content.map((c) => c.text ?? "").join(""));
	out({ type: "command_lifecycle", command_uuid: v.uuid, state: "started", session_id: session });
	out({ type: "system", subtype: "init", session_id: session, model: "m", permissionMode: "default" });
	out({ ...v, session_id: session });
	if (words === "!hang") return;
	for (const event of [
		{ type: "message_start", message: {} },
		{ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: words } },
		{ type: "message_delta", delta: { stop_reason: "end_turn" } },
		{ type: "message_stop" },
	])
		out({ type: "stream_event", event, session_id: session, parent_tool_use_id: null });
	end(words, false);
};
const end = (result, aborted) =>
	out({ type: "result", subtype: aborted ? "error_during_execution" : "success", is_error: aborted,
		result, terminal_reason: aborted ? "aborted_streaming" : "completed", session_id: session });

let turn = 0;
let running;
const omp = (v) => {
	const ok = (data) => out({ id: v.id, type: "response", command: v.type, success: true, data });
	if (v.type === "prompt") {
		told(v.message);
		ok();
		running = v.id;
		out({ type: "agent_start" });
		if (words === "!hang") return;
		turn += 1;
		out({ type: "message_end", messageId: `msg-${process.pid}-${turn}`,
			message: { role: "assistant", content: [{ type: "text", text: words }], stopReason: "stop" } });
		finish("completed");
		return;
	}
	ok(v.type === "get_state" ? { sessionId: session } : {});
	if (v.type === "abort" && running) finish("aborted");
};
const finish = (status) => {
	out({ type: "prompt_result", id: running, agentInvoked: true, status, sessionSettled: true });
	out({ type: "session_settled" });
	running = undefined;
};

readline
	.createInterface({ input: process.stdin })
	.on("line", (line) => (agent === "omp" ? omp : claude)(JSON.parse(line)))
	.on("close", () => process.exit(0));
