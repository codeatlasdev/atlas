// A fake omp for the crew's tests: speaks omp's `--mode rpc` and loads the REAL generated approval
// extension (`--extension`) the way omp's extension runner does, including the limit omp puts on every
// `tool_call` handler (`extensionHandlers.toolCallTimeoutMs`, default 30000, read from the `--config`
// overlay; on expiry the tool is blocked: "Extension <path> timed out after <ms>ms", as in
// omp 18 `extensibility/extensions/runner.ts`).
//
// A virtual clock makes minutes of omp time cost milliseconds: FAKE_OMP_TIME_SCALE virtual seconds pass per
// real second, for the handler limit and `AbortSignal.timeout` (the extension's own wait included). The
// handler limit and the extension's wait are therefore compared exactly as in production; only the owner's
// answer (the test, in real time) has to be scaled by the same factor.
//
// One prompt = the tool calls of FAKE_OMP_CALLS (default: one `bash` call, `echo hi`), each through the extension;
// the reply says what happened to each, then what the extension asked omp to tell the agent. The prompt omp
// received is written to FAKE_OMP_PROMPT_FILE.
//
// `--extension` is a file, or a package directory as hostd passes it: its `package.json` (`omp.extensions`) names
// the extension and its `.mcp.json` the MCP servers omp starts for the session (omp reads an extension package's
// servers from that file). A call named `mcp__<server>_<tool>` goes to that server (started from the file, over
// MCP's stdio JSON-RPC) after the extension let it through, and its result text is what the reply says.
import { spawn } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import readline from "node:readline";
import { pathToFileURL } from "node:url";

const SCALE = Number(process.env.FAKE_OMP_TIME_SCALE || "1");
// Only the two timers that matter are virtual; `setTimeout` is left alone on purpose: node's fetch (undici) arms
// its own 300 s header timeout with it, which omp's runtime (bun) does not have, and scaling it failed the
// long waits with "fetch failed".
const virtual = (ms) => ms / SCALE;
AbortSignal.timeout = (ms) => {
	const c = new AbortController();
	setTimeout(() => c.abort(new DOMException("The operation timed out.", "TimeoutError")), virtual(ms));
	return c.signal;
};

const arg = (name) => {
	const i = process.argv.indexOf(name);
	return i < 0 ? undefined : process.argv[i + 1];
};

// omp: "Positive finite active-work timeout for extension tool_call handlers; invalid values use 30000ms".
function handlerLimitMs() {
	const overlay = arg("--config");
	const text = overlay ? readFileSync(overlay, "utf8") : "";
	const m = text.match(/^extensionHandlers:[ \t]*\n(?:[ \t]+\S.*\n)*?[ \t]+toolCallTimeoutMs:[ \t]*(\S+)[ \t]*$/m);
	const n = m ? Number(m[1]) : NaN;
	return Number.isFinite(n) && n > 0 ? n : 30_000;
}

const out = (v) => process.stdout.write(`${JSON.stringify(v)}\n`);

// The tool calls of one prompt: FAKE_OMP_CALLS, a JSON list of `{toolName, args}`; by default one `bash echo hi`.
const CALLS = JSON.parse(
	process.env.FAKE_OMP_CALLS || '[{"toolName":"bash","args":{"command":"echo hi"}}]',
);

const given = arg("--extension");
let extPath = given;
let mcpServers = {};
if (given && statSync(given).isDirectory()) {
	const pkg = JSON.parse(readFileSync(join(given, "package.json"), "utf8"));
	extPath = resolve(given, pkg.omp.extensions[0]);
	mcpServers = JSON.parse(readFileSync(join(given, ".mcp.json"), "utf8")).mcpServers;
}
const handlers = [];
const steers = [];
if (extPath) {
	const copy = join(mkdtempSync(join(tmpdir(), "fake-omp-")), "extension.mjs");
	copyFileSync(extPath, copy); // the .ts has no type syntax; importing a .mjs works on every node
	const mod = await import(pathToFileURL(copy).href);
	mod.default({
		on: (event, handler) => event === "tool_call" && handlers.push(handler),
		sendUserMessage: (text, opts) => steers.push({ text, deliverAs: opts?.deliverAs }),
	});
}

// One started MCP server per name, spoken to as MCP clients do: initialize, then `tools/call`.
const mcpStarted = {};
function mcp(name) {
	if (mcpStarted[name]) return mcpStarted[name];
	const cfg = mcpServers[name];
	const child = spawn(cfg.command, cfg.args, {
		env: { ...process.env, ...cfg.env },
		stdio: ["pipe", "pipe", "inherit"],
	});
	process.on("exit", () => child.kill());
	const pending = new Map();
	let next = 0;
	readline.createInterface({ input: child.stdout }).on("line", (line) => {
		let m;
		try {
			m = JSON.parse(line);
		} catch {
			return; // a test binary playing the server prints its own lines too
		}
		pending.get(m.id)?.(m);
	});
	const send = (message) => child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`);
	const request = (method, params) =>
		new Promise((done) => {
			const id = ++next;
			pending.set(id, done);
			send({ id, method, params });
		});
	const ready = request("initialize", {
		protocolVersion: "2024-11-05",
		capabilities: {},
		clientInfo: { name: "fake-omp", version: "0" },
	}).then(() => send({ method: "notifications/initialized" }));
	return (mcpStarted[name] = {
		call: async (tool, args) => {
			await ready;
			const r = await request("tools/call", { name: tool, arguments: args });
			if (r.error) return { isError: true, text: r.error.message };
			return { isError: r.result.isError === true, text: r.result.content?.[0]?.text ?? "" };
		},
	});
}

async function emitToolCall(event) {
	const limit = handlerLimitMs();
	for (const handler of handlers) {
		let timer;
		const expired = new Promise((resolve) => {
			timer = setTimeout(() => resolve("timeout"), virtual(limit));
		});
		let failure;
		const done = Promise.resolve()
			.then(() => handler(event, {}))
			.catch((e) => {
				failure = e;
			});
		const result = await Promise.race([done, expired]);
		clearTimeout(timer);
		if (result === "timeout") return { block: true, reason: `Extension ${extPath} timed out after ${limit}ms` };
		if (failure) return { block: true, reason: `Extension ${extPath} failed: ${failure.message}` };
		if (result?.block) return result;
	}
	return undefined;
}

async function prompt(id, message) {
	if (process.env.FAKE_OMP_PROMPT_FILE) writeFileSync(process.env.FAKE_OMP_PROMPT_FILE, message);
	const lines = [];
	let n = 0;
	for (const c of CALLS) {
		const call = { toolCallId: `c${++n}`, toolName: c.toolName, args: c.args };
		out({ type: "tool_execution_start", ...call });
		const verdict = await emitToolCall({ type: "tool_call", ...call, input: call.args });
		const blocked = verdict?.block === true;
		const server = Object.keys(mcpServers).find((n) => call.toolName.startsWith(`mcp__${n}_`));
		let result = blocked ? verdict.reason : "hi";
		let isError = blocked;
		let line = blocked ? `blocked: ${verdict.reason}` : `ran: ${c.args.command ?? c.toolName}`;
		if (server && !blocked) {
			const r = await mcp(server).call(call.toolName.slice(`mcp__${server}_`.length), call.args);
			({ text: result, isError } = r);
			line = `${isError ? "failed" : "ran"}: ${call.toolName}: ${result}`;
		}
		out({
			type: "tool_execution_end",
			toolCallId: call.toolCallId,
			toolName: call.toolName,
			result,
			isError,
		});
		lines.push(line);
	}
	// What the extension asked omp to tell the agent (`pi.sendUserMessage`), as omp's steering would carry it.
	for (const s of steers) lines.push(`steer: ${s.text} (${s.deliverAs})`);
	out({ type: "agent_end", messages: [{ role: "assistant", content: lines.join("\n") || "done" }] });
	out({ type: "prompt_result", id });
}

const rl = readline.createInterface({ input: process.stdin });
rl.on("line", async (line) => {
	const msg = JSON.parse(line);
	if (msg.type === "prompt") await prompt(msg.id, msg.message);
	if (msg.type === "get_state") {
		process.stdout.write(
			`${JSON.stringify({ type: "response", id: msg.id, data: { sessionFile: "/s.jsonl" } })}\n`,
			() => process.exit(0),
		);
	}
});
