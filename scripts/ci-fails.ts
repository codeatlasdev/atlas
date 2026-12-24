// bun run ci:fails [<run id> | --branch <b> | --pr <n>] [--json]
// What is red in a CI run, without reading logs by hand: the newest ci.yml run of the current branch (or the one named),
// its head and state, what is still pending, and from the logs of the failed jobs each failing test, compile error,
// panic and bundle-budget line once, with the command that reruns just those tests. Works while the run is going.
// Exit 0: nothing failed (yet); 1: something did; 2: usage, or a run or log that could not be read.
import { AGGREGATE, failed, listJobs } from "./ci-lost-runner";
import { ghCommand, ghOut, run } from "./gh";

export interface Failure {
	kind: "nextest" | "bun" | "cargo test" | "compile" | "panic" | "bundle" | "types" | "format";
	name: string;
	/** The nextest binary id or the test file. */
	file?: string;
}

/** A raw job log without BOM, CR, timestamps and terminal colours. */
export const clean = (log: string): string[] =>
	log
		.replace(/\x1b\[[0-9;]*[A-Za-z]/g, "")
		.replaceAll("\ufeff", "")
		.split(/\r?\n/)
		.map((l) => l.replace(/^\d{4}-\d\d-\d\dT[\d:.]+Z /, ""));

export function parseLog(log: string): Failure[] {
	const lines = clean(log);
	const out = new Map<string, Failure>();
	const add = (f: Failure) => {
		const key = `${f.kind}\0${f.name}`;
		// bun repeats every failure in its closing summary, outside the file's group: the first one knows the file.
		const seen = out.get(key) ?? [...out.values()].find((x) => x.kind === f.kind && x.name === f.name && !f.file);
		if (!seen) out.set(f.file && f.kind === "bun" ? `${key}\0${f.file}` : key, f);
	};
	let file: string | undefined;
	for (const [i, line] of lines.entries()) {
		let m: RegExpExecArray | null;
		if ((m = /^##\[group\](.+\.(?:test|spec)\.[cm]?[jt]sx?):$/.exec(line))) file = m[1]!.replaceAll("\\", "/");
		else if (line === "##[endgroup]") file = undefined;
		else if ((m = /^\s*(?:TRY \d+ )?(?:FAIL|TIMEOUT|SIG[A-Z]+|ABORT)\s+\[\s*[\d.]+s\]\s+(?:\(\s*\d+\/\d+\)\s+)?(\S+)\s+(\S+)\s*$/.exec(line)))
			add({ kind: "nextest", name: m[2]!, file: m[1]! });
		else if ((m = /^\(fail\) (.+?)(?: \[[\d.]+m?s\])?$/.exec(line))) add({ kind: "bun", name: m[1]!, ...(file ? { file } : {}) });
		else if (line === "# Unhandled error between tests" && file) add({ kind: "bun", name: "(the whole file failed)", file });
		else if ((m = /^test (\S+ - .+) \.\.\. FAILED$/.exec(line))) add({ kind: "cargo test", name: m[1]! });
		else if (/^\s*error\[[\w:-]+\]/.test(line)) {
			const at = lines.slice(i + 1, i + 6).find((l) => /^\s*--> /.test(l));
			add({ kind: "compile", name: `${line.trim()}${at ? ` ${at.trim()}` : ""}` });
		} else if ((m = /panicked at (.+)$/.exec(line))) add({ kind: "panic", name: `${m[1]} ${(lines[i + 1] ?? "").trim()}`.trim() });
		else if (/^bundle budget: /.test(line)) add({ kind: "bundle", name: line });
		// svelte-check: the place on one line, the error on the next.
		else if ((m = /^Error: (.+)$/.exec(line))) {
			const at = /^(?:.*\/)?((?:apps|site)\/\S+?):(\d+:\d+)$/.exec(lines[i - 1] ?? "");
			if (at) add({ kind: "types", name: `${at[2]} ${m[1]}`, file: at[1]! });
		} else if (/^\d+ files? needs? formatting\. Run bun fmt/.test(line)) {
			// The names come first, one per line, back to the command (a file that does not parse prints its error between).
			const from = lines.findLastIndex((l, at) => at < i && l.startsWith("$ "));
			for (const name of lines.slice(from + 1, i)) if (/^src\/\S+\.\w+$/.test(name)) add({ kind: "format", name });
		}
	}
	return [...out.values()];
}

/** The last lines of what the failed step printed: the job's own cleanup comes after them and says nothing. */
export function endOf(log: string): string[] {
	const lines = clean(log).filter((l) => l.trim());
	const cleanup = lines.indexOf("Post job cleanup.");
	return lines.slice(0, cleanup < 0 ? undefined : cleanup).slice(-15);
}

export function reruns(failures: Failure[]): string[] {
	const out: string[] = [];
	const rust = failures.filter((f) => f.kind === "nextest");
	if (rust.length) {
		const packages = [...new Set(rust.map((f) => `-p ${f.file!.split("::")[0]}`))];
		const tests = [...new Set(rust.map((f) => `test(=${f.name})`))];
		out.push(`atlas run --heavy -- cargo nextest run ${packages.join(" ")} -E '${tests.join(" + ")}'`);
	}
	if (failures.some((f) => f.kind === "cargo test")) out.push("atlas run --heavy -- cargo test --workspace --locked --doc");
	const files = [...new Set(failures.filter((f) => f.kind === "bun" && f.file).map((f) => f.file!))];
	// The desktop suite runs from apps/desktop with its own flags; its files are under src/.
	const desktop = files.filter((f) => f.startsWith("src/"));
	const other = files.filter((f) => !f.startsWith("src/"));
	if (other.length) out.push(`bun test ${other.map((f) => `./${f}`).join(" ")}`);
	if (desktop.length) out.push(`cd apps/desktop && bun run test ${desktop.join(" ")}`);
	if (failures.some((f) => f.kind === "types")) out.push("cd apps/desktop && bunx svelte-check --tsconfig ./tsconfig.json --threshold error");
	const format = [...new Set(failures.filter((f) => f.kind === "format").map((f) => f.name))];
	if (format.length) out.push(`cd apps/desktop && bun fmt ${format.join(" ")}`);
	return out;
}

interface Run {
	id: number;
	attempt: number;
	sha: string;
	status: string;
	conclusion: string | null;
	url: string;
	title: string;
}

export async function jobLog(repo: string, id: number): Promise<string> {
	const path = `repos/${repo}/actions/jobs/${id}/logs`;
	// gh refuses (saying so on stderr, with nothing on stdout) to print a log with colours to a pipe without this flag;
	// a gh too old to know the flag prints it anyway.
	let r = await run([...ghCommand(), "api", "--allow-escape-sequences", path]);
	if (r.code !== 0 && /unknown flag/i.test(r.err)) r = await run([...ghCommand(), "api", path]);
	if (r.code !== 0 || !r.out) throw new Error(r.err || "gh printed nothing");
	return r.out;
}

async function main(args: string[]): Promise<number> {
	const json = args.includes("--json");
	const opt = (name: string) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
	const id = args.find((a) => /^\d+$/.test(a) && args[args.indexOf(a) - 1] !== "--pr" && args[args.indexOf(a) - 1] !== "--branch");
	const repo = await ghOut("repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner");
	const fields = "{id, attempt: .run_attempt, sha: .head_sha, status, conclusion, url: .html_url, title: .display_title}";
	let query: string;
	if (id) query = `repos/${repo}/actions/runs/${id}`;
	else {
		const pr = opt("--pr");
		const filter = pr
			? `head_sha=${await ghOut("pr", "view", pr, "--json", "headRefOid", "-q", ".headRefOid")}`
			: `branch=${encodeURIComponent(opt("--branch") ?? (await run(["git", "branch", "--show-current"])).out)}`;
		query = `repos/${repo}/actions/workflows/ci.yml/runs?${filter}&per_page=1`;
	}
	const raw = await ghOut("api", query, "--jq", id ? fields : `.workflow_runs[0] // empty | ${fields}`);
	if (!raw) {
		console.error("✗ no CI run found for that ref: `gh workflow run CI --ref <branch>` starts one");
		return 2;
	}
	const ciRun: Run = JSON.parse(raw);
	const jobs = (await listJobs(repo, ciRun.id, ciRun.attempt)).filter((j) => j.name !== AGGREGATE && !j.name.startsWith(`${AGGREGATE} (`));
	const pending = jobs.filter((j) => j.conclusion === null).map((j) => j.name);
	// A cancelled job that ran no step has no log to read.
	const red = jobs.filter((j) => failed(j.conclusion) || (j.conclusion === "cancelled" && j.steps > 0));
	const failures = new Map<string, Failure & { jobs: string[] }>();
	const read = await Promise.all(
		red.map(async (j) => {
			try {
				const log = await jobLog(repo, j.id);
				const found = parseLog(log);
				const lines = found.length ? [] : endOf(log);
				return { name: j.name, conclusion: j.conclusion, found, ...(lines.length ? { tail: lines } : {}) };
			} catch (e) {
				return { name: j.name, conclusion: j.conclusion, found: [] as Failure[], error: `could not read its log: ${(e as Error).message}` };
			}
		}),
	);
	for (const j of read) {
		for (const f of j.found) {
			const key = `${f.kind}\0${f.file ?? ""}\0${f.name}`;
			const seen = failures.get(key) ?? { ...f, jobs: [] };
			seen.jobs.push(j.name);
			failures.set(key, seen);
		}
	}
	const list = [...failures.values()];
	const rerun = reruns(list);
	const code = read.some((j) => "error" in j) ? 2 : red.length ? 1 : 0;
	const jobsOut = read.map(({ found: _, ...j }) => j);
	if (json) console.log(JSON.stringify({ run: ciRun, pending, jobs: jobsOut, failures: list, rerun }, null, 2));
	else {
		console.log(`${ciRun.title}: run ${ciRun.id} on ${ciRun.sha.slice(0, 8)}, ${ciRun.conclusion ?? ciRun.status} (${ciRun.url})`);
		if (pending.length) console.log(`still pending: ${pending.join(", ")}`);
		if (!red.length) console.log("no failed job");
		for (const f of list) console.log(`✗ [${f.kind}] ${f.file ? `${f.file} ` : ""}${f.name}  (${f.jobs.join(", ")})`);
		for (const j of jobsOut) {
			if ("error" in j) console.log(`✗ ${j.name}: ${j.error}`);
			if ("tail" in j) console.log(`✗ ${j.name}: nothing recognised, the end of its log:\n  ${j.tail!.join("\n  ")}`);
		}
		if (rerun.length) console.log(`rerun locally:\n  ${rerun.join("\n  ")}`);
	}
	return code;
}

if (import.meta.main) {
	try {
		process.exit(await main(process.argv.slice(2)));
	} catch (e) {
		console.error(`✗ ${(e as Error).message}`);
		process.exit(2);
	}
}
