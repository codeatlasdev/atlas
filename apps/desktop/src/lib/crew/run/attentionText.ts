/**
 * Owns: the words of the attention list, from what an entry is (`kind`, the card's kind) and what answering it takes.
 * One static `m.*` call per phrase, so each message stays in the chunk of the screen that uses it.
 */
import type { CrewmateTask, PendingApproval } from "#lib/crew.ts";
import type { AttentionEntry } from "#lib/crew/attention.ts";
import { authorNamed } from "#lib/crew/chat/authors.ts";
import { needText } from "#lib/crew/chat/taskNotes.ts";
import { displayName, type People } from "#lib/crew/people/people.ts";
import { saidCall } from "#lib/crew/run/heldCall.ts";
import { m } from "#lib/i18n/m.ts";

/** The question a crewmate asked, from the task it asked it on. */
function asked(e: AttentionEntry, task: CrewmateTask | undefined): string | undefined {
	if (e.kind === "question") return task?.ask?.question;
	if (e.kind !== "card") return undefined;
	const action = task?.action;
	return action?.kind === "choose" ? action.question : action?.kind === "input" ? action.label : undefined;
}

/** What is wrong or asked: the question itself when its task is known, the command of a held call, "Needs a choice"... */
export function attentionTitle(e: AttentionEntry, task?: CrewmateTask, held?: PendingApproval): string {
	const question = asked(e, task)?.trim().split("\n", 1)[0];
	if (question) return question;
	switch (e.kind) {
		case "approval":
			return saidCall(held, e.tool).text;
		case "question":
			return m.crew_run_attention_question();
		case "failed":
			return m.crew_run_attention_failed();
		case "budget":
			return m.crew_run_attention_budget();
		case "needs":
			return e.need ? needText(e.need, e.crewmateName) : m.crew_run_attention_needs();
		case "merge_ready":
			return m.crew_prs_title({ count: e.ready ?? 0 });
		case "card":
			switch (e.actionKind) {
				case "connect_github":
					return m.crew_run_attention_card_connect_github();
				case "provide_secret":
					return m.crew_run_attention_card_provide_secret();
				case "input":
					return m.crew_run_attention_card_input();
				case "choose":
					return m.crew_run_attention_card_choose();
				case "sign_in_engine":
					return m.crew_run_attention_card_sign_in_engine();
				case "add_trigger":
					return m.crew_run_attention_card_add_trigger();
				case "refused":
					return m.crew_run_attention_card_refused();
				case "dropped":
					return m.crew_run_attention_card_dropped();
				case "prove_ui":
					return m.crew_run_attention_card_prove_ui();
				case "uncertain_call":
					return m.crew_run_attention_card_uncertain_call();
				case "delegation":
					return m.crew_run_attention_card_delegation();
				case "unattended_engine":
					return m.crew_run_attention_card_unattended_engine();
				case "engine_limit":
					return m.crew_run_attention_card_engine_limit();
				case "approval":
					return m.crew_run_attention_card_approval();
			}
	}
	return m.crew_chat_header_needs_you();
}

/** What answering means, from the command and the values it takes: "Allow or deny", "Raise the limit or stop the task"... */
export function answerMeaning(e: AttentionEntry): string | undefined {
	const { via, values = [], input } = e.answer;
	const has = (v: string) => values.includes(v);
	if (via === "agent_approve") return m.crew_run_answer_allow_deny();
	// The buttons of a refused tool say it in full.
	if (via === "crew_task_unblock") return undefined;
	if (via === "crewmate_task") return m.crew_run_answer_new_task();
	if (via === "crew_github_connect_resume") return m.crew_run_answer_connect();
	if (input === "secret") return m.crew_run_answer_secret();
	if (has("raise")) return m.crew_run_answer_raise_stop();
	if (has("allow") && via === "crewmate_action_answer") return m.crew_run_answer_allow_deny_task();
	if (has("override")) return m.crew_run_answer_retry_override();
	if (has("happened")) return m.crew_run_answer_happened();
	if (has("dismiss")) return m.crew_run_answer_dismiss();
	if (has("add")) return m.crew_run_answer_add_skip();
	if (has("done")) return m.crew_run_answer_done();
	if (has("retry")) return m.common_action_retry();
	if (values.length > 0) return m.crew_run_answer_pick();
	if (input === "text") return m.crew_run_answer_text();
	return undefined;
}

/**
 * On a server with members (#1316): who asked for the work and, when the list shows everyone's, who it is for ("Asked by Luan ·
 * For Ana"). Empty on a server that says neither.
 */
export function whoLine(e: AttentionEntry, people: People | null | undefined, everyone: boolean): string {
	const parts: string[] = [];
	if (e.askedBy) parts.push(m.crew_chat_people_author_asked_by({ name: authorNamed(e.askedBy, people) }));
	if (everyone && e.forMember && e.forMember !== people?.me) {
		const who = people?.members.find((x) => x.id === e.forMember);
		parts.push(m.crew_chat_people_for({ name: who ? displayName(who) : e.forMember }));
	}
	return parts.join(" · ");
}
