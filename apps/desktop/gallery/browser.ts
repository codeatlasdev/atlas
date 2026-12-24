/** The browser the gallery drives: headless WebKit. No other file of the gallery knows which library drives it. */
import { webkit } from "playwright-core";

/** An element of the page. */
export interface Handle {
	evaluate<R>(read: (element: HTMLElement) => R): Promise<R>;
	click(timeoutMs?: number): Promise<void>;
	fill(text: string): Promise<void>;
	press(key: string): Promise<void>;
}

/** A page of its own: no storage or globals shared with another. */
export interface Tab {
	goto(url: string): Promise<void>;
	waitForGlobal(name: string, timeoutMs: number): Promise<void>;
	/** Runs in the page; the argument and the result travel as JSON. */
	evaluate<R>(read: () => R): Promise<Awaited<R>>;
	evaluate<R, A>(read: (arg: A) => R, arg: A): Promise<Awaited<R>>;
	/** The element the page's function picks, or null. */
	element<A>(pick: (arg: A) => unknown, arg: A): Promise<Handle | null>;
	press(key: string): Promise<void>;
	/** Console errors and uncaught errors, as text with their stack. */
	onError(report: (text: Promise<string>) => void): void;
	screenshot(path: string): Promise<void>;
	close(): Promise<void>;
}

export interface Browser {
	open(size: { width: number; height: number }): Promise<Tab>;
	close(): Promise<void>;
}

export async function launch(): Promise<Browser> {
	const browser = await webkit.launch();
	return {
		close: () => browser.close(),
		async open(viewport) {
			const context = await browser.newContext({ viewport, colorScheme: "dark" });
			const page = await context.newPage();
			return {
				goto: async (url) => void (await page.goto(url)),
				waitForGlobal: async (name, timeout) =>
					void (await page.waitForFunction((n) => n in window, name, { timeout })),
				evaluate: <R, A>(read: (arg: A) => R, arg?: A) => page.evaluate(read as never, arg as never),
				async element(pick, arg) {
					const handle = (
						await page.evaluateHandle(pick as (arg: unknown) => Node, arg as unknown)
					).asElement();
					if (!handle) return null;
					return {
						evaluate: (read) => handle.evaluate(read as never) as never,
						click: (timeout) => handle.click({ timeout }),
						fill: (text) => handle.fill(text),
						press: (key) => handle.press(key),
					};
				},
				press: (key) => page.keyboard.press(key),
				onError(report) {
					page.on("pageerror", (e) => report(Promise.resolve(e.stack ?? e.message)));
					page.on("console", (m) => {
						if (m.type() !== "error") return;
						// An Error object's own text is empty in WebKit: ask the page for it.
						const args = m
							.args()
							.map((a) =>
								a
									.evaluate((v) => (v instanceof Error ? `${v.message}\n${v.stack}` : String(v)))
									.catch(() => m.text()),
							);
						report(Promise.all(args).then((t) => t.join(" ") || m.text()));
					});
				},
				screenshot: async (path) => void (await page.screenshot({ path })),
				close: () => context.close(),
			};
		},
	};
}
