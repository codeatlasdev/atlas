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

async function main(): Promise<number> {
	let flags;
	try {
		flags = parseArgs({
			options: {
				only: { type: "string" },
				stills: { type: "boolean" },
				takes: { type: "boolean" },
				out: { type: "string" },
				json: { type: "boolean" },
			},
		}).values;
		const unknown = flags.only?.split(",").filter((n) => !NAMES.includes(n)) ?? [];
		if (unknown.length) throw new Error(`no window "${unknown}"; there are: ${NAMES.join(", ")}`);
	} catch (e) {
		console.error(`site:shots: ${e instanceof Error ? e.message : e}`);
		return 2;
	}
	const wanted = (name: string) => !flags.only || flags.only.split(",").includes(name);
	const media = flags.out ? resolve(flags.out) : join(ROOT, "site/public/media");
	const takes = flags.out ? resolve(flags.out) : join(ROOT, "studio/.cache/window");
	const faces = flags.out ? resolve(flags.out) : join(ROOT, "site/src/assets/crew");
	for (const dir of [media, takes, faces]) mkdirSync(dir, { recursive: true });

	const jobs: { to: string; run: (b: Browser, base: string) => Promise<void> }[] = [];
	for (const locale of Object.keys(LOCALES) as (keyof typeof LOCALES)[]) {
		if (!flags.takes)
			for (const name of STILLS.filter(wanted))
				for (const [suffix, size, width] of [
					["", WIDE, 2200],
					["-small", SMALL, 960],
				] as const) {
					const to = join(media, `app-${name}${suffix}-${locale}.webp`);
					jobs.push({
						to,
						run: async (b, base) => {
							const tab = await open(b, base, name, locale, size);
							await still(tab, to, width);
							await tab.close();
						},
					});
				}
		if (!flags.stills)
			for (const name of TAKES.filter(wanted))
				for (const size of name === LOOP ? [WIDE, SMALL] : [WIDE]) {
					const suffix = size === SMALL ? "-small" : "";
					const to = join(takes, `${name}${suffix}-${locale}.mp4`);
					jobs.push({
						to,
						run: async (b, base) => {
							const tab = await open(b, base, name, locale, size);
							await take(tab, name, to);
							await tab.close();
							if (name !== LOOP) return;
							const page = join(media, `app-${name}${suffix}-${locale}`);
							const width = size === SMALL ? 960 : 1600;
							await ffmpeg(
								`-i ${to} -vf scale=${width}:-2:flags=lanczos -c:v libx264 -crf 25 -preset slow -pix_fmt yuv420p -an -movflags +faststart ${page}.mp4`.split(
									" ",
								),
							);
							// Its last picture, where the work is done.
							await ffmpeg(["-sseof", "-0.2", "-i", to, "-frames:v", "1", `${page}.png`]);
							await webp(`${page}.png`, `${page}.webp`, width);
							files.push(`${page}.mp4`, `${page}.webp`);
						},
					});
				}
	}
	if (!flags.takes && wanted(FACES))
		jobs.unshift({
			to: join(faces, "*.svg"),
			run: async (b, base) => {
				const tab = await open(b, base, "faces", "en");
				const drawn = await tab.evaluate(() =>
					[...document.querySelectorAll("[data-face]")].map((e) => [
						(e as HTMLElement).dataset.face!,
						e.innerHTML,
					]),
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
	const files: string[] = [];
	const site = await serve();
	const browser = await launch();
	const failed: string[] = [];
	try {
		// Three pages at a time: each is a WebKit process.
		const left = [...jobs];
		await Promise.all(
			Array.from({ length: 3 }, async () => {
				for (let job = left.shift(); job; job = left.shift())
					try {
						await job.run(browser, site.base);
						files.push(job.to);
						if (!flags.json) console.log(`✓ ${job.to}`);
					} catch (e) {
						failed.push(e instanceof Error ? e.message : String(e));
					}
			}),
		);
	} finally {
		await browser.close();
		await site.close();
	}
	if (!flags.out)
		record(
			media,
			files.filter((f) => f.startsWith(media) && !f.includes("*")),
		);
	if (flags.json) console.log(JSON.stringify({ files: files.sort(), failed }));
	else for (const f of failed) console.error(`✗ ${f}`);
	return failed.length ? 1 : 0;
}

process.exit(await main());
