// Runs the real site/public/install.sh in a sandbox: a stub `curl` that serves a local release (feed,
// redirect, tarball, checksum), a `uname` shim so it behaves the same on any CI host, and a stand-in
// `atlas` inside the tarball that records what the installer runs. Nothing touches the network, the
// real HOME or a real release. The pure functions are sourced and driven at the end of this file;
// the sandbox covers what an installer must never get wrong: verify before running, fail closed, and not
// strand a machine when the step after the install cannot reach the network.
import { afterEach, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const INSTALL_SH = join(root, "site/public/install.sh");
const BOOTSTRAP = join(root, "scripts/bootstrap.sh");
// What the site serves until this installer is deployed: the forwarder is live as soon as it is on main.
const PUBLISHED = join(import.meta.dir, "fixtures/install-published.txt");
const TAG = "v9.9.9";
const TARGET = "x86_64-unknown-linux-gnu"; // what the `uname` shim reports

const sandboxes: string[] = [];
afterEach(() => {
	for (const d of sandboxes.splice(0)) rmSync(d, { recursive: true, force: true });
});

function script(path: string, body: string) {
	mkdirSync(join(path, ".."), { recursive: true });
	writeFileSync(path, `#!/bin/sh\n${body}\n`);
	chmodSync(path, 0o755);
}

function sh(cmd: string[], cwd: string): string {
	const p = Bun.spawnSync(cmd, { cwd });
	if (p.exitCode !== 0) throw new Error(`${cmd.join(" ")}: ${p.stderr.toString()}`);
	return p.stdout.toString();
}

interface Opts {
	/** The checksum file's content; default: the real digest of the tarball. */
	checksum?: (digest: string) => string;
	/** The fake `atlas update` exits with this (an offline machine: 1). */
	updateExit?: number;
	/** The fake `atlas desktop` exits with this (download failed: 1). */
	desktopExit?: number;
	/** Run it as `curl … | sh` in a real terminal (a pty from `script`). */
	pty?: boolean;
	env?: Record<string, string>;
	/** The newest Stable, when /releases/latest (TAG) is a newer alpha. */
	stable?: string;
	/** The installed atlas has `setup --offer` (releases before it do not). */
	offer?: boolean;
	/** Run the retired `bootstrap.sh` the way it was published; the site then serves this installer (null: unreachable). */
	old?: { how: "substitution" | "pipe"; site: string | null };
}

/** Build the sandbox and run install.sh. */
async function install(opts: Opts = {}) {
	const latest = opts.stable ? "v10.0.0-alpha.1" : TAG;
	const root_ = mkdtempSync(join(tmpdir(), "atlas-install-sh-"));
	sandboxes.push(root_);
	const home = join(root_, "home");
	const stubs = join(root_, "stubs");
	const assets = join(root_, "assets");
	const calls = join(root_, "calls.log");
	mkdirSync(home, { recursive: true });
	mkdirSync(assets, { recursive: true });
	writeFileSync(calls, "");

	// The "atlas" in the tarball: `install` puts a copy at ~/.atlas/bin/atlas (what the real one does),
	// and every call is recorded.
	for (const tag of new Set([latest, opts.stable ?? latest])) release(tag);
	function release(tag: string) {
	const atlas = join(root_, "pkg", tag, "atlas");
	script(
		atlas,
		`# version ${tag}
echo "atlas $* [channel=\${ATLAS_UPDATE_CHANNEL:-}]" >> '${calls}'
if [ "$1" = install ]; then mkdir -p "$HOME/.atlas/bin" && cp "$0" "$HOME/.atlas/bin/atlas"; fi
if [ "$1" = update ]; then exit ${opts.updateExit ?? 0}; fi
if [ "$1 $2" = "setup --help" ]; then echo 'Options: --json ${opts.offer ? "--offer" : ""}'; exit 0; fi
if [ "$1 $2" = "setup --offer" ]; then
  if [ -t 0 ]; then echo "offer stdin=tty" >> '${calls}'; else echo "offer stdin=not-a-tty" >> '${calls}'; fi
fi
if [ "$1" = desktop ]; then
  if [ -t 0 ]; then echo "desktop stdin=tty" >> '${calls}'; else echo "desktop stdin=not-a-tty" >> '${calls}'; fi
  exit ${opts.desktopExit ?? 0}
fi
exit 0`,
	);
	const version = tag.slice(1);
	const asset = `atlas-${version}-${TARGET}.tar.gz`;
	sh(["tar", "-czf", join(assets, asset), "-C", join(root_, "pkg", tag), "atlas"], root_);
	const digest = createHash("sha256").update(readFileSync(join(assets, asset))).digest("hex");
	writeFileSync(join(assets, `${asset}.sha256`), (opts.checksum ?? ((d) => `${d}  ${asset}\n`))(digest));
	}

	// curl: the releases/latest redirect, the Atom feed, HEAD probes and downloads from `assets/`.
	script(
		join(stubs, "curl"),
		`for a in "$@"; do url="$a"; done
out=""; prev=""; head=""
for a in "$@"; do
  [ "$prev" = "-o" ] && out="$a"
  case "$a" in -*I*) head=1 ;; esac
  prev="$a"
done
case "$url" in
  https://atlas.codeatlas.com.br/install.sh) [ -n '${opts.old?.site ?? ""}' ] && cp '${opts.old?.site}' "$out" || exit 22 ;;
  */releases/latest) printf 'HTTP/2 302\\r\\nlocation: https://github.com/codeatlasdev/atlas/releases/tag/${latest}\\r\\n\\r\\n' ;;
  */releases.atom*) printf '<feed><entry><link href="https://github.com/codeatlasdev/atlas/releases/tag/${latest}"/></entry><entry><link href="https://github.com/codeatlasdev/atlas/releases/tag/${opts.stable ?? latest}"/></entry></feed>' ;;
  */releases/download/*)
    f='${assets}'/"\${url##*/}"
    [ -f "$f" ] || exit 22
    [ -n "$head" ] && exit 0
    if [ -n "$out" ] && [ "$out" != /dev/null ]; then cp "$f" "$out"; else cat "$f"; fi ;;
  *) exit 22 ;;
esac`,
	);
	script(join(stubs, "uname"), `case "$1" in -s) echo Linux ;; -m) echo x86_64 ;; *) echo Linux ;; esac`);

	const env = {
		// Only the stubs and the system's tools: an agent installed on this machine must not be "detected".
		PATH: `${stubs}:/usr/bin:/bin`,
		HOME: home,
		TMPDIR: root_,
		...opts.env,
	};
	// `pty`: the way people run it, `curl … | sh` in a terminal: stdin is the pipe, stdout and /dev/tty are the terminal.
	let out = "";
	let err = "";
	/** `null` when a signal ended the script. */
	let code: number | null;
	if (opts.old) {
		const run = opts.old.how === "pipe" ? `cat '${BOOTSTRAP}' | bash` : `bash <(cat '${BOOTSTRAP}')`;
		const p = Bun.spawnSync(["bash", "-c", run], { cwd: root_, env });
		code = p.exitCode;
		out = p.stdout.toString();
		err = p.stderr.toString();
	} else if (opts.pty) {
		const p = Bun.spawn(["sh", "-c", `cat '${INSTALL_SH}' | sh`], {
			cwd: root_,
			env,
			terminal: {
				data(_term, chunk) {
					out += new TextDecoder().decode(chunk);
				},
			},
		});
		code = await p.exited;
		p.terminal!.close();
	} else {
		const p = Bun.spawnSync(["sh", INSTALL_SH], { cwd: root_, env });
		code = p.exitCode;
		out = p.stdout.toString();
		err = p.stderr.toString();
	}
	const bin = join(home, ".atlas/bin/atlas");
	return {
		code,
		out,
		err,
		calls: readFileSync(calls, "utf8").trim().split("\n").filter(Boolean),
		installed: existsSync(bin),
		version: existsSync(bin) ? /^# version (.*)$/m.exec(readFileSync(bin, "utf8"))?.[1] : undefined,
		// Temp dirs `mktemp -d` made in TMPDIR that the script must have removed again.
		leftovers: readdirSync(root_).filter((n) => n.startsWith("tmp.")),
	};
}

// install.sh is the macOS and Linux installer (Windows uses install.ps1); its sandbox is a POSIX PATH of stubs.
describe.skipIf(process.platform === "win32")("install.sh", () => {
	test("verifies the checksum, runs `atlas install`, then moves to the default channel", async () => {
		const r = await install();
		expect(r.code).toBe(0);
		expect(r.out).toContain("sha256 verified");
		expect(r.calls[0]).toStartWith("atlas install");
		// No ATLAS_CHANNEL: the default channel is followed for this run only (never saved).
		expect(r.calls[1]).toMatch(/^atlas update \[channel=alpha\]$/);
		expect(r.installed).toBe(true);
	});

	// Incident class for any installer: a tarball that does not match its checksum must never run.
	test("a checksum mismatch aborts before anything is run or installed", async () => {
		const r = await install({ checksum: (d) => `${"0".repeat(d.length)}  x\n` });
		expect(r.code).not.toBe(0);
		expect(r.err).toContain("sha256 mismatch");
		expect(r.calls).toEqual([]);
		expect(r.installed).toBe(false);
	});

	test.each([
		["an empty checksum file", () => ""],
		["an HTML error page saved as the checksum", () => "<!doctype html><title>404</title>\n"],
		["a truncated digest", (d: string) => `${d.slice(0, 32)}\n`],
	])("%s is refused (fail closed)", async (_name, checksum) => {
		const r = await install({ checksum });
		expect(r.code).not.toBe(0);
		expect(r.calls).toEqual([]);
		expect(r.installed).toBe(false);
	});

	test("an uppercase digest is not accepted by accident of case", async () => {
		// The release workflow writes lowercase (sha256sum); anything else is not what it published.
		const r = await install({ checksum: (d) => `${d.toUpperCase()}  x\n` });
		expect(r.code).not.toBe(0);
		expect(r.calls).toEqual([]);
	});

	// Stranding guard: the installer put atlas in place; the step after it needs the network.
	test("an offline channel step leaves the install done and says how to finish", async () => {
		const r = await install({ updateExit: 1 });
		expect(r.code).toBe(0);
		expect(r.installed).toBe(true);
		expect(r.out).toContain("could not update now; run later: atlas update");
	});

	// #265: on Omarchy the CLI installed but the app never did; a desktop user had to know the next command.
	test("a Linux graphical session also gets Atlas Desktop, without opening it", async () => {
		const displays: Record<string, string>[] = [{ WAYLAND_DISPLAY: "wayland-1" }, { DISPLAY: ":0" }];
		for (const display of displays) {
			const r = await install({ env: display });
			expect(r.code).toBe(0);
			expect(r.calls).toContain("atlas desktop --no-open [channel=]");
			expect(r.out).toContain("in your app launcher");
		}
	});

	// #267: on a distro with a native package `atlas desktop` asks before installing it as root. Under `curl | sh` its
	// stdin is the script, so the question would never be answered and the app would always fall back to the AppImage.
		test("`curl | sh` in a terminal hands the desktop step the terminal, so it can ask", async () => {
		const r = await install({ env: { DISPLAY: ":0" }, pty: true });
		expect(r.code).toBe(0);
		expect(r.calls).toContain("atlas desktop --no-open [channel=]");
		expect(r.calls).toContain("desktop stdin=tty");
	});

	test("with no terminal at all the desktop step keeps the stdin it had", async () => {
		const r = await install({ env: { DISPLAY: ":0" } });
		expect(r.code).toBe(0);
		expect(r.calls).toContain("desktop stdin=not-a-tty");
	});

	test("no display, or ATLAS_NO_DESKTOP, installs only the CLI", async () => {
		const envs: Record<string, string>[] = [{}, { WAYLAND_DISPLAY: "w", ATLAS_NO_DESKTOP: "1" }];
		for (const env of envs) {
			const r = await install({ env });
			expect(r.calls.some((c) => c.startsWith("atlas desktop"))).toBe(false);
			expect(r.out).toContain("atlas desktop            install the desktop app");
		}
	});

	test("a failed desktop download leaves the CLI installed and says how to finish", async () => {
		const r = await install({ env: { DISPLAY: ":0" }, desktopExit: 1 });
		expect(r.code).toBe(0);
		expect(r.installed).toBe(true);
		expect(r.out).toContain("could not install Atlas Desktop now; run later: atlas desktop");
	});

	test("ATLAS_CHANNEL is saved with --channel (stable included)", async () => {
		for (const ch of ["stable", "beta", "alpha"]) {
			const r = await install({ env: { ATLAS_CHANNEL: ch } });
			expect(r.code).toBe(0);
			expect(r.calls[1]).toStartWith(`atlas update --channel ${ch}`);
		}
	});

	test("an unknown ATLAS_CHANNEL is refused before any download", async () => {
		const r = await install({ env: { ATLAS_CHANNEL: "nightly" } });
		expect(r.code).not.toBe(0);
		expect(r.err).toContain("unknown ATLAS_CHANNEL");
		expect(r.calls).toEqual([]);
	});

	// Alpha is the main channel: an old Stable first meant a failed `atlas update` left the machine on it.
	test.each<Record<string, string>>([{}, { ATLAS_CHANNEL: "alpha" }])("on alpha %p the newest build is installed even when the update step fails", async (env) => {
		const r = await install({ stable: TAG, updateExit: 1, env });
		expect(r.code).toBe(0);
		expect(r.version).toBe("v10.0.0-alpha.1");
	});

	test.each(["stable", "beta"])("ATLAS_CHANNEL=%s bootstraps from the Stable, never the alpha", async (ch) => {
		const r = await install({ stable: TAG, updateExit: 1, env: { ATLAS_CHANNEL: ch } });
		expect(r.version).toBe(TAG);
	});

	// Which agents exist is the binary's to know (data/agents.json); the script only hands it the terminal.
	test.each([
		["a terminal", true, "offer stdin=tty"],
		["no terminal", false, "offer stdin=not-a-tty"],
	])("with %s it lets an atlas that has `setup --offer` wire the agents", async (_name, pty, stdin) => {
		const r = await install({ offer: true, pty });
		expect(r.code).toBe(0);
		expect(r.calls).toContain("atlas setup --offer [channel=]");
		expect(r.calls).toContain(stdin);
	});

	test("an installed atlas without `setup --offer` gets the hint, and nothing is applied", async () => {
		const r = await install({ pty: true });
		expect(r.code).toBe(0);
		expect(r.calls.filter((c) => c.startsWith("atlas setup")).map((c) => c.split(" [")[0])).toEqual(["atlas setup --help"]);
		expect(r.out).toContain("atlas setup              find your coding agents and wire them");
	});

	test("no temp directory is left behind, on success or failure", async () => {
		expect((await install()).leftovers).toEqual([]);
		expect((await install({ checksum: () => "bad\n" })).leftovers).toEqual([]);
	});
});

// The old command is published (docs, chats, scripts): `bash <(curl … scripts/bootstrap.sh)` and `curl … | bash`.
describe.skipIf(process.platform === "win32")("scripts/bootstrap.sh", () => {
	const installers = [["published", PUBLISHED], ["this tree's", INSTALL_SH]] as const;
	const forms = installers.flatMap(([name, site]) => (["substitution", "pipe"] as const).map((how) => [how, name, site] as const));

	test.each(forms)("the %s form installs with the %s install.sh, channel included", async (how, _name, site) => {
		const r = await install({ old: { how, site }, stable: TAG, env: { ATLAS_CHANNEL: "beta" } });
		expect(r.code).toBe(0);
		expect(r.installed).toBe(true);
		expect(r.calls[1]).toStartWith("atlas update --channel beta");
	});

	test.each(installers)("a failure of the %s install.sh is the command's exit code", async (_name, site) => {
		const r = await install({ old: { how: "pipe", site }, checksum: () => "bad\n" });
		expect(r.code).toBe(1);
		expect(r.err).toContain("sha256 mismatch");
		expect(r.installed).toBe(false);
	});

	test("an installer that cannot be fetched fails and says what to run", async () => {
		const r = await install({ old: { how: "pipe", site: null } });
		expect(r.code).toBe(1);
		expect(r.err).toContain("could not download https://atlas.codeatlas.com.br/install.sh");
		expect(r.err).toContain("| sh");
	});
});

// The installer's pure functions, sourced by a real `sh` (ATLAS_BOOTSTRAP_SOURCE_ONLY stops it before the install).
describe.skipIf(process.platform === "win32")("install.sh channel selection", () => {
	const call = (body: string, ...args: string[]) =>
		sh(["sh", "-c", `ATLAS_BOOTSTRAP_SOURCE_ONLY=1; . "$0"; set +e; ${body}`, INSTALL_SH, ...args], root).trim();

	test("its default channel is the CLI's", () => {
		const rust = readFileSync(join(root, "crates/atlas-core/src/channel.rs"), "utf8");
		expect(call('printf %s "$DEFAULT_CHANNEL"')).toBe(/#\[default\]\s*(\w+)/.exec(rust)![1]!.toLowerCase());
	});

	test.each([
		["", "default"],
		["stable", "stable"],
		["beta", "beta"],
		["alpha", "alpha"],
		["nightly", "invalid"],
		["Alpha", "invalid"],
	])("ATLAS_CHANNEL=%p is the step %p", (value, step) => {
		expect(call('channel_step "$1"', value)).toBe(step);
	});

	// Pre-GA /releases/latest is an alpha: it is never taken for a Stable.
	test.each([
		[["v1.5.0-alpha.4", "v1.4.0", "v1.4.0-beta.1"], "v1.5.0-alpha.4", "v1.4.0"],
		[["v1.4.0"], "v1.4.0", "v1.4.0"],
		[["v1.5.0-alpha.4"], "v1.5.0-alpha.4", ""],
		[["v1.4.1", "v1.5.0-alpha.1", "v1.4.0"], "v1.5.0-alpha.1", "v1.4.1"],
		[["v1.9.0", "v1.10.0"], "", "v1.10.0"],
	])("the Stable among %p with latest %p is %p", (tags, latest, stable) => {
		expect(call('printf "%s\\n" "$1" | tr , "\\n" | install_stable_tag "$2"', tags.join(","), latest)).toBe(stable);
	});

	// `released` are the tags that carry this platform's build (#91: a Stable can predate a platform).
	test.each([
		["v1.5.0-alpha.13", "default", "v1.4.0", "v1.5.0-alpha.13", "v1.5.0-alpha.13"],
		["v1.4.0,v1.5.0-alpha.13", "default", "v1.4.0", "v1.5.0-alpha.13", "v1.5.0-alpha.13"],
		["v1.4.0,v1.5.0-alpha.13", "alpha", "v1.4.0", "v1.5.0-alpha.13", "v1.5.0-alpha.13"],
		["v1.4.0", "default", "v1.4.0", "v1.5.0-alpha.13", "v1.4.0"],
		["v1.5.0-alpha.13", "stable", "v1.4.0", "v1.5.0-alpha.13", ""],
		["v1.5.0-alpha.13", "beta", "v1.4.0", "v1.5.0-alpha.13", ""],
		["v1.4.0,v1.5.0-alpha.13", "beta", "v1.4.0", "v1.5.0-alpha.13", "v1.4.0"],
		["v1.5.0-alpha.13", "default", "", "v1.5.0-alpha.13", "v1.5.0-alpha.13"],
		["", "default", "v1.4.0", "v1.5.0-alpha.13", ""],
		["v1.5.0;x", "default", "v1.4.0", "v1.5.0;x", ""],
	])("with builds in %p, step %p, Stable %p and latest %p it downloads %p", (released, step, stable, latest, tag) => {
		const got = call(
			'with="$1"; has_asset() { case ",$with," in *",$1,"*) [ "$2" = "atlas-${1#v}-x.tar.gz" ] ;; *) return 1 ;; esac; }; bootstrap_candidates "$2" "$3" "$4" | first_with_asset x',
			released,
			step,
			stable,
			latest,
		);
		expect(got).toBe(tag);
	});
});
