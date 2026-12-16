// Drives the official AG-UI client (@ag-ui/client) against hostd's outbound endpoint: start a run, read it, answer its
// interrupt with `resume`, read the continuation, watch the finished run, reconnect with Last-Event-ID. Prints one JSON
// object. Used by the Rust test `agui_official_client` (crates/atlas-host/src/crew/tests/agui_outbound.rs).
//
//   bun scripts/agui/client.ts <url of POST /agui/crewmates/<id>> <token> <prompt> <answer>
import { HttpAgent } from "@ag-ui/client";
import type { RunAgentInput } from "@ag-ui/core";

const [url, token, prompt, answer] = process.argv.slice(2);

// `RunAgentParameters` has no `resume`: add it to the one request, the way a client that follows 1.0 does.
class Agent extends HttpAgent {
	extra: Record<string, unknown> = {};
	protected override requestInit(input: RunAgentInput): RequestInit {
		return super.requestInit({ ...input, ...this.extra });
	}
}

interface Seen {
	types: string[];
	runIds: string[];
	outcome: unknown;
	error?: string;
	text: string;
}

async function run(agent: Agent, params: Record<string, unknown> = {}): Promise<Seen> {
	const seen: Seen = { types: [], runIds: [], outcome: null, text: "" };
	try {
		await agent.runAgent(params, {
			onEvent: ({ event }) => {
				seen.types.push(event.type);
			},
			onRunStartedEvent: ({ event }) => {
				seen.runIds.push(event.runId);
			},
			onRunFinishedEvent: ({ event }) => {
				seen.outcome = event.outcome ?? { type: "success" };
			},
			onTextMessageContentEvent: ({ event }) => {
				seen.text += event.delta;
			},
		});
	} catch (e) {
		seen.error = String((e as Error).message ?? e);
	}
	return seen;
}

const headers = { Authorization: `Bearer ${token}` };
const out: Record<string, Seen> = {};

// 1. A run: the newest user message is the task. The agent parks on a card: an interrupt outcome.
const first = new Agent({ url, headers, threadId: "ignored-by-hostd" });
first.messages = [{ id: "u1", role: "user", content: prompt }];
out.first = await run(first, { runId: "client-minted" });

// 2. The answer: `resume` names the interrupt; the continuation is a second run.
const outcome = out.first.outcome as { type: string; interrupts?: { id: string }[] } | null;
if (outcome?.type === "interrupt") {
	const second = new Agent({ url, headers, threadId: "ignored-by-hostd" });
	second.extra = { resume: [{ interruptId: outcome.interrupts![0].id, status: "resolved", payload: answer }] };
	out.second = await run(second, { runId: "client-minted-2" });
}

// 3. A watch of the finished task: the same HttpAgent, `forwardedProps` names what to attach to.
const task = out.first.runIds[0];
const watch = new Agent({ url, headers });
out.watch = await run(watch, { forwardedProps: { "dev.atlas": { attach: task } } });

// 4. Reconnecting after an event already seen: the header is the client's to send.
const resumed = new Agent({ url, headers: { ...headers, "Last-Event-ID": "1" } });
out.reconnect = await run(resumed, { forwardedProps: { "dev.atlas": { attach: task } } });

console.log(JSON.stringify(out));
