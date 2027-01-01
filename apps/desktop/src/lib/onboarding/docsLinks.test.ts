// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../test/tauri.ts";
import { inLocale } from "../../../test/locale.ts";

// His request (P1057): the first run points at the documentation, in the language the app speaks.
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_, a) => (a?.cmd === "chat_models" ? { engines: {} } : {}),
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "Kbd", "Checkbox", "Spinner");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Welcome } = await import("./Welcome.svelte");
const { default: Checklist } = await import("./Checklist.svelte");
const { onboarding } = await import("./state.svelte.ts");

// Reduced motion: the card's fold transition has nothing to animate here.
const realMatchMedia = window.matchMedia;
afterAll(() => (window.matchMedia = realMatchMedia));
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	media: q,
	addEventListener() {},
	removeEventListener() {},
});

const docs = join(import.meta.dir, "../../../../../docs");

/** The docs page a link opens: its slug, after checking the page exists in that language. */
function page(a: Element | null, pt: boolean): string {
	const href = a?.getAttribute("href") ?? "";
	expect(a?.getAttribute("target")).toBe("_blank");
	const root = `https://atlas.codeatlas.com.br/${pt ? "pt-br/" : ""}docs/`;
	expect(href.startsWith(root), href).toBe(true);
	const slug = href.slice(root.length).replace(/\/$/, "");
	expect(existsSync(join(docs, pt ? "pt-BR" : "", `${slug}.md`)), href).toBe(true);
	return slug;
}

for (const locale of ["en", "pt-BR"]) {
	test(`${locale}: the first run links to the docs`, async () => {
		await inLocale(locale, () => {
			const target = document.createElement("div");
			document.body.append(target);
			const way = mount(Welcome, { target, props: { onfinish() {}, onskip() {} } });
			flushSync();
			expect(page(target.querySelector('a[href*="/docs/"]'), locale === "pt-BR")).toBe("getting-started");
			unmount(way);
			target.remove();
		});
	});

	test(`${locale}: the getting started checklist links to the docs`, async () => {
		await inLocale(locale, () => {
			onboarding.loaded = true;
			onboarding.state = { done: true, toured: true, checklist: { done: [], dismissed: false } };
			const target = document.createElement("div");
			document.body.append(target);
			const card = mount(Checklist, { target });
			flushSync();
			expect(page(document.querySelector('[data-testid="checklist"] a'), locale === "pt-BR")).toBe(
				"getting-started",
			);
			unmount(card);
			target.remove();
		});
	});
}
