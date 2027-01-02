/**
 * The pictures and the film takes of the website, drawn by the real app in headless WebKit over the sample project of
 * `story.ts`: no window, no focus taken, nothing recorded from a screen.
 *
 *   bun run site:shots                       every picture and take, English and Portuguese
 *   bun run site:shots --only chat,ask       some of them
 *   bun run site:shots --stills | --takes    one kind
 *   bun run site:shots --out /tmp/x --json   elsewhere, and the list of files for a program
 *
 * Pictures: `site/public/media/app-<window>[-small]-<locale>.webp` (and `app-ask`, the loop). Takes: `studio/.cache/window/<take>-<locale>.mp4`, which
 * the studio's films read as `rec:window/<take>-<locale>`. Crewmates: `site/src/assets/crew/<name>-<state>.svg`. Exit 0 done, 1 a screen failed, 2 bad arguments.
 */
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { launch, type Browser, type Tab } from "../browser.ts";
import { serve } from "../site.ts";

const ROOT = resolve(import.meta.dirname, "../../../..");
const STILLS = ["chat", "permission", "project", "crew"];
const TAKES = ["ask", "permission"];
/** The take the home page also plays, small, as a loop. */
const LOOP = "ask";
/** The crewmates, drawn by the app's own component. */
const FACES = "faces";
const NAMES = [...new Set([...STILLS, ...TAKES, FACES])];
const LOCALES = { en: "happy", "pt-br": "pt-BR" } as const;
/** Drawn at twice this. `small`: what a phone shows, with words that can be read there. */
const WIDE = { width: 1280, height: 800 };
const SMALL = { width: 480, height: 600 };

async function open(browser: Browser, base: string, name: string, locale: keyof typeof LOCALES, size = WIDE) {
	for (let attempt = 1; ; attempt++) {
		const tab = await browser.open(size);
		try {
			await tab.goto(`${base}?window=${name}&state=${LOCALES[locale]}`);
			await tab.waitForGlobal("__gallery", 20_000);
			await tab.evaluate(async (name) => {
				const { SEEN } = await window.__windows();
				const late = performance.now() + 10_000;
				while (
					!document.querySelector("main .content, main [data-faces]")?.textContent?.includes(SEEN[name]!)
				) {
					if (performance.now() > late) throw new Error(`"${SEEN[name]}" did not show`);
					await new Promise((next) => setTimeout(next, 50));
				}
				await window.__gallery.settle(500);
			}, name);
			const wrong = await tab.evaluate(() => [
				...window.__gallery.crashes,
				...window.__gallery.fake.unmocked.map((c) => `the story has no answer for ${c}`),
			]);
			if (wrong.length) throw new Error(wrong.join("\n"));
			return tab;
		} catch (e) {
			await tab.close().catch(() => {});
			if (attempt === 3) throw new Error(`${name} (${locale}): ${e instanceof Error ? e.message : e}`);
		}
	}
}

/** Bun's writer; the app's types do not include Bun's. */
declare const Bun: { write(path: string, data: string): Promise<number> };

/** Without blocking the other pages: encoding takes longer than drawing. */
async function run(command: string, args: string[]) {
	const { promise, resolve: done, reject } = Promise.withResolvers<void>();
	execFile(command, args, (error, _out, err) =>
		error
			? reject(new Error(`${command}: ${err || error.message} (install it: brew install ffmpeg webp)`))
			: done(),
	);
	await promise;
}
const ffmpeg = (args: string[]) => run("ffmpeg", ["-v", "error", "-y", ...args]);

async function still(tab: Tab, to: string, width: number) {
	const png = `${to}.png`;
	await tab.screenshot(png);
	await webp(png, to, width);
}

async function webp(png: string, to: string, width: number) {
	await run("cwebp", [
		"-quiet",
		"-q",
		"84",
		"-m",
		"6",
		"-sharp_yuv",
		"-resize",
		`${width}`,
		"0",
		png,
		"-o",
		to,
	]);
	rmSync(png);
}

/** One picture per beat, each on screen as long as the beat says. */
async function take(tab: Tab, name: string, to: string) {
	const dir = mkdtempSync(join(tmpdir(), "atlas-take-"));
	try {
		const holds = await tab.evaluate(async (take) => {
			const { TAKES } = await window.__windows();
			window.__beats = TAKES[take]!.beats();
			return window.__beats.map(([hold]) => hold);
		}, name);
		const list: string[] = [];
		for (const [i, hold] of holds.entries()) {
			await tab.evaluate(async (at) => {
				await window.__beats[at]![1]?.();
				// A word of a message being written is revealed over 350 ms (`chat/pace.ts`): a take of them is not waited for.
				await window.__gallery.settle(window.__beats[at]![0] < 0.1 ? 60 : 180);
			}, i);
			await tab.screenshot(join(dir, `${i}.png`));
			list.push(`file '${dir}/${i}.png'`, `duration ${hold}`);
		}
		list.push(`file '${dir}/${holds.length - 1}.png'`);
		writeFileSync(join(dir, "list.txt"), list.join("\n"));
		await ffmpeg(
			`-f concat -safe 0 -i ${dir}/list.txt -vf fps=30,format=yuv420p -c:v libx264 -crf 12 -preset fast ${to}`.split(
				" ",
			),
		);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

/** The pictures' hashes, in the list the site takes its versioned addresses from and a deploy checks. */
function record(media: string, files: string[]) {
	const path = join(media, "manifest.json");
	const manifest = JSON.parse(readFileSync(path, "utf8")) as { files: Record<string, object> };
	for (const f of files) {
		const bytes = readFileSync(f);
		manifest.files[basename(f)] = {
			sha256: createHash("sha256").update(bytes).digest("hex"),
			bytes: bytes.length,
			film: "site:shots",
		};
	}
	manifest.files = Object.fromEntries(Object.entries(manifest.files).sort(([a], [b]) => a.localeCompare(b)));
	writeFileSync(path, `${JSON.stringify(manifest, null, "\t")}\n`);
}

type Locale = keyof typeof LOCALES;
interface Job {
	to: string;
	/** What it wrote besides `to`. */
	run: (b: Browser, base: string) => Promise<string[] | void>;
}
/** Where each kind goes. */
interface Places {
	media: string;
	takes: string;
	faces: string;
}

const stillJob = (name: string, locale: Locale, small: boolean, { media }: Places): Job => {
	const to = join(media, `app-${name}${small ? "-small" : ""}-${locale}.webp`);
	return {
		to,
		run: async (b, base) => {
			const tab = await open(b, base, name, locale, small ? SMALL : WIDE);
			await still(tab, to, small ? 960 : 2200);
			await tab.close();
		},
	};
};

const takeJob = (name: string, locale: Locale, small: boolean, { media, takes }: Places): Job => {
	const suffix = small ? "-small" : "";
	const to = join(takes, `${name}${suffix}-${locale}.mp4`);
	return {
		to,
		run: async (b, base) => {
			const tab = await open(b, base, name, locale, small ? SMALL : WIDE);
			await take(tab, name, to);
			await tab.close();
			if (name === LOOP) return loop(to, join(media, `app-${name}${suffix}-${locale}`), small ? 960 : 1600);
		},
	};
};

/** The take as the page plays it, and its last picture, where the work is done. */
async function loop(from: string, page: string, width: number) {
	const args = `-vf scale=${width}:-2:flags=lanczos -c:v libx264 -crf 25 -preset slow -pix_fmt yuv420p -an`;
	await ffmpeg(["-i", from, ...args.split(" "), "-movflags", "+faststart", `${page}.mp4`]);
	await ffmpeg(["-sseof", "-0.2", "-i", from, "-frames:v", "1", `${page}.png`]);
	await webp(`${page}.png`, `${page}.webp`, width);
	return [`${page}.mp4`, `${page}.webp`];
}

const facesJob = ({ faces }: Places): Job => ({
	to: join(faces, "*.svg"),
	run: async (b, base) => {
		const tab = await open(b, base, FACES, "en");
		const drawn = await tab.evaluate(() =>
			[...document.querySelectorAll<HTMLElement>("[data-face]")].map((e) => [e.dataset.face!, e.innerHTML]),
		);
		for (const [name, svg] of drawn)
			await Bun.write(
				join(faces, `${name}.svg`),
				// Svelte's own marks go; the ids are the file's, so two faces on a page do not share a gradient.
				`${svg!
					.replace(/<!--.*?-->|\s(?:data-[\w-]+)="[^"]*"|\s?svelte-\w+/g, "")
					.replace(/ class=""/g, "")
					.replace(/crewmate\d+/g, name!)
					.trim()}\n`,
			);
		await tab.close();
	},
});

/** Three pages at a time: each is a WebKit process. */
async function draw(jobs: Job[], done: (file: string) => void) {
	const site = await serve();
	const browser = await launch();
	const files: string[] = [];
	const failed: string[] = [];
	const left = [...jobs];
	const worker = async () => {
		for (let job = left.shift(); job; job = left.shift())
			try {
				files.push(job.to, ...((await job.run(browser, site.base)) ?? []));
				done(job.to);
			} catch (e) {
				failed.push(e instanceof Error ? e.message : String(e));
			}
	};
	try {
		await Promise.all([worker(), worker(), worker()]);
	} finally {
		await browser.close();
		await site.close();
	}
	return { files: files.sort(), failed };
}

function readFlags() {
	const text = { type: "string" } as const;
	const yes = { type: "boolean" } as const;
	const { values } = parseArgs({ options: { only: text, out: text, stills: yes, takes: yes, json: yes } });
	const unknown = values.only?.split(",").filter((n) => !NAMES.includes(n)) ?? [];
	if (unknown.length) throw new Error(`no window "${unknown}"; there are: ${NAMES.join(", ")}`);
	return values;
}

async function main(): Promise<number> {
	let flags;
	try {
		flags = readFlags();
	} catch (e) {
		console.error(`site:shots: ${e instanceof Error ? e.message : e}`);
		return 2;
	}
	const { only, out, json } = flags;
	const wanted = (name: string) => !only || only.split(",").includes(name);
	const place = (own: string) => (out ? resolve(out) : join(ROOT, own));
	const places: Places = {
		media: place("site/public/media"),
		takes: place("studio/.cache/window"),
		faces: place("site/src/assets/crew"),
	};
	for (const dir of Object.values(places)) mkdirSync(dir, { recursive: true });

	const jobs = (Object.keys(LOCALES) as Locale[]).flatMap((locale) => [
		...(flags.takes ? [] : STILLS.filter(wanted)).flatMap((name) =>
			[false, true].map((small) => stillJob(name, locale, small, places)),
		),
		...(flags.stills ? [] : TAKES.filter(wanted)).flatMap((name) =>
			(name === LOOP ? [false, true] : [false]).map((small) => takeJob(name, locale, small, places)),
		),
	]);
	if (!flags.takes && wanted(FACES)) jobs.unshift(facesJob(places));
	const { files, failed } = await draw(jobs, (file) => json || console.log(`✓ ${file}`));
	if (!out)
		record(
			places.media,
			files.filter((f) => f.startsWith(places.media)),
		);
	if (json) console.log(JSON.stringify({ files, failed }));
	else for (const f of failed) console.error(`✗ ${f}`);
	return failed.length ? 1 : 0;
}

process.exit(await main());
