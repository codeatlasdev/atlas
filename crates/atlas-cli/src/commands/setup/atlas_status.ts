// managed by atlas setup — atlas __ATLAS_VERSION__ — do not edit; `atlas setup omp --apply` rewrites this file
//
// Posts omp lifecycle events to Atlas Desktop so it can show agent state
// (working / waiting / blocked / done) per terminal. The endpoint file is re-read
// on every event, so it survives app restarts. Never throws; 1s timeout.
//
// In an Atlas terminal or chat it also gives the session Atlas's tools for talking to other agents, says once who it
// is and who it reaches, and sends omp's own `write agent://<pid>` to another session through Atlas. omp's subagents
// keep omp's messaging.

import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";

interface Ctx {
	hasUI?: boolean;
	agent?: { kind?: string };
	ui?: { notify(message: string, type?: "info" | "warning" | "error"): void };
	sessionManager?: { getSessionId?: () => string; getSessionFile?: () => string | undefined };
	cwd?: string;
	model?: { id?: string };
}
type Handler = (event: Record<string, unknown>, ctx: Ctx) => unknown;
interface ToolResult {
	content: { type: "text"; text: string }[];
	isError?: boolean;
}
interface Api {
	on(event: string, handler: Handler): void;
	/** Absent in hosts that only run event hooks. */
	registerTool?(tool: {
		name: string;
		label: string;
		description: string;
		parameters: unknown;
		approval: "read" | "write" | "exec";
		loadMode: "essential";
		execute(id: string, params: Record<string, unknown>, signal: AbortSignal | undefined): Promise<ToolResult>;
	}): void;
	zod?: Zod;
}
interface Schema {
	optional(): Schema;
	describe(text: string): Schema;
}
interface Zod {
	object(shape: Record<string, Schema>): unknown;
	string(): Schema;
	number(): Schema;
	boolean(): Schema;
	array(of: Schema): Schema;
}

const ENDPOINT = process.env.ATLAS_HOOK_ENDPOINT;
const EVENTS = [
	"session_start",
	"before_agent_start",
	"agent_start",
	"tool_call",
	"tool_execution_start",
	"tool_execution_end",
	"tool_approval_requested",
	"tool_approval_resolved",
	"message_end",
	"agent_end",
	"session_shutdown",
];

function endpoint(): { port: string; token: string } | undefined {
	try {
		const env: Record<string, string> = {};
		for (const line of readFileSync(ENDPOINT!, "utf8").split("\n")) {
			const i = line.indexOf("=");
			if (i > 0) env[line.slice(0, i)] = line.slice(i + 1).trim();
		}
		return env.ATLAS_HOOK_PORT && env.ATLAS_HOOK_TOKEN
			? { port: env.ATLAS_HOOK_PORT, token: env.ATLAS_HOOK_TOKEN }
			: undefined;
	} catch {
		return undefined;
	}
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null;

function text(message: unknown): string | undefined {
	if (!isObj(message) || message.role !== "assistant") return undefined;
	const content = message.content;
	if (typeof content === "string") return content;
	if (!Array.isArray(content)) return undefined;
	const parts = content
		.map((c) => (isObj(c) && c.type === "text" && typeof c.text === "string" ? c.text : ""))
		.filter(Boolean);
	return parts.length ? parts.join("\n") : undefined;
}

/** What a tool printed: a string, or the text blocks of `{content: [{type: "text", text}]}`; clipped to its tail. */
const OUTPUT_CAP = 16 * 1024;
function toolOutput(result: unknown): string | undefined {
	let out: string | undefined;
	if (typeof result === "string") out = result;
	else if (isObj(result) && Array.isArray(result.content)) {
		const parts = result.content
			.map((c) => (isObj(c) && c.type === "text" && typeof c.text === "string" ? c.text : ""))
			.filter(Boolean);
		out = parts.length ? parts.join("\n") : undefined;
	}
	return out && out.length > OUTPUT_CAP ? out.slice(out.length - OUTPUT_CAP) : out;
}

function payload(name: string, event: Record<string, unknown>, ctx: Ctx): Record<string, unknown> {
	const p: Record<string, unknown> = { event: name };
	try {
		p.session_id = ctx.sessionManager?.getSessionId?.();
		p.session_file = ctx.sessionManager?.getSessionFile?.();
	} catch {}
	// Where the session runs; it changes with `/move`.
	p.cwd = ctx.cwd;
	p.model = ctx.model?.id;
	if (name === "tool_call" || name.startsWith("tool_")) p.tool_name = event.toolName ?? event.name;
	// What the tool acts on (a path, a command), so the crew's working line can say "Reading app.ts".
	if (name === "tool_call") p.tool_input = event.input ?? event.args ?? event.arguments ?? event.params;
	// Forward the call's own id so the crew journal can pair starts with their ends (item 2 of review #936).
	if (name === "tool_call" && event.toolCallId) p.tool_use_id = event.toolCallId;
	// What it printed and whether it failed, so the crew can tell a test run that passed from one that did not.
	if (name === "tool_execution_end") {
		p.tool_output = toolOutput(event.result);
		p.is_error = event.isError === true;
	}
	if (name === "before_agent_start" && typeof event.prompt === "string") p.prompt = event.prompt;
	if (name === "message_end") p.text = text(event.message);
	if (name === "session_stop" && typeof event.session_file === "string") p.session_file = event.session_file;
	if (name === "agent_end") p.will_continue = event.willContinue === true;
	return p;
}

/**
 * Say how this conversation continues after a reboot (`atlas term resume-with`). Only the session a person is
 * talking to (`hasUI`: not a subagent's, not `omp -p`), once it has a prompt, and again when it changes.
 */
function registerResume(pi: Api): void {
	if (!process.env.ATLAS_PTY_ID) return;
	let told: string | undefined;
	pi.on("before_agent_start", (_event, ctx) => {
		try {
			const file = ctx.sessionManager?.getSessionFile?.();
			if (ctx.hasUI && file && file !== told) {
				told = file;
				spawn("atlas", ["term", "resume-with", "--", "omp", "--resume", file], { stdio: "ignore", windowsHide: true })
					.on("error", () => {})
					.unref();
			}
		} catch {}
		return undefined;
	});
}

/** The version that wrote this file as it is on disk now; `atlas update` rewrites it under open sessions. */
const HEADER = /^\/\/ managed by atlas setup — atlas (\S+)/;
const LOADED = "__ATLAS_VERSION__";

function notifyWhenUpdated(pi: Api): void {
	let told = false;
	pi.on("before_agent_start", (_event, ctx) => {
		if (told || !ctx.hasUI) return undefined;
		try {
			const now = HEADER.exec(readFileSync(new URL(import.meta.url), "utf8"))?.[1];
			if (now && now !== LOADED) {
				told = true;
				ctx.ui?.notify(`Atlas was updated to ${now}; restart this omp session to load the new hook`, "warning");
			}
		} catch {}
		return undefined;
	});
}

/** POST one event; the answer is read only for the events that carry mail. Never throws. */
function post(name: string, event: Record<string, unknown>, ctx: Ctx): Promise<Response | void> | undefined {
	const ep = endpoint();
	if (!ep) return undefined;
	const body = {
		pane_key: process.env.ATLAS_PANE_KEY,
		launch_token: process.env.ATLAS_LAUNCH_TOKEN,
		tab_id: process.env.ATLAS_TAB_ID,
		worktree_id: process.env.ATLAS_WORKTREE_ID,
		agent: "omp",
		payload: payload(name, event, ctx),
	};
	return fetch(`http://127.0.0.1:${ep.port}/hook/omp`, {
		method: "POST",
		headers: { "content-type": "application/json", "x-atlas-hook-token": ep.token },
		body: JSON.stringify(body),
		signal: AbortSignal.timeout(1000),
	}).catch(() => {});
}

/** The message another agent or the person sent this session (`atlas agent`), if hostd answered with one. */
async function mail(name: string, event: Record<string, unknown>, ctx: Ctx): Promise<string | undefined> {
	try {
		const res = await post(name, event, ctx);
		if (!res || res.status !== 200) return undefined;
		const answer = (await res.json()) as { mail?: unknown };
		return typeof answer.mail === "string" ? answer.mail : undefined;
	} catch {
		return undefined;
	}
}

/** `atlas agent --json <args>` as this session: what it answered, refusals included. */
function atlas(args: string[], signal?: AbortSignal): Promise<{ ok: boolean; text: string; answer: Record<string, unknown> }> {
	const { promise, resolve } = Promise.withResolvers<{ ok: boolean; text: string; answer: Record<string, unknown> }>();
	const end = (ok: boolean, out: string) => {
		let answer: Record<string, unknown> = {};
		try {
			const v: unknown = JSON.parse(out);
			if (isObj(v)) answer = v;
		} catch {}
		resolve({ ok, text: out.trim(), answer });
	};
	try {
		const child = spawn("atlas", ["agent", "--json", ...args], {
			env: { ...process.env, ATLAS_AGENT: "omp" },
			stdio: ["ignore", "pipe", "pipe"],
			windowsHide: true,
			signal,
		});
		let out = "";
		let err = "";
		child.stdout.on("data", (d) => (out += d));
		child.stderr.on("data", (d) => (err += d));
		child.on("error", (e) => end(false, String(e)));
		child.on("close", (code) => end(code === 0, out || err));
	} catch (e) {
		end(false, String(e));
	}
	return promise;
}

/** Atlas's road between agents, as tools of the session. */
function registerTalk(pi: Api): void {
	const z = pi.zod;
	if (!pi.registerTool || !z) return;
	const who = () => z.string().describe("the agent's name, from atlas_agents");
	const tool = (
		name: string,
		description: string,
		shape: Record<string, Schema>,
		approval: "read" | "write" | "exec",
		argv: (p: Record<string, unknown>) => string[],
	) =>
		pi.registerTool?.({
			name,
			label: name,
			description,
			parameters: z.object(shape),
			approval,
			loadMode: "essential",
			async execute(_id, params, signal) {
				const r = await atlas(argv(params), signal);
				return { content: [{ type: "text", text: r.text }], isError: !r.ok };
			},
		});
	const seconds = (v: unknown, flag: string) => (typeof v === "number" ? [`${flag}=${Math.min(Math.max(Math.trunc(v), 0), 240)}`] : []);
	tool("atlas_agents", "The other agents and sessions you can reach through Atlas: {agents: [{name, engine, state, now, you}]}.", {}, "read", () => ["ls"]);
	tool(
		"atlas_agent_send",
		"Send a message to another agent or session (not your own subagents: those are agent://). There is no limit on how much you talk.",
		{ to: who(), text: z.string().describe("the message, 8 KB at most; for more, send a file's path") },
		"write",
		(p) => ["send", "--", String(p.to), String(p.text)],
	);
	tool(
		"atlas_agent_ask",
		"Ask another agent and wait for its answer. When the wait runs out the question stays: go on with atlas_agent_wait.",
		{ to: who(), text: z.string(), wait_seconds: z.number().optional().describe("default 120, at most 240") },
		"write",
		(p) => ["ask", ...seconds(p.wait_seconds ?? 120, "--wait"), "--", String(p.to), String(p.text)],
	);
	tool(
		"atlas_agent_reply",
		"Answer a message another agent or your person sent you, by its id.",
		{ id: z.string(), text: z.string() },
		"write",
		(p) => ["reply", "--", String(p.id), String(p.text)],
	);
	tool("atlas_agent_inbox", "The messages waiting for you; reading takes them.", {}, "read", () => ["inbox"]);
	tool(
		"atlas_agent_wait",
		"Wait for agents to finish their turns, or for answers to messages you asked.",
		{
			who: z.array(z.string()).describe("agents' names or message ids"),
			any: z.boolean().optional(),
			wait_seconds: z.number().optional().describe("default 120, at most 240"),
		},
		"read",
		(p) => [
			"wait",
			...seconds(p.wait_seconds ?? 120, "--timeout"),
			...(p.any === true ? ["--any"] : []),
			"--",
			...(Array.isArray(p.who) ? p.who.map(String) : []),
		],
	);
	tool(
		"atlas_agent_start",
		"Start a helper of any engine in a chat of its own, with no more permission than yours. Its result is written to you.",
		{ engine: z.string().describe("claude, codex, omp or opencode"), task: z.string(), name: z.string().optional() },
		"exec",
		(p) => ["start", ...(p.name ? [`--name=${p.name}`] : []), "--", String(p.engine), String(p.task)],
	);
}

/** omp's name for another omp session: its process id, alone or before a subagent's id (`parsePeerAddress` of omp). */
const OTHER_SESSION = /^agent:\/\/(\d+)(?=$|[/?#])/i;
/** The most bytes of a message of Atlas. */
const TEXT_MAX = 8 * 1024;

/**
 * `write agent://<pid>` reaches another session behind Atlas's back: send it through Atlas instead, so the person sees
 * it and Atlas's rules hold. Only a process Atlas knows no agent in is omp's business: whatever else stops Atlas
 * stops the write. `agent://<name>` (this session's own subagents) is never touched.
 */
function routeNative(pi: Api): void {
	pi.on("tool_call", async (event) => {
		const input = event.input as { path?: unknown; content?: unknown } | undefined;
		if (event.toolName !== "write" || typeof input?.path !== "string" || typeof input.content !== "string") return undefined;
		const pid = OTHER_SESSION.exec(input.path)?.[1];
		if (!pid) return undefined;
		// Checked here: neither fits in a command line, and a send that never started says nothing.
		if (Buffer.byteLength(input.content) > TEXT_MAX || input.content.includes("\0")) {
			return {
				block: true,
				reason: "Atlas did not send this: a message to another session holds 8 KB of text at most. Write it to a file and send its path with atlas_agent_send.",
			};
		}
		const r = await atlas(["send", "--", `pid:${pid}`, input.content]);
		if (r.ok) {
			const to = String(r.answer.to);
			return {
				block: true,
				reason: `Delivered through Atlas to "${to}" (message ${String(r.answer.id)}). Do not send it again. To go on talking to it use atlas_agent_send or atlas_agent_ask with to="${to}".`,
			};
		}
		if (r.answer.reason === "unknown_name") return undefined;
		return {
			block: true,
			reason: `Atlas did not send this: ${r.text || "the atlas command did not run"}\nDo what "next" says, or reach the agent with atlas_agent_send; tell your person if Atlas stays unavailable.`,
		};
	});
}

/** Who the session is and whom it reaches, once, for the agent a person talks to. */
function introduction(): (ctx: Ctx) => Promise<string | undefined> {
	const told = new Set<string>();
	return async (ctx) => {
		const id = ctx.sessionManager?.getSessionId?.() ?? "";
		if (ctx.agent?.kind === "sub" || told.has(id)) return undefined;
		told.add(id);
		const { answer } = await atlas(["intro"]);
		return typeof answer.text === "string" && answer.text ? answer.text : undefined;
	};
}

/**
 * Mail reaches a running omp without typing: with the result of a tool, at the end of a turn (which goes on with it)
 * and at the start of the next one.
 */
function carryMail(pi: Api): void {
	pi.on("tool_result", async (event, ctx) => {
		const text = await mail("tool_result", event ?? {}, ctx ?? {});
		return text ? { additionalContext: text } : undefined;
	});
	pi.on("session_stop", async (event, ctx) => {
		const text = await mail("session_stop", event ?? {}, ctx ?? {});
		return text ? { continue: true, additionalContext: text } : undefined;
	});
}

export default function atlasStatus(pi: Api): void {
	notifyWhenUpdated(pi);
	registerResume(pi);
	// A terminal or chat of Atlas. A crewmate has its own tools.
	const inAtlas = !!(process.env.ATLAS_PANE_KEY || process.env.ATLAS_CHAT_ID) && !process.env.ATLAS_PANE_KEY?.startsWith("crew:");
	const intro = inAtlas ? introduction() : undefined;
	if (inAtlas) {
		registerTalk(pi);
		routeNative(pi);
	}
	if (ENDPOINT) carryMail(pi);
	// The start of a turn takes the mail and, once, says who the session is.
	if (ENDPOINT || intro) {
		pi.on("before_agent_start", async (event, ctx) => {
			const said = await Promise.all([intro?.(ctx ?? {}), ENDPOINT ? mail("before_agent_start", event ?? {}, ctx ?? {}) : undefined]);
			const content = said.filter(Boolean).join("\n\n");
			return content ? { message: { customType: "atlas-mail", content, display: true, attribution: "agent" } } : undefined;
		});
	}
	if (!ENDPOINT) return;
	for (const name of EVENTS) {
		if (name === "before_agent_start") continue;
		pi.on(name, (event, ctx) => {
			const req = post(name, event ?? {}, ctx ?? {});
			// For tool_call events hostd writes the journal start before the tool runs, so the POST must
			// land before omp proceeds. Returning a Promise from the handler blocks omp until it settles.
			return name === "tool_call" ? req : undefined;
		});
	}
}
