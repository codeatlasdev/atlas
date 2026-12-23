#!/usr/bin/env bun
/**
 * Terminal scroll bench: injects real NSEvent scroll sequences (a trackpad with phases and momentum, a wheel mouse's
 * line deltas) into an agent instance's webview (`term_scroll_inject`, never OS input) and measures what was presented.
 *
 *   bun scripts/scroll-bench.ts [--name scrollbench] [--only rest,flood,mouse,alt] [--hz 60] [--rounds 3]
 *       [--json out.json] [--no-check] [--keep]
 *
 * Scenes: `rest` 100k lines of scrollback, `flood` the same under continuous output, `mouse` a program with mouse
 * reporting, `alt` the alternate screen without it (arrows). Per scrollback scene: input-to-present latency, frame
 * intervals, dropped frames, step size (rows between two frames) and travel. Exits 1 over the budget in
 * `scroll-bench-judge.ts`. `--hz` is the refresh rate of the instance's display.
 */
import { $ } from "bun";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { loadavg } from "node:os";
import { join } from "node:path";
import { rng, synth, type ScrollSample } from "../apps/desktop/src/lib/shell/trace.ts";
import { check, measure, pct, type Metrics, type Recording } from "./scroll-bench-judge.ts";

const arg = (k: string, d?: string) => {
	const i = process.argv.indexOf(`--${k}`);
	return i >= 0 ? process.argv[i + 1] : d;
};
const flag = (k: string) => process.argv.includes(`--${k}`);
const self = import.meta.path;

/** The programs the bench runs inside the terminal. */
async function produce(scene: string) {
	const out = process.stdout;
	const line = (i: number) => `${String(i).padStart(7)} the quick brown fox jumps over the lazy dog ${"=".repeat(i % 30)}\r\n`;
	if (scene === "rest" || scene === "flood") {
		// The bench raises the terminal's scrollback before the first line.
		await Bun.sleep(1500);
		const fill = scene === "rest" ? 100_000 : 3000;
		let chunk = "";
		for (let i = 0; i < fill; i++) {
			chunk += line(i);
			if (chunk.length > 60_000) {
				out.write(chunk);
				chunk = "";
			}
		}
		out.write(chunk);
		// flood: ~1500 lines/s, which stays under the 100k cap for the whole run (a full history drops lines
		// from its top, and the position could not be told apart from the drift).
		for (let n = fill; scene === "flood"; n += 25) {
			out.write(Array.from({ length: 25 }, (_, i) => line(n + i)).join(""));
			await Bun.sleep(16);
		}
	}
	if (scene === "alt") {
		// The alternate screen with no mouse mode: the terminal sends arrows (DECSET 1007, on by default).
		const file = arg("count-file")!;
		out.write("\x1b[?1049h\x1b[2Jalternate screen");
		process.stdin.setRawMode?.(true);
		let seen = 0;
		process.stdin.on("data", (d) => {
			seen += String(d).match(/\x1b[[O][AB]/g)?.length ?? 0;
		});
		setInterval(() => writeFileSync(file, JSON.stringify({ seen })), 100);
	}
	await Bun.sleep(600_000);
}

const at = { x: 0, y: 0 };

/** A trackpad flick up into history: finger travel on the vertical axis, then macOS momentum. */
function trackpad(seed: number, travel: number): ScrollSample[] {
	return synth({ ...at, travel, ms: 400, momentum: 0.8, seed, precise: true, noise: 0 }).map((e) => ({
		...e,
		dx: 0,
		// macOS point deltas are whole.
		dy: Math.round(e.dx),
	}));
}

/** A wheel mouse: macOS reports a slow notch as ±0.1 line and ramps a fast spin up. */
function wheel(seed: number, notches: number[]): ScrollSample[] {
	const rnd = rng(seed);
	let t = 0;
	return notches.map((dy) => {
		t += 80 + Math.floor(rnd() * 40);
		return { ...at, t, phase: "none", momentum: "none", dx: 0, dy, precise: false };
	});
}

const GESTURES: Record<string, (seed: number) => ScrollSample[]> = {
	trackpad: (s) => trackpad(s, 500),
	"trackpad-slow": (s) => trackpad(s, 60),
	"wheel-slow": (s) => wheel(s, Array(12).fill(0.1)),
	"wheel-fast": (s) => wheel(s, [0.1, 1, 2, 3, 4, 5, 4, 3, 2, 1]),
};

async function main() {
	const name = arg("name", "scrollbench")!;
	const hz = Number(arg("hz", "60"));
	const rounds = Number(arg("rounds", "3"));
	const only = arg("only")?.split(",") ?? ["rest", "flood", "mouse", "alt"];
	const root = join(import.meta.dir, "..");
	const atlas = join(root, "target/debug/atlas");
	const dir = `/private/tmp/atlas-agent-${name}`;
	const env = { ...process.env, ATLAS_DEBUG_SOCK: `${dir}/debug.sock` };
	const evalJs = async <T = unknown>(js: string): Promise<T> => JSON.parse((await $`${atlas} desktop debug eval ${js}`.env(env).quiet()).text());
	const invoke = <T>(cmd: string, args = "{}") => evalJs<T>(`return await window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${args})`);

	const running = (await $`ls ${dir}/debug.sock`.quiet().nothrow()).exitCode === 0;
	if (!running) await $`bun run desktop:agent -- --name ${name} --scratch`.cwd(root).quiet();
	const rows: { scene: string; gesture: string; n: number; m: Metrics; program?: number; expected?: number }[] = [];
	const bad: string[] = [];
	try {
		const counts = `${dir}/scrollbench`;
		mkdirSync(counts, { recursive: true });
		const fx = "/private/tmp/scroll-bench-fixture";
		mkdirSync(fx, { recursive: true });
		writeFileSync(join(fx, "atlas.yaml"), 'name: scroll-bench\nservices:\n  web:\n    command: "sleep 100000"\n    port: 20997\n');
		await evalJs(`await window.__TAURI_INTERNALS__.invoke("projects_add", { root: ${JSON.stringify(fx)} }); await window.__atlas.store.refresh(); return 1`);
		const wt = await evalJs<string | null>(`for (let i = 0; i < 100; i++) {
			const w = window.__atlas.ws.doc.worktrees.find((x) => x.path.endsWith("/scroll-bench-fixture"));
			if (w) { window.__atlas.shell.select(w.id); return w.id; }
			await new Promise((r) => setTimeout(r, 100));
		}
		return null`);
		if (!wt) throw new Error("no worktree to open terminals in");

		for (const scene of only) {
			const count = join(counts, `${scene}.json`);
			const argv =
				scene === "mouse"
					? ["bun", join(root, "scripts/term-agent-mouse.ts"), "--count-file", count, "--seconds", "600"]
					: ["bun", self, "--produce", scene, "--count-file", count];
			const tab = await evalJs<string>(
				`const t = await window.__atlas.ws.newTerminal(${JSON.stringify(wt)}, { argv: ${JSON.stringify(argv)}, label: ${JSON.stringify(scene)} }); window.__atlas.ws.activate(t.id); return t.id`,
			);
			if (scene === "rest" || scene === "flood") {
				for (let i = 0; !(tab in (await invoke<object>("term_stats"))) && i < 100; i++) await Bun.sleep(20);
				await invoke(
					"term_set_prefs",
					`{ tab: ${JSON.stringify(tab)}, prefs: { font_size: 13, font_family: [], font_thicken: false, scrollback: 100000, scrollback_bytes: 1 << 30, cursor_shape: "block", cursor_blink: false, osc52: "deny", ligatures: false } }`,
				);
			}
			type Row = { vt: { max_offset: number }; cell_h: number };
			let st: Row | undefined;
			let rect = { x: 0, y: 0, w: 0, h: 0 };
			const ready = scene === "rest" || scene === "flood";
			for (let i = 0, last = -1; ; i++) {
				if (i > 300) throw new Error(`${scene}: the terminal never settled (${JSON.stringify(st)})`);
				await Bun.sleep(200);
				st = (await invoke<Record<string, Row>>("term_stats"))[tab];
				if (!st) continue;
				// The scrollback is full once it stops growing.
				const max = st.vt.max_offset;
				if (!ready || (max > 1000 && (scene === "flood" || (max === last && max > 90_000)) && i > 25)) break;
				last = max;
			}
			await Bun.sleep(1000);
			rect = await evalJs(
				`const r = document.querySelector('textarea[data-term-tab="${tab}"]').parentElement.getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height }`,
			);
			at.x = Math.round(rect.x + rect.w / 2);
			at.y = Math.round(rect.y + rect.h / 2);
			console.error(`▶ ${scene}: history ${st!.vt.max_offset} lines, cell ${st!.cell_h}px`);

			for (const [gesture, make] of Object.entries(GESTURES)) {
				// A program that takes the wheel has no viewport to measure: count what it receives.
				const all: Metrics[] = [];
				let program = 0;
				let expected = 0;
				for (let round = 0; round < rounds; round++) {
					const events = make(round + 1);
					await invoke("term_scroll_to", `{ tab: ${JSON.stringify(tab)}, to: "bottom" }`);
					// Start mid-history: every direction has somewhere to go.
					if (ready) await evalJs(`for (let i = 0; i < 3; i++) await window.__TAURI_INTERNALS__.invoke("term_scroll_to", { tab: ${JSON.stringify(tab)}, to: "pageUp" }); return 1`);
					await Bun.sleep(300);
					const before = ready ? 0 : await seen(count);
					await evalJs(
						`window.__scroll = null; window.__TAURI_INTERNALS__.invoke("term_scroll_inject", { events: ${JSON.stringify(events)} }).then((r) => (window.__scroll = r), (e) => (window.__scroll = { error: String(e) })); return 1`,
					);
					let rec: (Recording & { error?: string }) | null = null;
					for (let i = 0; i < 200 && !rec; i++) {
						await Bun.sleep(100);
						rec = await evalJs(`return window.__scroll`);
					}
					if (!rec) throw new Error(`${scene}/${gesture}: no recording`);
					if (rec.error) throw new Error(rec.error);
					all.push(measure(rec, events.map((e) => e.dy !== 0), hz));
					if (!ready) {
						program += (await seen(count)) - before;
						expected += events.reduce((a, e) => a + e.dy, 0);
					}
				}
				const median = (k: keyof Metrics) => pct(all.map((m) => m[k]).filter(Number.isFinite), 50);
				const m = Object.fromEntries(Object.keys(all[0]!).map((k) => [k, median(k as keyof Metrics)])) as unknown as Metrics;
				rows.push({ scene, gesture, n: rounds, m, ...(ready ? {} : { program, expected: Math.round(expected) }) });
				if (ready) bad.push(...check(gesture, m, hz).map((b) => `${scene}/${b}`));
				else if (!program) bad.push(`${scene}/${gesture}: the program received nothing`);
			}
			await evalJs(`window.__atlas.ws.closeTab(${JSON.stringify(tab)}, true, true); return 1`);
		}
	} finally {
		if (!running && !flag("keep")) await $`bun run desktop:agent -- --stop --name ${name}`.cwd(root).quiet().nothrow();
	}

	const f = (v: number, d = 1) => (Number.isFinite(v) ? v.toFixed(d) : "-");
	console.log(`display ${hz} Hz, median of ${rounds} rounds, host load ${loadavg().map((x) => x.toFixed(1)).join(" ")}`);
	console.log("| scene | gesture | events | delivered | latency p50/p95 ms | interval p50/p95 ms | dropped | step p50/max rows | travel rows | program got |");
	console.log("|---|---|---|---|---|---|---|---|---|---|");
	for (const { scene, gesture, m, program } of rows)
		console.log(
			`| ${scene} | ${gesture} | ${m.events} | ${m.delivered} | ${f(m.latencyP50)}/${f(m.latencyP95)} | ${f(m.intervalP50)}/${f(m.intervalP95)} | ${f(m.dropped, 0)} | ${f(m.stepP50, 2)}/${f(m.stepMax, 2)} | ${f(m.travel)} | ${program ?? "-"} |`,
		);
	const json = arg("json");
	if (json) writeFileSync(json, `${JSON.stringify({ when: new Date().toISOString(), hz, rounds, rows }, null, 1)}\n`);
	if (bad.length && !flag("no-check")) {
		console.error(`scroll budget exceeded:\n  ${bad.join("\n  ")}`);
		process.exit(1);
	}
}

/** What the program in the terminal says it received. */
async function seen(file: string): Promise<number> {
	await Bun.sleep(300);
	try {
		const count: { seen: number } = JSON.parse(readFileSync(file, "utf8")); // the program above wrote it
		return count.seen;
	} catch {
		return 0;
	}
}

const scene = arg("produce");
if (scene) await produce(scene);
else await main();
