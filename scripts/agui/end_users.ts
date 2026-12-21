// Drives the official AG-UI client (@ag-ui/client) the way an app (Koatla) does for its people: one token, two end users.
// Eduardo starts a run that parks on a card, Maria tries to answer it (403), Eduardo answers it, Maria starts one of her own
// (her own thread), and a request that names nobody is refused (422). Prints one JSON object. Used by the Rust test
// `the_official_client_runs_two_end_users_end_to_end` (crates/atlas-host/src/crew/tests/agui_end_users.rs), over plain HTTP
// and, with NODE_EXTRA_CA_CERTS, over a TLS front.
//
//   bun scripts/agui/end_users.ts <url of POST /agui/crewmates/<id>> <token>
import { HttpAgent } from "@ag-ui/client";
import type { RunAgentInput } from "@ag-ui/core";

const [url, token] = process.argv.slice(2);

class Agent extends HttpAgent {
	extra: Record<string, unknown> = {};
	protected override requestInit(input: RunAgentInput): RequestInit {
		return super.requestInit({ ...input, ...this.extra });
	}
}

interface Seen {
	threadIds: string[];
	runIds: string[];
	outcome: unknown;
	error?: string;
	text: string;
}

type EndUser = { id: string; name: string } | undefined;

async function run(prompt: string | undefined, who: EndUser, resume?: unknown): Promise<Seen> {
	const agent = new Agent({ url, headers: { Authorization: `Bearer ${token}` }, threadId: "ignored-by-hostd" });
	if (prompt !== undefined) agent.messages = [{ id: "u1", role: "user", content: prompt }];
	if (resume) agent.extra = { resume };
	const seen: Seen = { threadIds: [], runIds: [], outcome: null, text: "" };
	try {
		await agent.runAgent(
			{ forwardedProps: { "dev.atlas": who ? { end_user: who } : {} } },
			{
				onRunStartedEvent: ({ event }) => {
					seen.threadIds.push(event.threadId);
					seen.runIds.push(event.runId);
				},
				onRunFinishedEvent: ({ event }) => {
					seen.outcome = event.outcome ?? { type: "success" };
				},
				onTextMessageContentEvent: ({ event }) => {
					seen.text += event.delta;
				},
			},
		);
	} catch (e) {
		seen.error = String((e as Error).message ?? e);
	}
	return seen;
}

const eduardo = { id: "koatla:u-42", name: "Eduardo" };
const maria = { id: "koatla:u-77", name: "Maria" };
const out: Record<string, Seen> = {};

out.eduardo = await run("PARKME: line 3 is stopped, what do I do?", eduardo);
const card = (out.eduardo.outcome as { interrupts?: { id: string }[] } | null)?.interrupts?.[0]?.id;
if (card) {
	const answer = [{ interruptId: card, status: "resolved", payload: "A" }];
	out.mariaAnswers = await run(undefined, maria, answer);
	out.eduardoAnswers = await run(undefined, eduardo, answer);
}
// A crewmate runs one task at a time (`concurrency`), and a card waiting for its person holds it: Maria's run comes after.
out.maria = await run("hello", maria);
out.nobody = await run("hi", undefined);

console.log(JSON.stringify(out));
