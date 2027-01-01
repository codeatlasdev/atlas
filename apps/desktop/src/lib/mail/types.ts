/** Messages between agents, as hostd keeps them (`agent_mail`, `agent_names`). Times are milliseconds. */

/** `feat-cli/claude`, or `feat-cli/claude@linux` when it is on another computer. */
export type AgentName = string;

export type MailState = "waiting" | "delivered" | "read" | "answered" | "refused" | "expired";

export interface AgentMail {
	id: string;
	from: AgentName;
	to: AgentName;
	/** A pty or a conversation, when it is on this computer. */
	from_tab?: string;
	to_tab?: string;
	kind: "say" | "ask";
	text: string;
	reply_to?: string;
	at: number;
	state: MailState;
	/** A code (`whys` in the wire fixture); a newer hostd may send one this app has no words for. */
	why?: string;
}

export interface AgentEntry {
	name: AgentName;
	engine: string;
	worktree?: string;
	state: string;
	now?: string;
	tab?: string;
	computer: string;
	kind?: "agent" | "crewmate";
}
