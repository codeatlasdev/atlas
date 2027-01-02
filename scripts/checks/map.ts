// The one map from changed paths to checks. `bun run check` (every area), `bun run check:changed` (the areas a
// change touches) and CI's plan job (scripts/ci-plan.ts: one `area=true|false` output per area, which gates the jobs
// of .github/workflows/ci.yml) all read this file and nothing else. To add a check: add it to CHECKS under its area.
// To teach the planner a path: add a glob to the area it affects. A path no area claims stops `check:changed` with that
// instruction and runs EVERYTHING in CI (an unknown path never skips a check); scripts/checks/map.test.ts fails when
// a file of the repo is unclaimed, and when CI and this file disagree.

// What the Rust build and its tests read. Of the page only the files a Rust source names: a fixture it writes or compares,
// a page it looks at. plan.test.ts fails when a crate names a path of the page that this misses.
const RUST = [
	"crates/**",
	// The published atlas.yaml schema: a Rust test keeps it equal to the build's.
	"site/public/schema/**",
	"Cargo.toml",
	"Cargo.lock",
	"rust-toolchain.toml",
	"deny.toml",
	".cargo/**",
	".config/nextest.toml",
	"apps/desktop/src/**/__fixtures__/**",
	"apps/desktop/src/lib/native/hit.contract.json",
	"apps/desktop/src/lib/term-line-edit.json", // the line-editing keys: the terminal's Rust and page sides read one table
	"apps/desktop/src/lib/themes/atlas.json",
	"apps/desktop/src/routes/shots/**",
	"skills/**", // the CLI embeds them
	"scripts/term-parser-gate.ts",
	"scripts/term-parser-judge.ts",
	"scripts/term-corpus-gen.ts",
	"scripts/term-agent-gen.ts",
	"scripts/term-agent-judge.ts",
	"docs/perf/terminal-linux-baseline.json",
	"atlas.yaml", // crates/atlas-config/src/tests.rs validates the repo's own config (include_str!)
	"testdata/crew/**", // the crew contract fixtures: atlas-host and atlas-desktop write and compare them
];

// Bun and the root packages: every check written in TypeScript runs on them, no Rust does.
const BUN = ["bun.lock", ".bun-version"];

/** Area -> globs of the files that can affect it (matched against forward-slash paths relative to the repo root). */
export const AREAS: Record<string, string[]> = {
	rust: RUST,
	// The built Linux app, opened: the shell embeds the frontend build, so any file of the page changes it.
	app: [
		...RUST,
		"apps/desktop/**",
		"scripts/linux-launch-check.ts",
		"scripts/first-run-check.ts",
		"scripts/lib/headless.ts",
		"scripts/linux-startup-bench.ts",
		"scripts/linux-idle-gate.ts",
		"scripts/linux-idle-bench.ts",
		"scripts/desktop-menu-sweep.ts",
		"docs/perf/linux-startup.json",
	],
	// The built-in agent list (crates/atlas-core/data/agents.json) is imported by the desktop frontend and generated into
	// Atlas Mobile's Dart; the scripts area runs the staleness test of that copy.
	// The crew contract fixtures (testdata/crew/, written by the Rust tests) are read by the desktop and the mobile tests.
	// .taurignore names the files `tauri dev` does not watch.
	desktop: [...BUN, "apps/desktop/**", ".taurignore", "crates/atlas-core/data/agents.json", "testdata/crew/**", "i18n/messages/**"],
	// Catalogs, locks, the writing lint and the hardcoded-text ratchets (scripts/i18n). Offline and bun only. Any user-facing
	// source can add a hardcoded string, and the catalogs are read by the desktop, the site and the Rust crates.
	i18n: [
		...BUN,
		"i18n/**",
		"scripts/i18n/**",
		"apps/desktop/**",
		"site/{src,project.inlang}/**",
		"site/paraglide.options.mjs",
		"apps/mobile/lib/**", // the phone's hardcoded-text ratchet (scripts/i18n/hardcoded/dart.ts)
		"docs/**",
		"skills/**",
		"README.md",
		"CHANGELOG.md",
		"changes/**",
		"crates/{atlas-cli,atlas-config,atlas-deploy,atlas-tui,atlas-desktop,atlas-host}/src/**",
		"crates/atlas-core/src/lang.rs",
		"crates/atlas-desktop/Info.plist",
	],
	skills: ["skills/**", "scripts/check-skills.ts"],
	// The repo's own scripts, release helpers and everything their tests read.
	scripts: [
		"scripts/**",
		...BUN,
		"package.json", // names the scripts
		".ncurc.json",
		".gitignore",
		".gitattributes",
		"data/yanked.json",
		"crates/atlas-host/data/agui/**", // scripts/agui validates hostd's AG-UI streams against the pinned schema
		"testdata/agui/**",
		".claude/**", // agent guard wiring, read by scripts/agent-guard*.test.ts; .claude/skills is checked by agents-md.test.ts
		"AGENTS.md", // scripts/agents-md.test.ts bounds it and checks the skills and paths it names
		".agents/**",
		".codex/**",
		".omp/**",
		"CHANGELOG.md",
		"changes/**", // one note per change, with the Crew's Try lines
		"i18n/messages/crew_news/**", // scripts/crew-news.test.ts keeps the Crew headlines' catalog equal to the notes
		"testdata/**",
		"packaging/**",
		".github/workflows/**",
		".circleci/**", // scripts/circleci-mac.test.ts holds it to release.yml
		".github/actions/**",
		".github/labels.yml",
		".github/release.yml",
		".github/release-contributors.json",
		"site/public/install.{sh,ps1}",
		"crates/atlas-desktop/tauri*.json",
		"crates/atlas-desktop/src/main.rs",
		"crates/atlas-cli/src/commands/{link,desktop_agent}.rs",
		"apps/desktop/src/lib/debug/selectionBench.ts",
		// Also imported by scripts, so type checked with them.
		"apps/desktop/src/lib/debug/{flickerSweep,gestureProbe}.ts",
		"apps/desktop/src/lib/shell/{trace,traceAim,traceSuite}.ts",
		"studio/**", // the film studio: no Rust reads it, and some of its files are imported by scripts
		"crates/atlas-cli/src/commands/setup/atlas_hook.ts",
		"crates/atlas-core/data/agents.json",
	],
	mobile: ["apps/mobile/**", "testdata/crew/**", "scripts/mobile-check.ts", "scripts/lib/proc.ts", "scripts/toolchain-drift.ts", "crates/atlas-core/data/agents.json", "i18n/surfaces.json", "i18n/messages/mobile*/**", "i18n/messages/common*/**", "scripts/i18n/generate.ts", "scripts/i18n/emit/arb.ts"],
	relay: ["services/push-relay/**", "scripts/push-relay-check.ts", "scripts/lib/proc.ts"],
	// docs/ is rendered by the site; the phone app links into its sections (site/scripts/check-app-links.ts).
	site: [...BUN, "site/**", "docs/**", "apps/mobile/lib/**"],
	// The Windows installer has its own job (PowerShell 5.1 and 7).
	installer: ["site/public/install.ps1", "scripts/install-ps1.test.ts"],
	workflows: [".github/workflows/**", ".circleci/**", ".github/actions/**", ".github/zizmor.yml", ".github/dependabot.yml", "scripts/lint-workflows.ts", "scripts/lib/proc.ts"],
	// jscpd's own config; the source files it reads are in OVERLAY.
	dup: [".jscpd.json"],
	// The structural rules and length limits (scripts/rules); the source files they read are in OVERLAY.
	rules: ["sgconfig.yml", "scripts/rules/**"],
};

/** Globs that turn an area on without making a path known: a source file under an unknown directory still runs
 * everything, not just the duplication check. */
export const OVERLAY: Record<string, string[]> = {
	dup: ["**/*.{rs,ts,js,svelte,astro,dart}", "**/Cargo.toml"],
	rules: ["**/*.{rs,ts,js,mjs,svelte,dart,sh}"],
};

/** Paths that affect no check (docs and metadata). Only consulted for a path no area claims. */
export const IGNORE: string[] = [
	"*.md",
	"LICENSE*",
	"NOTICE",
	"CITATION.cff",
	".editorconfig",
	".github/CODEOWNERS",
	".github/ISSUE_TEMPLATE/**",
	".github/pull_request_template.md",
	"assets/**",
	"demo/**", // the project the README's recording shows
];

/** In CI only: a change to these reruns every job (the job definitions themselves changed). Locally they are just
 * their own area (workflows): linting them is what an edit loop needs. */
export const CI_RUNS_ALL: string[] = [".github/workflows/**", ".github/actions/**"];

/** Files that are not under `crates/<name>/` but rebuild or retest one crate: glob -> crate. */
export const EMBEDS: [string, string][] = [
	["apps/desktop/**", "atlas-desktop"],
	["skills/**", "atlas-skills"],
	["atlas.yaml", "atlas-config"],
	// The crew fixtures are written and compared by atlas-host's tests (and atlas-desktop's, which depends on it).
	["testdata/crew/**", "atlas-host"],
];

export interface Check {
	/** Short name, unique. */
	id: string;
	/** The area whose files make it run. */
	area: string;
	/** The command, run by `bash -c` at the repo root. `{cargo}` is `--workspace`, or `-p a -p b` for the crates a
	 * change touches and their dependents; `{cargo-lib}` is the same limited to packages with a library target (the
	 * only ones with doctests: `cargo test -p <bin-only crate> --doc` is an error), and a command whose `{cargo-lib}`
	 * is empty is skipped. `{changed}` is `--changed` in check:changed, nothing in the gate. No `cmd`: CI runs it, a dev machine cannot (`why` says why). */
	cmd?: string;
	/** check:changed, a change confined to some files: run this in place of `cmd`; `{files}` is the area's changed files. */
	changed?: string;
	/** check:changed only: run it just when one of these globs matches a changed file (`check` always runs it). */
	only?: string[];
	/** The ci.yml jobs that run it. */
	ci: string[];
	/** What CI's job text contains when that differs from `cmd` (a different working directory, an action input). */
	ciRun?: string;
	why?: string;
	/** Builds or runs a big suite: on a dev machine the runner queues it behind the machine-wide heavy queue
	 * (`atlas run --heavy`), so checks of several worktrees or agents never pile into one machine at once. Heavy checks
	 * run one after another in map order; the others run one after another beside them. */
	heavy?: boolean;
	/** Its result can change with the tree unchanged (it reads the network): `--resume` never skips it. */
	volatile?: boolean;
	/** Writes generated files into the source tree (heavy) or scans it (light): the runner starts a heavy one only after
	 * the light scanners are done, so a scan never reads a half-written file. */
	tree?: boolean;
}

/** Every check, in the order `check` runs them. */
export const CHECKS: Check[] = [
	{ id: "fmt", area: "rust", cmd: "cargo fmt --all -- --check", ci: ["gate"] },
	{ id: "lockfile", area: "rust", cmd: "cargo metadata --locked --format-version 1 > /dev/null", only: ["**/Cargo.toml", "Cargo.lock"], ci: ["gate"] },
	{ id: "changelog", area: "scripts", cmd: "bun scripts/changelog-lint.ts", ci: ["gate"] },
	{
		id: "clippy",
		area: "rust",
		cmd: "cargo clippy {cargo} --all-targets --locked -- -D warnings",
		ci: ["rust-macos", "rust-linux", "rust-windows"],
		heavy: true,
	},
	{
		id: "nextest",
		area: "rust",
		cmd: "cargo nextest run {cargo} --locked --no-fail-fast",
		changed: "bun scripts/changed-tests.ts rust {files}",
		ci: ["rust-macos", "rust-linux", "rust-windows"],
		heavy: true,
	},
	{ id: "doctests", area: "rust", cmd: "cargo test {cargo-lib} --locked --doc --no-fail-fast", ci: ["rust-macos", "rust-linux", "rust-windows"], heavy: true },
	{
		// The named fault tests of hostd and its budgets (#1571). CI runs the same tests in nextest; the budgets and the
		// long list run every night (.github/workflows/hostd-faults.yml).
		id: "hostd-faults",
		area: "rust",
		cmd: "bun run hostd:faults --short",
		// Only what keeps terminals and turns alive through a crash or an update: any other hostd change runs its own tests.
		only: ["crates/atlas-host/src/{keeper,server,service,care}/**", "crates/atlas-host/src/{keeper,server,service,upgrade}.rs", "crates/atlas-cli/tests/hostd/**", "crates/atlas-cli/src/commands/hostd*"],
		ci: ["rust-macos", "rust-linux"],
		ciRun: "cargo nextest run --workspace --locked",
		heavy: true,
	},
	{
		id: "deny", volatile: true,
		area: "rust",
		cmd: "cargo deny check",
		only: ["**/Cargo.toml", "Cargo.lock", "deny.toml"],
		ci: ["deny"],
	},
	{
		id: "desktop-opens",
		area: "app",
		ci: ["desktop-linux"],
		ciRun: "scripts/linux-launch-check.ts",
		why: "opens the Linux build on a headless sway (WebKitGTK, Mesa llvmpipe); run scripts/linux-launch-check.ts on a Linux machine with sway",
	},
	{
		id: "desktop-first-run",
		area: "rust",
		ci: ["first-run-linux"],
		ciRun: "scripts/first-run-check.ts",
		why: "packages the Linux app with its CLI and opens it with an empty HOME until a terminal host answers it; needs a built AppImage and sway",
	},
	{
		id: "desktop-menu-sweep",
		area: "app",
		ci: ["desktop-linux"],
		ciRun: "scripts/desktop-menu-sweep.ts",
		why: "uses every menu and button of the built app in a real webview; needs a debug bundle: run `bun scripts/desktop-menu-sweep.ts --start` after building one",
	},
	{
		id: "desktop-startup-baseline",
		area: "app",
		ci: ["desktop-linux"],
		ciRun: "scripts/linux-startup-bench.ts",
		why: "starts the Linux build on a headless sway and gates start time, memory per process and idle CPU (docs/perf/linux-startup.json); run scripts/linux-startup-bench.ts on a Linux machine with sway",
	},
	{
		id: "desktop-idle-gate",
		area: "app",
		ci: ["desktop-linux"],
		ciRun: "scripts/linux-idle-gate.ts",
		why: "puts the Linux build in its idle states on a headless sway (llvmpipe) and fails over the CPU budgets of GATE_BUDGET in scripts/linux-idle-bench.ts; run scripts/linux-idle-gate.ts on a Linux machine with sway and wtype",
	},
	{
		id: "term-parser-gate",
		area: "rust",
		ci: ["rust-linux"],
		ciRun: "bun scripts/term-parser-gate.ts",
		why: "times Vt::feed on eight corpora and fails when a corpus's MB/s-over-calibration ratio falls under docs/perf/terminal-linux-baseline.json by more than its tolerance; run bun scripts/term-parser-gate.ts on x86-64 Linux (--absolute adds the MB/s floors, valid on the machine the baseline names)",
	},
	{
		id: "agui-client",
		area: "rust",
		ci: ["rust-linux"],
		ciRun: "test(the_official_)",
		why: "runs the official @ag-ui/client (pinned in scripts/agui) against a real hostd endpoint: the run, its interrupt, the answer, a watch and a reconnect; needs bun, run bun run agui:test",
	},
	{
		id: "root-tests-hooks",
		area: "rust",
		ci: ["rust-linux-root"],
		ciRun: 'sudo -E env "PATH=$PATH" cargo test -p atlas-host --lib --locked agents::hook_server -- --ignored',
		why: "needs root on Linux: connections of other users against the hook server (docs/contributing.md, Tests that need root)",
	},
	{
		id: "root-tests",
		area: "rust",
		ci: ["rust-linux-root"],
		ciRun: 'sudo -E env "PATH=$PATH" cargo test -p atlas-host --lib --locked crew::spawn -- --ignored',
		why: "needs root and useradd on a throwaway machine (docs/contributing.md, Tests that need root)",
	},
	{
		id: "arm64-build",
		area: "rust",
		ci: ["rust-linux-arm64"],
		ciRun: "cargo build --locked -p atlas-cli",
		why: "builds on a native Linux arm64 runner",
	},
	{ id: "skills", area: "skills", cmd: "bun scripts/check-skills.ts", ci: ["frontend"], ciRun: "scripts/check-skills.ts" },
	{ id: "workflows", area: "workflows", cmd: "bun scripts/lint-workflows.ts", ci: ["gate"], ciRun: "scripts/lint-workflows.ts" },
	{
		id: "desktop-format",
		area: "desktop",
		ci: ["gate"],
		ciRun: "bun run lint",
		why: "the frontend's format early in CI; a dev machine runs it inside desktop:check",
	},
	{
		id: "ci-map",
		area: "scripts",
		ci: ["gate"],
		ciRun: "bun test scripts/checks scripts/workflow-bun-pin.test.ts",
		why: "the gate runs the map's and the workflows' tests on every change; a dev machine runs them inside release:test",
	},
	{ id: "desktop", tree: true, area: "desktop", cmd: "bun run desktop:check", changed: "bun scripts/changed-tests.ts desktop {files}", ci: ["frontend"], heavy: true },
	{
		id: "ui-gallery",
		area: "desktop",
		ci: ["ui-gallery"],
		ciRun: "bun run ui:check",
		why: "every gallery scene in a headless browser (a pull request: the ones it reaches); a finding fails CI (macOS runners: WebKit, as the app; elsewhere it needs an installed Chrome)",
	},
	{
		id: "desktop-one-process",
		area: "desktop",
		ci: ["frontend-one-process"],
		ciRun: "bun run test:one-process-job",
		why: "the desktop suite (sorted, reversed, leak cases) runs as matrix jobs in CI; a dev machine runs them inside desktop:check (bun run test)",
	},
	{ id: "i18n", tree: true, area: "i18n", cmd: "bun run i18n:check", ci: ["gate"] },
	{ id: "mobile", tree: true, area: "mobile", cmd: "bun scripts/mobile-check.ts", ci: ["mobile"], ciRun: "scripts/mobile-check.ts", heavy: true },
	{ id: "relay", area: "relay", cmd: "bun scripts/push-relay-check.ts", ci: ["push-relay"], ciRun: "scripts/push-relay-check.ts" },
	{ id: "scripts", tree: true, area: "scripts", cmd: "bun run release:test", ci: ["scripts"], heavy: true },
	{ id: "scripts-types", tree: true, area: "scripts", cmd: "bun run typecheck:scripts", ci: ["gate"] },
	{ id: "dup", tree: true, area: "dup", cmd: "bun run dup", ci: ["duplication"] },
	{ id: "unused", tree: true, area: "dup", cmd: "bun scripts/unused.ts {changed}", ci: ["duplication"], ciRun: "bun scripts/unused.ts" },
	{ id: "rules", tree: true, area: "rules", cmd: "bun run rules", ci: ["gate"] },
	// Heavy so it shares site-build's lane: both install into site/.
	{ id: "site-check", tree: true, area: "site", cmd: "bun run site:check", ci: ["site"], ciRun: "bun run check", heavy: true },
	{ id: "site-build", volatile: true, tree: true, area: "site", cmd: "bun run site:build", ci: ["site"], ciRun: "bun run build", heavy: true },
	{
		id: "installer",
		area: "installer",
		ci: ["install-ps1"],
		ciRun: "bun test scripts/install-ps1.test.ts",
		why: "runs install.ps1 in Windows PowerShell 5.1 and PowerShell 7 on a Windows runner",
	},
];
