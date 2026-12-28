/**
 * `bun run chat:bench [turns] [deltas]`: the production build of the chat (`page.ts`) in headless WebKit, against the
 * budgets of the contract, about a minute and a half. A conversation of 5 turns is streamed too: a chunk must not cost
 * more for what is above it. Exit 1 when a budget is broken. Queue it: `atlas run --heavy --no-nice -- bun run chat:bench` (a niced
 * process runs on the slow cores and reads several times higher).
 */
import { fileURLToPath } from "node:url";
import { paraglideVitePlugin } from "@inlang/paraglide-js";
import { caThemePlugin } from "@codeatlasdev/ui/vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { build, preview, type InlineConfig } from "vite";
import { launch } from "../browser.ts";
import { workOf } from "./work.ts";
import { generateMessages, paraglideOptions } from "../../scripts/paraglide.ts";

declare const Bun: {
	spawn(argv: string[]): { stdout: ReadableStream };
	sleep(ms: number): Promise<void>;
};

const app = fileURLToPath(new URL("../..", import.meta.url));
const here = fileURLToPath(new URL(".", import.meta.url));
generateMessages(false);
const paraglide = paraglideOptions(false);
const config: InlineConfig = {
	configFile: false,
	root: app,
	publicDir: false,
	cacheDir: `${app}node_modules/.vite-chat-bench`,
	plugins: [
		paraglideVitePlugin({
			...paraglide,
			project: `${app}${paraglide.project}`,
			outdir: `${app}${paraglide.outdir}`,
		}),
		caThemePlugin(),
		svelte(),
	],
	resolve: { alias: { "#lib": `${app}src/lib` } },
	build: {
		outDir: `${app}node_modules/.vite-chat-bench-site`,
		emptyOutDir: true,
		reportCompressedSize: false,
		rolldownOptions: { input: `${here}index.html` },
	},
	logLevel: "error",
};

/** The WebKit page and GPU processes alive now: the new ones are this page's, and they are what the chat costs. */
async function webContent(): Promise<Map<number, number>> {
	const out = await new Response(Bun.spawn(["ps", "-axo", "pid=,rss=,comm="]).stdout).text();
	const found = new Map<number, number>();
	for (const line of out.split("\n")) {
		const [pid, rss, ...command] = line.trim().split(/\s+/);
		if (/WebKit\.(WebContent|GPU)/.test(command.join(" "))) found.set(Number(pid), Number(rss) / 1024);
	}
	return found;
}

const turns = Number(process.argv[2] ?? 500);
const deltas = Number(process.argv[3] ?? 300);
await build(config);
const server = await preview({ ...config, preview: { port: 0 } });

/** One conversation in a page of its own: what it measured, and the processor and memory it took while streaming. */
async function measure(turnCount: number) {
	const others = await webContent();
	const mine = async () => [...(await webContent())].filter(([pid]) => !others.has(pid));
	/** Millions of instructions so far. */
	const work = (pids: number[]) => pids.reduce((n, pid) => n + (workOf(pid)?.instructions ?? 0), 0);
	const browser = await launch();
	try {
		const tab = await browser.open({ width: 1100, height: 800 });
		await tab.goto(`${server.resolvedUrls!.local[0]}gallery/chat-bench/index.html`);
		await tab.waitForGlobal("__bench", 60_000);
		await tab.evaluate((size) => window.__bench(size[0]!, size[1]!), [turnCount, deltas]);
		await tab.waitForGlobal("__quiet", 120_000 + deltas * 200);
		// What opening left to collect is collected before the processor is read.
		await Bun.sleep(5000);
		const pids = (await mine()).map(([pid]) => pid);
		const from = { at: performance.now(), work: work(pids) };
		// The quiet part is two thirds of the stream; stop inside it.
		await Bun.sleep(Math.max(5000, (deltas * 150 * 2) / 3 - 9000));
		const workPerSecond = (work(pids) - from.work) / ((performance.now() - from.at) / 1000);
		const rss = (await mine()).reduce((n, [, mb]) => n + mb, 0);
		await tab.waitForGlobal("__result", deltas * 200 + 60_000);
		const result = await tab.evaluate(() => window.__result!);
		return { ...result, millionInstructionsPerSecond: Math.round(workPerSecond), rssMB: Math.round(rss) };
	} finally {
		await browser.close();
	}
}

let failed = false;
try {
	const few = await measure(5);
	const many = await measure(turns);
	console.log(JSON.stringify({ few, many }, null, "\t"));
	const budgets: [string, boolean][] = [
		["first paint under 100 ms", many.firstPaintMs < 100],
		["a chunk under 8 ms of main thread (p95)", many.deltaMs.p95 < 8],
		// Any machine loses some: the chat's own are the ones above what the same page loses while nothing arrives.
		[
			"streaming misses no more frames than standing still (1 in 100 of tolerance)",
			many.frameMs.missed / many.frameMs.of <= many.stillFrameMs.missed / many.stillFrameMs.of + 0.01,
		],
		// 280 when this was set; 420 when the text is drawn every frame instead of every 50 ms.
		["at most 350 million instructions a second while streaming", many.millionInstructionsPerSecond <= 350],
		["a chunk costs no more after many turns", many.deltaMs.mean <= few.deltaMs.mean * 2 + 1],
		["idle: no timer and no frame", Object.values(many.idle3s).every((n) => n === 0)],
	];
	for (const [name, ok] of budgets) console.log(`${ok ? "ok  " : "FAIL"} ${name}`);
	failed = budgets.some(([, ok]) => !ok);
} finally {
	await server.close();
}
process.exit(failed ? 1 : 0);
