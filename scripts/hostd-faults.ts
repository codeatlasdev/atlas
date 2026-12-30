// `bun run hostd:faults` (#1571): runs the named fault tests of hostd, each on a throwaway hostd dir, prints one line
// per fault and fails on a test that fails, a test that no longer exists (or did not run) and a budget over its limit
// (scripts/hostd-budgets.json). `--short` (default) is in `check:changed`; `--long` runs every night.
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { argvOf } from "./checks/run.ts";

export type Os = "macos" | "linux" | "windows";

export interface Fault {
	id: string;
	fault: string;
	/** `<file stem>::<fn>` of crates/atlas-cli/tests/hostd, or `host:<path>::<fn>` of the atlas-host library. */
	tests: string[];
	/** Runs only with `--long`. */
	long?: boolean;
	/** Where the tests exist (default: macOS and Linux). */
	os?: Os[];
	/** Budgets (keys of the budgets file) its tests report. */
	budgets?: string[];
}

export const FAULTS: Fault[] = [
	{ id: "app-killed", fault: "Atlas Desktop quits, crashes, is killed or force quit", os: ["macos"], tests: ["service::a_hostd_started_the_old_way_moves_into_the_service_and_keeps_its_terminal"] },
	{ id: "supervisor-killed", fault: "the supervisor is killed, or hostd is stopped", os: ["macos"], tests: ["service::the_service_restarts_a_killed_hostd_and_not_a_stopped_one"] },
	{ id: "hostd-kill9", fault: "hostd crashes or is killed with kill -9", tests: ["keeper::ten_crashes_in_a_row_cost_no_terminal", "keeper::a_program_that_ends_while_hostd_is_away_reports_its_real_exit_code", "keeper::kill_in_the_middle_of_a_spawn_leaves_no_program_behind", "keeper::kill_in_the_middle_of_a_resize_keeps_the_size_the_program_sees", "keeper_lines::kill_9_of_hostd_keeps_20_terminals_and_loses_no_line_it_had_not_read"] },
	{ id: "upgrade", fault: "hostd is updated, and the update fails or is cut in the middle", tests: ["upgrade::upgrade_hands_live_ptys_to_a_new_hostd_without_killing_the_program", "upgrade::failed_upgrade_leaves_the_old_hostd_and_its_ptys_running", "upgrade::successor_dying_before_confirming_gives_the_ptys_back", "keeper::kill_in_the_middle_of_a_live_upgrade_keeps_every_terminal"] },
	{ id: "blocked-runtime", fault: "the hostd runtime stops answering", tests: ["care::a_blocked_runtime_leaves_a_stack_sample_and_is_reported", "restart_keeps::a_stuck_hostd_under_the_supervisor_restarts_and_keeps_every_terminal", "restart_keeps::a_stuck_hostd_that_nothing_would_restart_is_left_running"] },
	{ id: "memory-limit", fault: "hostd passes its memory limit", tests: ["host:care/health::a_silent_runtime_and_a_large_footprint_are_each_reported_once"] },
	{ id: "keeper-killed", fault: "the keeper crashes or hangs", tests: ["keeper::a_killed_keeper_is_said_and_replaced_and_the_terminals_stay_protected", "keeper::a_hung_keeper_never_blocks_the_start_and_its_terminals_come_back", "keeper_faults::a_keeper_that_dies_with_terminals_missing_leaves_their_scrollback_shown"] },
	{ id: "power-loss", fault: "hostd and the keeper are both gone: restore from disk", tests: ["term_return::ten_terminals_come_back_after_a_power_loss_with_folder_title_size_and_screen", "term_return::a_half_written_record_leaves_the_previous_one_and_a_newer_one_is_kept_and_skipped"] },
	{ id: "full-disk", fault: "the disk is full or the folder cannot be written", tests: ["care::a_folder_that_cannot_be_written_keeps_terminals_and_is_said_once_until_it_can", "keeper_faults::no_sweep_ends_a_terminal_while_the_registry_cannot_be_written"] },
	{ id: "clock-moved", fault: "the clock is moved back", tests: ["host:care/restart::a_clock_that_went_back_keeps_the_limit"] },
	{ id: "logout", fault: "the person logs out or stops hostd", tests: ["term_return::after_a_stop_or_a_logout_the_terminals_are_offered_again"] },
	{ id: "reboot", fault: "the machine reboots", tests: ["term_return::a_pid_reused_after_a_reboot_is_neither_taken_for_the_terminal_nor_signalled", "care::a_clean_exit_a_kill_a_crash_and_a_reboot_give_four_causes"] },
	{ id: "50-terminals", fault: "50 terminals", tests: ["keeper::a_keeper_stays_small_with_50_terminals_and_uses_no_cpu_when_quiet"] },
	{ id: "output-flood", fault: "a program prints without end", tests: ["pty::a_client_that_never_reads_is_dropped_with_a_reason_and_can_reattach"] },
	{ id: "stuck-client", fault: "a client stops reading", tests: ["keeper_faults::a_client_that_never_reads_does_not_freeze_the_keeper"] },
	{ id: "chat-turn", fault: "hostd is killed or updated while a chat's turn runs", tests: ["chat_keeper::kill_9_while_text_streams_keeps_every_engine_and_every_word_once", "chat_keeper::an_update_of_hostd_in_the_middle_of_a_turn_cuts_nothing"] },
	{ id: "crew-turn", fault: "hostd is killed or updated while a crewmate's turn runs", tests: ["crew_keeper::a_killed_hostd_takes_the_turn_up_again", "crew_keeper::a_killed_hostd_takes_a_codex_turn_up_again", "crew_keeper::a_killed_hostd_takes_an_opencode_turn_up_again", "crew_keeper::an_update_leaves_the_turn_running"] },
	{ id: "budgets", fault: "hostd's memory, CPU, start and recovery with a few terminals", budgets: ["start_to_first_answer_ms", "footprint_4_terminals_mb", "footprint_per_terminal_mb", "idle_cpu_percent", "recover_20_terminals_ms"], tests: ["budgets::measure_hostd_budgets"] },
	{ id: "300mb-transcript", fault: "a client reads a 300 MB session", long: true, budgets: ["big_session_growth_mb", "big_session_echo_p99_ms"], tests: ["host:agents/reader_measure::measure_big_session"] },
	{ id: "measures", fault: "the other measurements", long: true, tests: ["host:agents/reader_measure::measure_overview", "keeper::measure_echo_latency_and_throughput", "chat_keeper::measure_the_time_to_the_first_word", "chat_keeper::measure_twenty_chats_at_rest_first_word", "chat_keeper::measure_the_time_to_the_first_word_after_kill_9"] },
];

/** `--long` runs the short list this many times. */
const REPEATS = 3;

/** atlas-host modules named in FAULTS: source file and test module path. */
const HOST: Record<string, [file: string, module: string]> = {
	"care/health": ["care/health.rs", "care::health::tests"],
	"care/restart": ["care/restart.rs", "care::restart::tests"],
	"agents/reader_measure": ["agents/reader_measure_tests.rs", "agents::reader_tests::measure"],
};

/** Where a test lives: its source file, function and nextest id (`binary-id name`). */
export function locate(test: string) {
	const cut = test.lastIndexOf("::");
	const where = test.slice(0, cut);
	const fn = test.slice(cut + 2);
	if (where.startsWith("host:")) {
		const [file, module] = HOST[where.slice(5)]!;
		return { file: `crates/atlas-host/src/${file}`, fn, binary: "atlas-host", name: `${module}::${fn}` };
	}
	return { file: `crates/atlas-cli/tests/hostd/${where}.rs`, fn, binary: "atlas-cli::hostd", name: `${where}::${fn}` };
}

/** The tests of `faults` that are no longer in their file. */
export function missing(faults: Fault[], root: string): string[] {
	return faults.flatMap((f) => f.tests).filter((t) => {
		const { file, fn } = locate(t);
		try {
			return !new RegExp(`\\bfn ${fn}\\s*\\(`).test(readFileSync(join(root, file), "utf8"));
		} catch {
			return true;
		}
	});
}

export interface Budget {
	limit: number;
	last_good: number;
	unit: string;
}

/** `binary-id name` -> passed and seconds, from nextest's status lines (the last one of a test wins). */
export function statuses(output: string): Map<string, { ok: boolean; seconds: number }> {
	const out = new Map<string, { ok: boolean; seconds: number }>();
	const line = /^\s*(PASS|LEAK|FAIL|TIMEOUT|ABORT|SIG[A-Z]+|LEAK-FAIL)\s+\[\s*([\d.]+)s\]\s+(?:\([^)]*\)\s+)?(\S+) (\S+)\s*$/gm;
	for (const [, status, seconds, binary, name] of output.matchAll(line)) out.set(`${binary} ${name}`, { ok: status === "PASS" || status === "LEAK", seconds: Number(seconds) });
	return out;
}

/** The `BUDGET <id> <value>` lines the tests print. Over the repeats: a time (`_ms`) by the best one, which is hostd's
 * and not the load of the machine; memory and the rest by the worst. */
export function measured(output: string): Map<string, number> {
	const out = new Map<string, number>();
	for (const [, id, value] of output.matchAll(/^\s*BUDGET (\w+) ([\d.]+)\s*$/gm)) {
		const before = out.get(id!);
		out.set(id!, before === undefined ? Number(value) : (id!.endsWith("_ms") ? Math.min : Math.max)(Number(value), before));
	}
	return out;
}

export interface Row {
	id: string;
	fault: string;
	tests: string[];
	status: "pass" | "fail" | "missing" | "skipped" | "planned";
	seconds: number;
}

export interface Judged {
	ok: boolean;
	faults: Row[];
	budgets: (Budget & { id: string; value: number | null; ok: boolean })[];
}

/** What the output of a run says about each fault and budget. `output` undefined: a dry run. */
export function judge(faults: Fault[], os: Os, gone: string[], budgets: Record<string, Budget>, output?: string): Judged {
	const seen = statuses(output ?? "");
	const values = measured(output ?? "");
	const rows: Row[] = faults.map((f) => {
		const ran = f.tests.map((t) => locate(t)).map((t) => seen.get(`${t.binary} ${t.name}`));
		const status: Row["status"] = f.tests.some((t) => gone.includes(t))
			? "missing"
			: !(f.os ?? ["macos", "linux"]).includes(os)
				? "skipped"
				: output === undefined
					? "planned"
					: ran.every((r) => r?.ok)
						? "pass"
						: "fail";
		return { id: f.id, fault: f.fault, tests: f.tests, status, seconds: Math.round(ran.reduce((a, r) => a + (r?.seconds ?? 0), 0) * 10) / 10 };
	});
	const checked = faults
		.filter((f) => output !== undefined && rows.some((r) => r.id === f.id && (r.status === "pass" || r.status === "fail")))
		.flatMap((f) => f.budgets ?? [])
		.filter((id) => budgets[id])
		.map((id) => {
			const value = values.get(id) ?? null;
			return { id, value, ...budgets[id]!, ok: value !== null && value <= budgets[id]!.limit };
		});
	return { ok: rows.every((r) => r.status !== "fail" && r.status !== "missing") && checked.every((b) => b.ok), faults: rows, budgets: checked };
}

/** The environment of the tests: no mark of the Atlas tab or agent this runs in, and a throwaway hostd dir so that
 * nothing can fall back to the person's own. */
function testEnv(dir: string): Record<string, string> {
	const env: Record<string, string> = {};
	for (const [k, v] of Object.entries(process.env)) {
		if (v === undefined || k === "TZ" || k === "LC_ALL") continue;
		if (/^(ATLAS_(?!HEAVY_|TEST_)|OMP_|PI_)|^(AGENT|CLAUDECODE|OMPCODE|OPENCODE)$/.test(k)) continue;
		env[k] = v;
	}
	env.ATLAS_HOSTD_DIR = dir;
	return env;
}

async function cargo(tests: string[], env: Record<string, string>): Promise<string> {
	const filter = tests
		.map((t) => locate(t))
		.map((t) => `(binary_id(=${t.binary}) & test(=${t.name}))`)
		.join(" | ");
	const cmd = `cargo nextest run -p atlas-cli -p atlas-host --lib --test hostd --locked --no-fail-fast --run-ignored all --color never --status-level all --success-output immediate -E '${filter}'`;
	const argv = argvOf({ id: "hostd-faults", cmd, heavy: true }, Bun.which("bash") ?? "bash", process.env, Bun.which("atlas"));
	const p = Bun.spawn(argv, { env, stdout: "pipe", stderr: "pipe" });
	// Everything goes to stderr as it comes, so that stdout holds only the report.
	const read = async (stream: ReadableStream<Uint8Array>) => {
		let all = "";
		const text = new TextDecoder();
		for await (const chunk of stream) {
			process.stderr.write(chunk);
			all += text.decode(chunk, { stream: true });
		}
		return all;
	};
	const [out, err] = await Promise.all([read(p.stdout), read(p.stderr)]);
	await p.exited;
	return `${out}\n${err}`;
}

async function main(args: string[]): Promise<number> {
	const unknown = args.filter((a) => !["--short", "--long", "--json", "--dry-run"].includes(a));
	if (unknown.length) {
		console.error(`unknown argument ${unknown[0]}; usage: bun run hostd:faults [--short|--long] [--json] [--dry-run]`);
		return 1;
	}
	const root = join(import.meta.dir, "..");
	const mode = args.includes("--long") ? "long" : "short";
	const os: Os = process.platform === "darwin" ? "macos" : process.platform === "win32" ? "windows" : "linux";
	const faults = FAULTS.filter((f) => mode === "long" || !f.long);
	const budgets = (JSON.parse(readFileSync(join(import.meta.dir, "hostd-budgets.json"), "utf8"))[os] ?? {}) as Record<string, Budget>;
	const gone = missing(faults, root);
	let output: string | undefined;
	// The hostd tests are Unix only: on Windows every fault reports `skipped`.
	if (!args.includes("--dry-run") && os !== "windows") {
		const runnable = faults.filter((f) => (f.os ?? ["macos", "linux"]).includes(os));
		const tests = runnable.flatMap((f) => f.tests).filter((t) => !gone.includes(t));
		const short = runnable.filter((f) => !f.long);
		// A budget test measures the machine as much as hostd: it runs with nothing beside it, every time REPEATS times.
		const alone = short.filter((f) => f.budgets).flatMap((f) => f.tests).filter((t) => !gone.includes(t));
		const repeated = short.filter((f) => !f.budgets).flatMap((f) => f.tests).filter((t) => !gone.includes(t));
		const dir = mkdtempSync("/tmp/hfaults-");
		try {
			const env = testEnv(dir);
			let all = await cargo(tests.filter((t) => !alone.includes(t)), env);
			// A failure in any repeat stays a failure: the worst status of each test is kept.
			const again = async (which: string[]) => {
				const out = await cargo(which, env);
				const failed = [...statuses(out)].filter(([, s]) => !s.ok).map(([id]) => `FAIL [ 0s] ${id}`);
				const budgets = out.split("\n").filter((l) => /^\s*BUDGET /.test(l));
				all += `\n${budgets.join("\n")}\n${failed.join("\n")}`;
				return out;
			};
			if (alone.length) all += `\n${await cargo(alone, env)}`;
			for (let i = 1; alone.length && i < REPEATS; i++) await again(alone);
			for (let i = 1; mode === "long" && i < REPEATS; i++) await again(repeated);
			output = all;
		} finally {
			rmSync(dir, { recursive: true, force: true });
		}
	}
	const result = judge(faults, os, gone, budgets, output);
	if (args.includes("--json")) console.log(JSON.stringify({ mode, os, ...result, missing: gone }, null, 2));
	else {
		for (const r of result.faults) console.log(`${r.status.padEnd(7)} ${r.id.padEnd(18)} ${r.fault}${r.seconds ? ` (${r.seconds}s of tests)` : ""}`);
		for (const b of result.budgets) console.log(`${b.ok ? "pass" : "FAIL"}    budget ${b.id}: ${b.value ?? "not reported"} ${b.unit}, limit ${b.limit}, last good ${b.last_good}`);
		for (const t of gone) console.log(`missing test ${t} (${locate(t).file}): fix FAULTS in scripts/hostd-faults.ts`);
		if (!result.ok) console.log("hostd:faults failed");
	}
	return result.ok ? 0 : 1;
}

if (import.meta.main) process.exit(await main(process.argv.slice(2)));
