// managed by atlas setup — atlas __ATLAS_VERSION__ — do not edit; `atlas setup omp --apply` rewrites this file
//
// Posts omp lifecycle events to Atlas Desktop so it can show agent state
// (working / waiting / blocked / done) per terminal. Inert unless omp runs in an
// Atlas Desktop terminal (ATLAS_HOOK_ENDPOINT set). The endpoint file is re-read
// on every event, so it survives app restarts. Never throws; 1s timeout.

import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";

interface Ctx {
	hasUI?: boolean;
	ui?: { notify(message: string, type?: "info" | "warning" | "error"): void };
	sessionManager?: { getSessionId?: () => string; getSessionFile?: () => string | undefined };
	cwd?: string;
	model?: { id?: string };
}
type Handler = (event: Record<string, unknown>, ctx: Ctx) => unknown;
interface Api {
	on(event: string, handler: Handler): void;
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
	if (!ENDPOINT) return;
	carryMail(pi);
	for (const name of EVENTS) {
		// The start of a turn also takes mail; every other event is only said.
		if (name === "before_agent_start") {
			pi.on(name, async (event, ctx) => {
				const text = await mail(name, event ?? {}, ctx ?? {});
				return text ? { message: { customType: "atlas-mail", content: text, display: true, attribution: "agent" } } : undefined;
			});
			continue;
		}
		pi.on(name, (event, ctx) => {
			const req = post(name, event ?? {}, ctx ?? {});
			// For tool_call events hostd writes the journal start before the tool runs, so the POST must
			// land before omp proceeds. Returning a Promise from the handler blocks omp until it settles.
			return name === "tool_call" ? req : undefined;
		});
	}
}
