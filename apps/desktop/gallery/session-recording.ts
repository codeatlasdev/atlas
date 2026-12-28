/**
 * The scripted afternoon (`src/lib/chat/gallery/session.ts`) as frames of claude's stream, for the real app:
 * `bun run --silent chat:recording > session.jsonl`, then a `claude` in an agent instance's PATH that runs
 * `crates/atlas-host/src/chat/testdata/replay.mjs session.jsonl <log dir> "$@"`. The person sends the seven messages in
 * order, allows the push and presses Stop on the end to end tests.
 */
import { crc32, deflateSync } from "node:zlib";
import { SESSION } from "../src/lib/chat/gallery/session.ts";

/** A page as a browser would capture it: a band of one colour over three grey blocks. */
function png(seed: string) {
	const [w, h] = [640, 400];
	const tint = [...seed].reduce((n, c) => (n * 31 + c.charCodeAt(0)) % 180, 7);
	const rows = Buffer.alloc((w * 3 + 1) * h);
	for (let y = 0; y < h; y++)
		for (let x = 0; x < w; x++) {
			const block = x > 32 && x < 608 && y > 80 && y < 370 && (y - 80) % 100 < 72;
			const colour = y < 48 ? [40 + tint, 110, 200 - tint] : block ? [215, 218, 226] : [244, 245, 248];
			rows.set(colour, y * (w * 3 + 1) + 1 + x * 3);
		}
	const chunk = (type: string, data: Buffer) => {
		const out = Buffer.alloc(data.length + 12);
		out.writeUInt32BE(data.length);
		out.write(type, 4);
		data.copy(out, 8);
		out.writeUInt32BE(crc32(out.subarray(4, data.length + 8)), data.length + 8);
		return out;
	};
	const header = Buffer.from([0, 0, w >> 8, w & 255, 0, 0, h >> 8, h & 255, 8, 2, 0, 0, 0]).subarray(1);
	return Buffer.concat([
		Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
		chunk("IHDR", header),
		chunk("IDAT", deflateSync(rows)),
		chunk("IEND", Buffer.alloc(0)),
	]).toString("base64");
}

type Ev = Record<string, any>;
const out: string[] = [];
const say = (frame: unknown) => out.push(JSON.stringify(frame));
const wait = (frame: unknown) => out.push(`>${JSON.stringify(frame)}`);
const stream = (event: Ev) => say({ type: "stream_event", event, session_id: "s", parent_tool_use_id: null });
const use = (id: string, name: string, input: Ev) =>
	say({ type: "assistant", message: { content: [{ type: "tool_use", id, name, input }] }, session_id: "s" });
const result = (id: string, ok: boolean, content: unknown = ok ? "done" : "1 test failed") =>
	say({
		type: "user",
		message: { content: [{ type: "tool_result", tool_use_id: id, content, is_error: !ok }] },
		session_id: "s",
	});
const lines = (n: number) => Array.from({ length: n }, (_, i) => `line ${i}`).join("\n");

const inputOf = (e: Ev, files: Ev[] | undefined): Ev =>
	e.tool === "Bash"
		? { command: e.summary }
		: e.tool === "Grep"
			? { pattern: e.summary }
			: e.tool === "Browser"
				? { url: e.summary }
				: e.tool === "Edit"
					? {
							file_path: e.summary,
							old_string: lines(files?.[0]?.removed ?? 1),
							new_string: lines(files?.[0]?.added ?? 1),
						}
					: { file_path: e.summary };

wait({ type: "control_request", request: { subtype: "initialize" } });
say({
	type: "control_response",
	response: {
		subtype: "success",
		request_id: "init",
		response: {
			commands: [{ name: "compact", description: "Free up context by summarizing the conversation so far" }],
			models: [
				{
					value: "default",
					resolvedModel: "claude-opus-5-6",
					displayName: "Default (recommended)",
					supportsEffort: true,
					supportedEffortLevels: ["low", "medium", "high"],
				},
				{ value: "opus", resolvedModel: "claude-opus-5-6", displayName: "Opus 5.6" },
			],
		},
	},
});
// The first request carries the id the answer above is for.
out[0] = `>${JSON.stringify({ type: "control_request", request_id: "init", request: { subtype: "initialize" } })}`;

let message = 0;
SESSION.forEach(({ input, events = [] }, turn) => {
	const id = (call: string) => `toolu_${turn}_${call}`;
	wait({ type: "user" });
	if (turn === 0)
		say({
			type: "system",
			subtype: "init",
			session_id: "s",
			model: "claude-opus-5-6",
			permissionMode: "default",
		});
	const seen = new Set<string>();
	const pictures = new Map<string, unknown[]>();
	for (const e of events as Ev[])
		if (e.type === "picture")
			pictures.set(e.call_id, [
				...(pictures.get(e.call_id) ?? []),
				{ type: "image", source: { type: "base64", media_type: "image/png", data: png(e.hash) } },
			]);
	const stopped = (events as Ev[]).some((e) => e.type === "phase" && e.phase === "cancelled");
	for (const [i, e] of (events as Ev[]).entries()) {
		if (e.type === "message") {
			stream({ type: "message_start", message: { id: `msg_${++message}` } });
			stream({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: e.text } });
			stream({ type: "message_delta", delta: { stop_reason: e.last ? "end_turn" : "tool_use" } });
			stream({ type: "message_stop" });
		} else if (e.type === "tool_started") {
			const end = (events as Ev[]).find((x) => x.type === "tool_ended" && x.call_id === e.call_id);
			use(id(e.call_id), e.tool, inputOf(e, end?.files));
		} else if (e.type === "tool_ended") {
			// The person presses Stop while this one runs: claude says it failed only then.
			if (stopped && !e.ok) wait({ type: "control_request", request: { subtype: "interrupt" } });
			const shots = pictures.get(e.call_id);
			result(id(e.call_id), e.ok, shots);
		} else if (e.type === "plan") {
			const todos = e.items.map((p: Ev) => ({
				content: p.text,
				status: p.status === "done" ? "completed" : p.status === "active" ? "in_progress" : "pending",
			}));
			use(id(`plan${i}`), "TodoWrite", { todos });
			result(id(`plan${i}`), true);
		} else if (e.type === "child") {
			const call = id(e.id);
			if (!seen.has(e.id)) use(call, "Task", { subagent_type: e.name, description: e.title });
			else result(call, true, e.result);
			seen.add(e.id);
		} else if (e.type === "approval_held") {
			const request = `req_${turn}`;
			say({
				type: "control_request",
				request_id: request,
				request: {
					subtype: "can_use_tool",
					tool_name: e.tool,
					input: { command: "git push -u origin feat/coupon" },
					description: "Push the branch",
					permission_suggestions: [
						{ type: "addRules", behavior: "allow", rules: [{ toolName: "Bash", ruleContent: "git push:*" }] },
					],
				},
			});
			wait({ type: "control_response", response: { subtype: "success", request_id: request } });
		}
	}
	say({
		type: "result",
		subtype: stopped ? "error_during_execution" : "success",
		is_error: stopped,
		session_id: "s",
	});
	if (!input.sent) throw new Error(`turn ${turn} sends nothing`);
});
console.log(out.join("\n"));
