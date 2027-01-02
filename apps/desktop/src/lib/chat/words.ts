/** Owns: the sentences of the chat, in the app's language: headers, the live row, counts, durations, notices. */
import { dateTime, formatNumber, list } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import { stageWords } from "./stageWords.ts";
import type { ChildItem, ToolItem } from "./model.ts";
import { categoryOf, nativeOf, toolName, type Category, type Native } from "./tools.ts";
import type { Count, Header, Live } from "./view.ts";

/** `8s`, `4 min`, `1 hr 5 min`: CLDR units. Never negative: a server's clock may be ahead. */
export function duration(ms: number): string {
	const s = Math.max(0, Math.floor(ms / 1000));
	const unit = (n: number, u: "second" | "minute" | "hour") =>
		formatNumber(n, { style: "unit", unit: u, unitDisplay: u === "second" ? "narrow" : "short" });
	if (s < 60) return unit(s, "second");
	const min = Math.floor(s / 60);
	if (min < 60) return unit(min, "minute");
	const rest = min % 60;
	const hours = unit(Math.floor(min / 60), "hour");
	return rest ? `${hours} ${unit(rest, "minute")}` : hours;
}

export function headerText(header: Header, now: number): string {
	if (header.state === "working")
		return header.since === undefined
			? m.chat_working()
			: m.chat_working_for({ time: duration(now - header.since) });
	// The line is down: this is what it did when it was last heard.
	if (header.state === "away") return m.chat_wire_last_seen_working();
	if (header.state === "cut") return m.chat_cut();
	const time = header.ms === undefined ? undefined : duration(header.ms);
	if (header.state === "worked") return time ? m.chat_worked_for({ time }) : m.chat_worked();
	if (header.state === "stopped") return time ? m.chat_stopped_after({ time }) : m.chat_stopped();
	return time ? m.chat_failed_after({ time }) : m.chat_failed();
}

const COUNTS: Record<Category, (inputs: { count: number }) => string> = {
	read: (i) => m.chat_count_read(i),
	edit: (i) => m.chat_count_edit(i),
	run: (i) => m.chat_count_run(i),
	search: (i) => m.chat_count_search(i),
	web: (i) => m.chat_count_web(i),
	other: (i) => m.chat_count_other(i),
};

/** "Read 3 files, edited 1 file": in order of first use; only the first clause is capitalised. */
export const sentence = (counts: readonly Count[]) =>
	counts
		.map(({ category, n }, i) => {
			const clause = COUNTS[category]({ count: n });
			return i ? clause.charAt(0).toLocaleLowerCase() + clause.slice(1) : clause;
		})
		.join(", ");

function nativeText({ what, name }: Native, running: boolean): string {
	switch (what) {
		case "agents":
			return running ? m.chat_native_agents_now() : m.chat_native_agents();
		case "agent_read":
			return running ? m.chat_native_agent_read_now({ name }) : m.chat_native_agent_read({ name });
		case "agent_wrote":
			return running ? m.chat_native_agent_wrote_now({ name }) : m.chat_native_agent_wrote({ name });
		case "waited":
			return running ? m.chat_native_waiting() : m.chat_native_waited();
		case "jobs":
			return running ? m.chat_native_jobs_now() : m.chat_native_jobs();
		case "job":
			return running ? m.chat_native_job_now({ name }) : m.chat_native_job({ name });
		case "job_stopped":
			return running ? m.chat_native_job_stopping({ name }) : m.chat_native_job_stopped({ name });
		case "job_wrote":
			return running ? m.chat_native_job_writing({ name }) : m.chat_native_job_wrote({ name });
	}
}

/** A call in the past or the present tense, naming its subject. */
export function callText(
	call: Pick<ToolItem, "tool" | "summary" | "verb" | "object">,
	running = false,
): string {
	const native = nativeOf(call);
	if (native) return nativeText(native, running);
	const summary = call.object ?? call.summary;
	const category = categoryOf(call.tool, call.verb);
	if (!summary || category === "other") {
		const tool = toolName(call.tool);
		return running ? m.chat_using_tool({ tool }) : m.chat_used_tool({ tool });
	}
	switch (category) {
		case "read":
			return running ? m.chat_reading({ subject: summary }) : m.chat_read_one({ subject: summary });
		case "edit":
			return running ? m.chat_editing({ subject: summary }) : m.chat_edited({ subject: summary });
		case "run":
			return running ? m.chat_running({ subject: summary }) : m.chat_ran({ subject: summary });
		case "search":
			return running ? m.chat_searching({ subject: summary }) : m.chat_searched({ subject: summary });
		case "web":
			return running ? m.chat_browsing({ subject: summary }) : m.chat_browsed({ subject: summary });
	}
}

/** `command`: a background job runs; an agent works. */
export function childState(state: ChildItem["state"], command = false): string {
	switch (state) {
		case "running":
			return command ? m.chat_state_running() : m.chat_working();
		case "waiting":
			return m.chat_state_waiting();
		case "done":
			return m.chat_state_done();
		case "failed":
			return m.chat_failed();
		case "cancelled":
			return m.chat_stopped();
		case "unknown":
			return m.chat_call_unknown();
	}
}

export function liveText(live: Live, now: number): string {
	switch (live.kind) {
		case "needs":
			return live.what === "approval"
				? m.chat_needs_approval()
				: live.what === "question"
					? m.chat_needs_answer()
					: m.chat_needs_card();
		case "stopping":
			return m.chat_stopping();
		case "offline":
			return m.chat_offline();
		case "waiting":
			if (live.who?.length) return m.chat_waiting_for({ who: list(live.who) });
			if (live.place)
				return live.place === 1 ? m.crew_side_next_in_line() : m.crew_side_place({ n: live.place });
			return stageWords(live.code);
		case "retrying": {
			if (live.resetsAt !== undefined)
				return m.chat_usage_limit({ time: dateTime(live.resetsAt, { timeStyle: "short" }) });
			const secs = Math.ceil((live.retryAt - now) / 1000);
			const { attempt, max } = live;
			return secs > 0 ? m.chat_retrying_in({ secs, attempt, max }) : m.chat_retrying({ attempt, max });
		}
		case "compacting":
			return m.chat_compacting();
		case "call":
			return callText(live.call, true);
		case "writing":
			return m.chat_writing();
		case "silent":
			return live.engine ? m.chat_silent_engine({ engine: live.engine }) : m.chat_silent();
		case "starting":
			return m.chat_starting({ engine: live.engine });
		case "thinking":
			return m.chat_thinking();
		case "working":
			return m.chat_working();
	}
}

/** A step of effort: our word for a level we know, the engine's own name for one we do not. */
export function effortName(step: { id: string; name: string }): string {
	if (step.id === "minimal") return m.chat_effort_minimal();
	if (step.id === "low") return m.chat_effort_low();
	if (step.id === "medium") return m.chat_effort_medium();
	if (step.id === "high") return m.chat_effort_high();
	if (step.id === "xhigh") return m.chat_effort_xhigh();
	if (step.id === "max") return m.chat_effort_max();
	if (step.id === "auto") return m.chat_effort_auto();
	if (step.id === "off") return m.chat_effort_off();
	return step.name;
}

/**
 * Who answered, from hostd's name for them: on this computer it is the person reading, another device is said, and only
 * another person is named. `desktop` is a client's name, not a person's.
 */
export function answererName(by: string | undefined): string | undefined {
	if (!by) return undefined;
	if (by === "desktop") return m.chat_by_you();
	if (by === "phone" || by.startsWith("phone:")) return m.chat_by_you_phone();
	return by;
}

/** Where a picture came from. */
export function originText(origin: string): string {
	if (origin === "browser") return m.chat_origin_browser();
	if (origin === "simulator") return m.chat_origin_simulator();
	if (origin === "screen" || origin === "app") return m.chat_origin_screen();
	return origin === "person" ? m.chat_image() : m.chat_picture_by_agent();
}

/** What stands for the live row's label once nothing has been heard for a while: who, and for how long. */
export function quietText(live: Live, elapsed: number): string {
	const time = duration(elapsed);
	const engine = "engine" in live ? live.engine : undefined;
	return engine ? m.chat_quiet_engine({ engine, time }) : m.chat_quiet_for({ time });
}

export function noticeText(code: string, params: Record<string, string>): string {
	if (code === "compaction") return m.chat_notice_compaction();
	if (code === "retry_fallback")
		return m.chat_notice_retry_fallback({ from: params.from ?? "?", to: params.to ?? "?" });
	if (code === "session_restarted") return m.chat_notice_session_restarted();
	if (code === "session_lost") return m.chat_notice_session_lost();
	if (code === "session_moved") return m.chat_notice_session_moved();
	if (code === "dialog_cancelled") return m.chat_notice_dialog_cancelled({ dialog: params.method ?? "" });
	if (code === "option_failed") return m.chat_notice_option_failed({ why: params.why ?? "" });
	if (code === "mode_next_turn") return m.chat_notice_mode_next_turn();
	if (code === "engine_exited") return m.chat_notice_engine_exited({ why: params.why ?? "" });
	if (code === "engine_notice") return m.chat_notice_engine_notice({ message: params.message ?? "" });
	if (code === "sign_in")
		return m.chat_notice_sign_in({ how: params.how ?? "", methods: params.methods ?? "" });
	if (code === "acp_version") return m.chat_notice_acp_version({ version: params.version ?? "?" });
	if (code === "acp_no_pictures") return m.chat_notice_acp_no_pictures();
	if (code === "acp_stop") return m.chat_notice_acp_stop({ reason: params.reason ?? "" });
	if (code === "became_crewmate") return m.chat_notice_became_crewmate({ name: params.name ?? "" });
	if (code === "engine_switched") {
		const { engine = "", lost } = params;
		return lost
			? m.chat_notice_engine_switched_lost({ engine, lost })
			: m.chat_notice_engine_switched({ engine });
	}
	// A newer hostd's code: said as it is rather than not at all.
	return code.replace(/_/g, " ");
}
