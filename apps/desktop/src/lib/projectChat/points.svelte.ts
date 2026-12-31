/**
 * Owns: what `@` points at in a project chat besides files: what is not committed, the project's other conversations, the
 * services' logs and the engine's MCP servers. Read when `@` is typed; nothing is watched.
 */
import { git, type GitStatus } from "#lib/api.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";
import type { Point } from "#lib/chat/menu.ts";
import { ago } from "#lib/components/sidebar/discovery.ts";
import { m } from "#lib/i18n/m.ts";
import { stateLabel } from "#lib/panel/stateLabel.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import type { Server } from "./chatMenu.svelte.ts";
import { foldersOf, listSessions, type Session } from "./sessions.ts";

const SESSIONS = 40;
const FILES_TOLD = 12;

/** The changed paths once each, without what git ignores. */
const changedOf = (status: GitStatus) => [
	...new Set(status.entries.filter((e) => e.x !== "!").map((e) => e.path)),
];

/** First in the list, so it has its row before git answers: one that came later would push the others from the pointer. */
function changesPoint(status: GitStatus | "asking" | undefined): Point[] {
	if (!status) return [];
	const point = { section: "change", label: "@changes", mark: "@changes" } as const;
	if (status === "asking") return [point];
	const paths = changedOf(status);
	if (!paths.length) return [{ ...point, detail: m.chat_menu_changes_none() }];
	const detail = m.chat_menu_changes_detail({ count: paths.length });
	return [{ ...point, detail, subs: paths.slice(0, FILES_TOLD).map((name) => ({ name })) }];
}

function sessionPoint(s: Session): Point[] {
	if (!s.mark) return [];
	const engine = builtinAgent(s.agent)?.label ?? s.agent;
	const detail = [engine, ago(s.updated_ms / 1000)].join(" · ");
	return [{ section: "session", label: s.title ?? engine, mark: s.mark, detail, agent: s.agent }];
}

export function serverPoint(s: Server, engine: string): Point {
	const off = {
		on: undefined,
		starting: undefined,
		sign_in: m.chat_menu_server_sign_in({ engine }),
		failed: s.why ? m.chat_menu_server_failed({ why: s.why }) : m.chat_menu_server_failed_bare(),
		off: m.chat_menu_server_off({ engine }),
	}[s.state ?? "on"];
	const detail =
		s.state === "starting"
			? m.chat_menu_server_starting()
			: s.tools
				? m.chat_menu_server_tools({ count: s.tools })
				: undefined;
	return { section: "server", label: s.name, mark: `@mcp:${s.name}`, detail, off };
}

export class Points {
	#sessions = $state.raw<Session[]>([]);
	/** Undefined: the folder has no git. */
	#status = $state.raw<GitStatus | "asking" | undefined>("asking");
	#asked = 0;

	constructor(
		private worktreeId: string,
		/** The conversation that points: it is not in its own list. */
		private self: string,
	) {}

	async read(): Promise<void> {
		const mine = ++this.#asked;
		const cwds = foldersOf(this.worktreeId, "project");
		const [sessions, status] = await Promise.all([
			listSessions({ cwds, limit: SESSIONS }).catch(() => undefined),
			git.status(this.worktreeId).catch(() => undefined),
		]);
		if (mine !== this.#asked) return;
		this.#sessions = sessions?.sessions.filter((s) => s.conversation !== this.self) ?? [];
		this.#status = status;
	}

	/** The log of a service is a file of the folder, which the engine reads by itself. */
	#services(): Point[] {
		return (store.live[this.worktreeId]?.services ?? []).map((s) => ({
			section: "service",
			label: s.name,
			mark: `@.logs/${s.name}.log`,
			detail: stateLabel(s.state),
		}));
	}

	list(servers: readonly Server[], engine: string): Point[] {
		return [
			...changesPoint(this.#status),
			...this.#sessions.flatMap(sessionPoint),
			...this.#services(),
			...servers.map((s) => serverPoint(s, engine)),
		];
	}
}
