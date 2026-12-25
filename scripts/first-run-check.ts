#!/usr/bin/env bun
// A new person's first screen, from the file they download: an empty HOME, a PATH without `atlas`, the app opened, and
// a connected terminal host within --timeout. The release workflow runs it on every platform before publishing.
//
//   bun scripts/first-run-check.ts <artifact> [--version X.Y.Z] [--timeout S] [--out DIR] [--json]
//
// <artifact>: an .AppImage, the atlas-desktop(.exe) a package or installer put down, or (macOS) a .dmg, .app.tar.gz or
// .app. On Linux it runs on a private headless sway (scripts/lib/headless.ts). A macOS app opens a window, so it runs
// only on a CI runner (GITHUB_ACTIONS=true). Windows has no throwaway HOME (the app asks the OS for the profile), so
// there it must be a machine without Atlas data: the release runner.
//
// Passes when `atlas hostd --status`, asked of the CLI the app should be using, answers with that CLI's version (and
// --version) and at least one client besides the question itself: the app.
// Exit codes: 0 pass; 1 a check failed; 2 usage.

import { spawn, spawnSync } from "node:child_process";
import {
	chmodSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	realpathSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, delimiter, dirname, join, resolve } from "node:path";
import { down, prepare, session, up } from "./lib/headless";

const win = process.platform === "win32";
const exe = (name: string) => (win ? `${name}.exe` : name);

interface Options {
	artifact: string;
	version: string;
	timeout: number;
	out: string;
	json: boolean;
	/** Already on a display of our own (Linux). */
	inside: boolean;
}

export interface Report {
	ok: boolean;
	artifact: string;
	failure: { code: string; detail: string } | null;
	cli: string | null;
	version: string | null;
	seconds: number;
}

function usage(message: string): never {
	console.error(`${message}\nusage: first-run-check.ts <artifact> [--version X.Y.Z] [--timeout S] [--out DIR] [--json]`);
	process.exit(2);
}

function parse(argv: string[]): Options {
	const o: Options = { artifact: "", version: "", timeout: 90, out: "", json: false, inside: false };
	for (let i = 0; i < argv.length; i++) {
		const a = argv[i];
		if (a === "--json") o.json = true;
		else if (a === "--inside") o.inside = true;
		else if (a === "--version") o.version = argv[++i] ?? "";
		else if (a === "--timeout") o.timeout = Number(argv[++i]);
		else if (a === "--out") o.out = argv[++i] ?? "";
		else if (a.startsWith("--") || o.artifact) usage(`unexpected argument ${a}`);
		else o.artifact = resolve(a);
	}
	if (!o.artifact) usage("no artifact");
	if (!existsSync(o.artifact)) usage(`no such file: ${o.artifact}`);
	if (!(o.timeout > 0)) usage("--timeout takes seconds");
	// It ends the terminal host of the real profile: never on a person's machine.
	if (win && process.env.GITHUB_ACTIONS !== "true") usage("on Windows this runs only on a CI runner");
	return o;
}

function run(cmd: string, args: string[]) {
	const r = spawnSync(cmd, args, { encoding: "utf8" });
	if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")}: ${r.stderr || r.error?.message}`);
	return r.stdout;
}

/** The program to start, and how to put away what was unpacked to get it. */
function open(artifact: string, work: string): { program: string; close: () => void } {
	const mac = /\.(dmg|app|app\.tar\.gz)$/.test(artifact);
	if (!mac) {
		if (/\.AppImage$/.test(artifact)) chmodSync(artifact, 0o755);
		return { program: artifact, close: () => {} };
	}
	if (process.env.GITHUB_ACTIONS !== "true")
		usage("a macOS app would open a window on this screen: on a developer Mac use `bun run desktop:agent`");
	let app = artifact;
	let close = () => {};
	if (artifact.endsWith(".dmg")) {
		// Run it from the read-only image itself: what a person who does not drag it to Applications does.
		const mount = join(work, "dmg");
		mkdirSync(mount);
		run("hdiutil", ["attach", "-nobrowse", "-readonly", "-noverify", "-mountpoint", mount, artifact]);
		close = () => void spawnSync("hdiutil", ["detach", mount, "-force"]);
		app = join(mount, "Atlas.app");
	} else if (artifact.endsWith(".tar.gz")) {
		run("tar", ["-xzf", artifact, "-C", work]);
		app = join(work, "Atlas.app");
	}
	const name = run("/usr/libexec/PlistBuddy", ["-c", "Print :CFBundleExecutable", join(app, "Contents/Info.plist")]);
	return { program: join(app, "Contents/MacOS", name.trim()), close };
}

/** The environment of someone who never installed Atlas. */
function newPerson(home: string): NodeJS.ProcessEnv {
	const env: NodeJS.ProcessEnv = {};
	for (const [k, v] of Object.entries(process.env)) if (!k.startsWith("ATLAS_")) env[k] = v;
	if (win) {
		const key = Object.keys(env).find((k) => k.toLowerCase() === "path") ?? "Path";
		env[key] = (env[key] ?? "")
			.split(delimiter)
			.filter((d) => d && !existsSync(join(d, "atlas.exe")))
			.join(delimiter);
	} else {
		env.HOME = home;
		// A distro package's own /usr/bin/atlas is part of what is being tested.
		env.PATH = "/usr/bin:/bin:/usr/sbin:/sbin";
		for (const k of ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "ZDOTDIR"]) delete env[k];
	}
	env.ATLAS_HOSTD_DIR = join(home, ".atlas");
	env.ATLAS_ALLOW_HOME = "1";
	env.APPIMAGE_EXTRACT_AND_RUN = "1";
	return env;
}

/** The CLI the app should be using: the one it installed, else (a distro package, the Windows install) the one beside it. */
function expectedCli(artifact: string, program: string, home: string): string | null {
	const installed = join(home, ".atlas/bin", exe("atlas"));
	if (existsSync(installed)) return installed;
	// Resolved: Arch's /usr/sbin is a link to /usr/bin and comes first on PATH.
	const dir = dirname(realpathSync(program));
	const packaged = !/\.(AppImage|dmg|app|app\.tar\.gz)$/.test(artifact) && (win || dir === "/usr/bin");
	const beside = join(dir, exe("atlas"));
	return packaged && existsSync(beside) ? beside : null;
}

function hostd(cli: string, env: NodeJS.ProcessEnv): { version: string; clients: number } | null {
	const r = spawnSync(cli, ["hostd", "--status"], { env, encoding: "utf8", timeout: 10_000 });
	if (r.status !== 0) return null;
	try {
		return JSON.parse(r.stdout);
	} catch {
		return null;
	}
}

async function check(o: Options): Promise<Report> {
	const started = Date.now();
	// /tmp, not $TMPDIR: a Unix socket path holds about 100 bytes and macOS's $TMPDIR takes half of them.
	const work = mkdtempSync(join(win ? tmpdir() : "/tmp", "atlas-first-"));
	const home = win ? homedir() : join(work, "home");
	mkdirSync(home, { recursive: true });
	const report: Report = { ok: false, artifact: basename(o.artifact), failure: null, cli: null, version: null, seconds: 0 };
	const fail = (code: string, detail: string) => {
		report.failure = { code, detail };
	};
	const output: Buffer[] = [];
	const env = newPerson(home);
	const { program, close } = open(o.artifact, work);
	const app = spawn(program, [], { env, stdio: ["ignore", "pipe", "pipe"], detached: !win });
	let ended: string | null = null;
	app.on("exit", (code, signal) => (ended = `status ${code ?? signal}`));
	app.on("error", (e) => (ended = e.message));
	app.stdout?.on("data", (d) => output.push(d));
	app.stderr?.on("data", (d) => output.push(d));
	try {
		const deadline = started + o.timeout * 1000;
		let last = "the app installed no atlas CLI";
		let code = "no-cli";
		while (Date.now() < deadline) {
			if (ended !== null) {
				fail("app-exited", `the app ended (${ended}) before a terminal host answered it`);
				break;
			}
			const cli = expectedCli(o.artifact, program, home);
			if (cli) {
				report.cli = cli;
				const info = hostd(cli, env);
				if (!info) [code, last] = ["no-hostd", `${cli} hostd --status does not answer`];
				else if (info.clients < 2) [code, last] = ["not-connected", "a terminal host runs, the app is not its client"];
				else {
					report.version = info.version;
					const own = spawnSync(cli, ["version"], { env, encoding: "utf8" }).stdout.split("\n")[0].replace("atlas ", "");
					if (info.version !== own.trim()) fail("version-skew", `hostd is ${info.version}, the CLI is ${own.trim()}`);
					else if (o.version && info.version !== o.version) fail("wrong-version", `${info.version}, expected ${o.version}`);
					else report.ok = true;
					break;
				}
			}
			await Bun.sleep(250);
		}
		if (!report.ok && !report.failure) fail(code, `${last} after ${o.timeout} s`);
	} finally {
		if (report.cli) spawnSync(report.cli, ["hostd", "--stop"], { env, timeout: 10_000 });
		if (app.pid && ended === null) {
			try {
				// The app's own group (an AppImage's AppRun and its children), never anything by name.
				if (win) spawnSync("taskkill", ["/T", "/F", "/PID", String(app.pid)]);
				else process.kill(-app.pid, "SIGKILL");
			} catch {}
		}
		if (o.out) {
			mkdirSync(o.out, { recursive: true });
			writeFileSync(join(o.out, "app.output.txt"), Buffer.concat(output));
			for (const [name, from] of [
				["app.log", join(home, ".atlas/desktop/app.log")],
				["hostd.log", join(home, ".atlas/hostd.log")],
			])
				if (existsSync(from)) writeFileSync(join(o.out, name), readFileSync(from));
		}
		close();
		// A mount that did not detach would be deleted through.
		if (!existsSync(join(work, "dmg")) || readdirSync(join(work, "dmg")).length === 0)
			rmSync(work, { recursive: true, force: true, maxRetries: 5 });
	}
	report.seconds = Math.round((Date.now() - started) / 100) / 10;
	return report;
}

/** Linux: run this script again on a private headless display. */
async function onOwnDisplay(o: Options): Promise<number> {
	const argv = [process.execPath, import.meta.path, o.artifact, "--inside", "--timeout", String(o.timeout)];
	if (o.version) argv.push("--version", o.version);
	if (o.out) argv.push("--out", resolve(o.out));
	if (o.json) argv.push("--json");
	const work = prepare("1280x800");
	return session(work, [process.execPath, import.meta.path, "--display", work, ...argv]);
}

/** Inside the private D-Bus session: the display is up for as long as `cmd` runs. */
async function withDisplay([work, ...cmd]: string[]): Promise<number> {
	const display = await up(work!);
	if (!display) return 3;
	const run = spawnSync(cmd[0]!, cmd.slice(1), { env: process.env, stdio: "inherit" });
	await down(display);
	return run.status ?? 1;
}

if (import.meta.main) {
	if (process.argv[2] === "--display") process.exit(await withDisplay(process.argv.slice(3)));
	const o = parse(process.argv.slice(2));
	if (process.platform === "linux" && !o.inside) process.exit(await onOwnDisplay(o));
	const report = await check(o);
	if (o.json) console.log(JSON.stringify(report));
	else if (report.ok) console.log(`PASS first run: ${report.artifact} connected to hostd ${report.version} in ${report.seconds} s`);
	else console.log(`FAIL ${report.failure?.code}: ${report.failure?.detail} (${report.artifact})`);
	process.exit(report.ok ? 0 : 1);
}
