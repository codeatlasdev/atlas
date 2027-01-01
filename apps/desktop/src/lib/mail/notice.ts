/** Owns: telling the person that an agent answered: the bell and the banner, once per answer, across restarts. */
import { invoke } from "@tauri-apps/api/core";
import { m } from "#lib/i18n/m.ts";
import { agents, INBOX_MAX } from "#lib/stores/agents.svelte.ts";
import { uid, ws } from "#lib/stores/workspace.svelte.ts";
import { shouldNotify } from "#lib/termNotice.ts";
import { mail } from "./mail.svelte.ts";
import type { AgentMail } from "./types.ts";

/** The answers the person was already told of. */
const NOTICED = "atlas.mail.noticed";
const NOTICED_MAX = 200;

/** From now on every answer is told, and those that came while the app was closed. */
export function tellAnswers() {
	mail.onAnswer(mailNotice);
	void mail.load();
}

/** The entry of an answer is read when the message is. */
export function mailNotice(x: AgentMail) {
	if (x.state === "read") {
		const entry = agents.inbox.find((n) => n.mail?.id === x.id);
		if (entry) entry.read = true;
		return;
	}
	if (x.state !== "waiting" && x.state !== "delivered") return;
	const told: string[] = JSON.parse(localStorage.getItem(NOTICED) ?? "[]");
	if (told.includes(x.id)) return;
	localStorage.setItem(NOTICED, JSON.stringify([...told, x.id].slice(-NOTICED_MAX)));
	const entry = {
		id: uid(),
		ts: Date.now(),
		worktreeId: "",
		tabId: "",
		title: "",
		mail: { id: x.id, from: x.from },
		body: x.text.replace(/\s+/g, " ").trim().slice(0, 120),
		read: false,
	};
	agents.inbox = [entry, ...agents.inbox].slice(0, INBOX_MAX);
	const tabVisible = ws.view === "agents" && mail.page === "messages";
	if (shouldNotify(agents.notify, { windowFocused: agents.focused, tabVisible }))
		void invoke("agent_notify", {
			title: m.mail_notice_title({ agent: x.from }),
			body: entry.body,
			sound: agents.notify.sound,
		}).catch(() => {});
}
