// The macOS binaries of a release come from CircleCI when it has them and from GitHub's own Mac when it does not
// (docs/release.md). What must hold: only this repository's own push of exactly this commit is ever accepted (they get
// signed with the Developer ID), and nothing CircleCI does or fails to do stops a release.
import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ARCHIVE, JOB, NO_PIPELINE_MS, NOT_STARTED_MS, ours, verdict, type Job, type Pipeline } from "./circleci-mac";

const root = join(import.meta.dir, "..");
const SHA = "60dc5d0a48e6fe19e60d92594af391e5298b6397";
const HERE = "https://github.com/codeatlasdev/atlas";

/** The shape of GET /project/{slug}/pipeline, as CircleCI answered it for a public project on 2026-12-31. */
const pipeline = (over: Partial<Pipeline> & { origin?: string; sha?: string } = {}): Pipeline => ({
	id: "8d119ab1-333e-4a29-9355-2d254dc0a0df",
	errors: [],
	created_at: "2026-12-30T22:21:19.592Z",
	trigger: { type: "webhook" },
	vcs: { origin_repository_url: over.origin ?? HERE, target_repository_url: HERE, revision: over.sha ?? SHA },
	...over,
});
const job = (status: string, over: Partial<Job> = {}): Job => ({ name: JOB, status, job_number: 7, started_at: null, ...over });

describe("which pipeline may be signed", () => {
	test("only a push to this repository of exactly this commit", () => {
		expect(ours([pipeline()], SHA)).toHaveLength(1);
		expect(ours([pipeline({ sha: "f".repeat(40) })], SHA)).toEqual([]);
		// A pull request of a fork carries the fork's configuration under the same target.
		expect(ours([pipeline({ origin: "https://github.com/hkholic13/atlas" })], SHA)).toEqual([]);
		// Started by hand or through the API, it can carry a configuration that is not the commit's.
		for (const type of ["api", "explicit", "schedule"]) expect(ours([pipeline({ trigger: { type } })], SHA)).toEqual([]);
	});
});

describe("when to stop waiting", () => {
	const at = (jobs: Job[], waited = 0, pipelines = [pipeline()]) => verdict(pipelines, jobs, waited);

	test("a finished job is used, a rerun that worked too", () => {
		expect(at([job("success")])).toEqual({ state: "ready", job: 7 });
		expect(at([job("failed", { job_number: 6 }), job("success")])).toEqual({ state: "ready", job: 7 });
	});

	test("a running job is waited for as long as it runs", () => {
		expect(at([job("running")], NOT_STARTED_MS * 3).state).toBe("wait");
	});

	test("no push seen, or no machine: a while, then GitHub's Mac", () => {
		expect(at([], NO_PIPELINE_MS - 1, []).state).toBe("wait");
		expect(at([], NO_PIPELINE_MS + 1, []).state).toBe("none");
		expect(at([job("queued")], NOT_STARTED_MS - 1).state).toBe("wait");
		expect(at([job("queued")], NOT_STARTED_MS + 1).state).toBe("none");
	});

	test("a job waiting for its turn behind another one of the same commit is waited for", () => {
		const other = (status: string) => job(status, { name: "rust-macos", job_number: 5 });
		expect(at([job("not_running"), other("running")], NOT_STARTED_MS * 3).state).toBe("wait");
		// The machine takes a moment to start after the other job: the ten minutes count from there.
		const ended = Date.parse("2027-01-01T20:00:00Z");
		const after = (ms: number) => verdict([pipeline()], [job("not_running"), { ...other("success"), stopped_at: new Date(ended).toISOString() }], NOT_STARTED_MS * 3, JOB, 0, ended + ms).state;
		expect(after(60_000)).toBe("wait");
		expect(after(NOT_STARTED_MS + 1)).toBe("none");
	});

	test("a failed, cancelled or refused job, and a configuration it does not accept, are not waited for", () => {
		for (const s of ["failed", "canceled", "unauthorized", "infrastructure_fail", "timedout", "terminated-unknown"]) expect(at([job(s)]).state, s).toBe(s === "failed" ? "failed" : "none");
		expect(at([], 0, [pipeline({ errors: [{ message: "xcode 1 is not available" }] })])).toEqual({ state: "none", why: "its configuration was refused: xcode 1 is not available" });
	});

	test("a test job that failed is an answer; one that lost its machine is not", () => {
		const of = (status: string) => verdict([pipeline()], [job(status, { name: "rust-macos" })], 0, "rust-macos");
		expect(of("failed")).toEqual({ state: "failed", job: 7 });
		expect(of("success")).toEqual({ state: "ready", job: 7 });
		for (const s of ["canceled", "unauthorized", "infrastructure_fail", "timedout"]) expect(of(s).state, s).toBe("none");
	});

	test("without grace, a commit nobody asked about is given up at once, and one that was is waited for", () => {
		expect(verdict([pipeline()], [], 0, "ios-rehearsal", 0).state).toBe("none");
		expect(verdict([pipeline()], [job("queued", { name: "ios-rehearsal" })], 0, "ios-rehearsal", 0).state).toBe("wait");
	});

	test("another job of the pipeline says nothing", () => {
		expect(at([job("success", { name: "lint" })], NO_PIPELINE_MS + 1).state).toBe("none");
	});
});

describe("the command release.yml runs", () => {
	const servers: ReturnType<typeof Bun.serve>[] = [];
	afterAll(() => servers.forEach((s) => void s.stop(true)));

	function circle(pipelines: Pipeline[], jobs: Job[]) {
		const server: ReturnType<typeof Bun.serve> = Bun.serve({
			port: 0,
			fetch(req): Response {
				const path = new URL(req.url).pathname;
				if (path === "/project/gh/codeatlasdev/atlas/pipeline") return Response.json({ items: pipelines, next_page_token: null });
				if (/^\/pipeline\/[^/]+\/workflow$/.test(path)) return Response.json({ items: [{ id: "w1", status: "x" }] });
				if (path === "/workflow/w1/job") return Response.json({ items: jobs });
				if (path === "/project/gh/codeatlasdev/atlas/7/artifacts") return Response.json({ items: [{ path: `out/${ARCHIVE}`, url: `${server.url}file` }] });
				if (path === "/file") return new Response("the binaries");
				return new Response("{}", { status: 404 });
			},
		});
		servers.push(server);
		return server.url.href.replace(/\/$/, "");
	}
	async function run(api: string) {
		const out = mkdtempSync(join(tmpdir(), "circleci-"));
		const p = Bun.spawn([process.execPath, join(root, "scripts/circleci-mac.ts"), SHA, "--out", out, "--minutes", "0", "--json"], { env: { ...process.env, CIRCLECI_API: api }, stdout: "pipe", stderr: "ignore" });
		const [text, code] = await Promise.all([new Response(p.stdout).text(), p.exited]);
		return { code, said: JSON.parse(text), file: join(out, ARCHIVE) };
	}

	test("downloads the archive of the job that worked", async () => {
		const r = await run(circle([pipeline()], [job("success")]));
		expect(r.code).toBe(0);
		expect(readFileSync(r.file, "utf8")).toBe("the binaries");
	});

	test.each<[string, () => string]>([
		["the project is not set up there", () => circle([], []).replace(/$/, "/none")],
		["a fork's pipeline of the same commit", () => circle([pipeline({ origin: "https://github.com/mallory/atlas" })], [job("success")])],
		["the job failed", () => circle([pipeline()], [job("failed")])],
		["nobody answers", () => "http://127.0.0.1:9"],
	])("%s: exit 3 with a reason, and nothing downloaded", async (_case, api) => {
		const r = await run(api());
		expect(r.code).toBe(3);
		expect(r.said).toMatchObject({ ready: false, why: expect.stringMatching(/\w/) });
		expect(existsSync(r.file)).toBe(false);
	});
});

describe("the step that decides where a macOS job runs", () => {
	const servers: ReturnType<typeof Bun.serve>[] = [];
	afterAll(() => servers.forEach((s) => void s.stop(true)));

	async function answer(jobs: Job[]) {
		const server = Bun.serve({
			port: 0,
			fetch(req): Response {
				const path = new URL(req.url).pathname;
				if (path.endsWith("/pipeline")) return Response.json({ items: [pipeline()], next_page_token: null });
				if (path.endsWith("/workflow")) return Response.json({ items: [{ id: "w1", status: "x" }] });
				return Response.json({ items: jobs });
			},
		});
		servers.push(server);
		const output = join(mkdtempSync(join(tmpdir(), "circleci-")), "output");
		const p = Bun.spawn(["bash", join(root, "scripts/circleci-answer.sh"), "rust-macos", SHA, "0"], {
			env: { ...process.env, CIRCLECI_API: server.url.href.replace(/\/$/, ""), GITHUB_OUTPUT: output },
			stdout: "pipe",
			stderr: "ignore",
		});
		const [text, code] = await Promise.all([new Response(p.stdout).text(), p.exited]);
		return { code, text, output: readFileSync(output, "utf8").trim() };
	}

	test.each<[string, string, number, string]>([
		["success", "passed", 0, "::notice"],
		["failed", "failed", 1, "::error"],
		["infrastructure_fail", "none", 0, "GitHub's Mac"],
	])("a job that ended %s: %s", async (status, said, code, text) => {
		const r = await answer([job(status, { name: "rust-macos" })]);
		expect({ code: r.code, output: r.output }).toEqual({ code, output: `answer=${said}` });
		expect(r.text).toContain(text);
	});
});

describe("both sides agree", () => {
	const circleci = Bun.YAML.parse(readFileSync(join(root, ".circleci/config.yml"), "utf8")) as any;
	const release = Bun.YAML.parse(readFileSync(join(root, ".github/workflows/release.yml"), "utf8")) as any;

	const filters = (name: string) => (Object.values(circleci.workflows) as any[]).flatMap((w) => w.jobs).find((j) => j[name])[name].filters;
	const hits = (only: string | string[], name: string) => [only].flat().some((r) => new RegExp(`^(?:${r.slice(1, -1)})$`).test(name));
	const ci = Bun.YAML.parse(readFileSync(join(root, ".github/workflows/ci.yml"), "utf8")) as any;
	const mobile = Bun.YAML.parse(readFileSync(join(root, ".github/workflows/mobile-release.yml"), "utf8")) as any;

	test("the Rust tests, the gallery and the iOS build run only on request (CI is off: no release reads them)", () => {
		for (const [name, branch, candidate] of [
			["rust-macos", "ci/mac-tests-x", false],
			["ui-gallery", "ci/mac-gallery-x", false],
			["ios-rehearsal", "ci/mac-ios-x", false],
		] as const) {
			const { tags, branches } = filters(name);
			expect(tags, name).toBeUndefined();
			expect(hits(branches.only, branch), name).toBe(true);
			expect(hits(branches.only, `release-candidate/${SHA}`), name).toBe(candidate);
			for (const b of ["main", "feat/x", "ci/mac-build"]) expect(hits(branches.only, b), `${name} ${b}`).toBe(false);
		}
	});

	test("GitHub's Mac runs exactly when CircleCI has no answer, and asks for a job that exists there", () => {
		for (const [jobs, mac, there] of [
			[ci.jobs, "rust-macos", "rust-macos"],
			[ci.jobs, "ui-gallery", "ui-gallery"],
			[mobile.jobs, "rehearsal-ios", "ios-rehearsal"],
		] as const) {
			const ask = `${mac}-circleci`;
			expect([jobs[mac].needs].flat()).toContain(ask);
			expect(jobs[mac].if).toContain("!cancelled()");
			expect(jobs[mac].if).toContain(`!contains(fromJSON('["passed", "failed"]'), needs.${ask}.outputs.answer)`);
			expect(jobs[ask].steps.at(-1).run).toContain(`scripts/circleci-answer.sh ${there} `);
			expect(circleci.jobs[there]).toBeDefined();
		}
	});

	test("a gallery GitHub had no Mac for does not fail CI, and says so; a finding, and any other cancelled job, does", () => {
		const script = ci.jobs.ci.steps.find((s: { name: string }) => s.name === "Every job passed").run;
		const verdict = (results: Record<string, string>) => {
			const needs = Object.fromEntries(Object.entries({ plan: "success", "ui-gallery": "success", "rust-macos": "skipped", ...results }).map(([k, result]) => [k, { result }]));
			const r = Bun.spawnSync(["bash", "-eo", "pipefail", "-c", script], { env: { ...process.env, NEEDS: JSON.stringify(needs) } });
			return [r.exitCode === 0, r.stdout.toString().includes("::warning")];
		};
		expect(verdict({})).toEqual([true, false]);
		expect(verdict({ "ui-gallery": "cancelled" })).toEqual([true, true]);
		expect(verdict({ "ui-gallery": "failure" })[0]).toBe(false);
		expect(verdict({ "rust-macos": "cancelled" })[0]).toBe(false);
		expect(verdict({ "ui-gallery": "cancelled", "rust-macos": "failure" })[0]).toBe(false);
	});

	test("both Macs run the same Rust commands with the same requirements", () => {
		const script = readFileSync(join(root, "scripts/mac-ci.sh"), "utf8");
		const gate = readFileSync(join(root, ".github/actions/rust-gate/action.yml"), "utf8");
		for (const c of gate.match(/cargo (clippy|nextest run|test) .*/g)!.filter((l) => !l.includes("--no-run"))) expect(script).toContain(c.replace(/ --partition .*/, ""));
		for (const name of Object.keys(ci.jobs["rust-macos"].env)) expect(script, name).toContain(`${name}=1`);
		for (const lane of ["ui:check", "fastlane ios_rehearse"]) expect(script).toContain(lane);
	});

	test("CircleCI runs for a release, a candidate and a rehearsal, never for another push", () => {
		const { tags, branches } = filters(JOB);
		expect(hits(tags.only, "v1.5.0-alpha.34")).toBe(true);
		expect(hits(tags.only, "mobile-v1.2.0")).toBe(false);
		for (const b of [`release-candidate/${SHA}`, "ci/mac-build"]) expect(hits(branches.only, b), b).toBe(true);
		for (const b of ["main", "release/1.5", "feat/x", "dependabot/cargo/ci/mac-build"]) expect(hits(branches.only, b), b).toBe(false);
	});

	test("the unsigned archive is never a release asset", () => {
		const files = String(release.jobs.publish.steps.find((s: any) => String(s.uses).startsWith("softprops/")).with.files).split("\n");
		for (const glob of files.filter(Boolean)) expect(new Bun.Glob(glob).match(`artifacts/macos-unsigned/${ARCHIVE}`), glob).toBe(false);
	});

	test("GitHub's Mac goes on whatever happened to the job that waits, and so does what comes after it", () => {
		expect(release.jobs["mac-binaries"]["continue-on-error"]).toBe(true);
		for (const j of ["build", "verify-macos"]) expect(release.jobs[j].if, j).toContain("!cancelled()");
	});

	test("the Apple secrets stay in the job that signs", () => {
		expect(readFileSync(join(root, "scripts/release-mac-build.sh"), "utf8") + JSON.stringify(circleci)).not.toMatch(/APPLE_|MACOS_CERT|SIGNING_IDENTITY/);
		for (const [name, j] of Object.entries<any>(release.jobs)) if (name !== "build") expect(JSON.stringify(j), name).not.toMatch(/secrets\.(APPLE|MACOS)_/);
	});
});
