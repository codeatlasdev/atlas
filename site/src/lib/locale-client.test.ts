// @ts-nocheck bun test runtime types are not part of the site tsconfig
import { describe, expect, test } from "bun:test";

// The browser reads the language of a script-rendered string (burger label) from <html lang>. This runs the REAL compiled Paraglide
// runtime and the real strategy against a fake document, in the order the strategy list runs them (globalVariable, custom-htmlLang).
// It needs `bun run i18n:compile` first (`bun run check` does it).
//
// A fresh process on purpose: Paraglide keeps the first locale it resolves in a module variable that "globalVariable" reads before
// the page's <html lang>. `bun test` shares one module cache across files, so any test file that rendered a message first (the
// channel and rich-text tests do) would have pinned "en" before this one ran. A browser page starts with that variable empty.
function inFreshProcess(htmlLang: string) {
	const script = `
		globalThis.window = { location: { href: "https://atlas.codeatlas.com.br/pt-br/docs/x/" } };
		globalThis.document = { documentElement: { lang: ${JSON.stringify(htmlLang)} } };
		await import("./locale-client");
		const { m } = await import("./paraglide/messages.js");
		const { getLocale } = await import("./paraglide/runtime.js");
		console.log(JSON.stringify({
			locale: getLocale(),
			open: m.nav_menu_open(),
			close: m.nav_menu_close(),
			explicitEn: m.nav_menu_open({}, { locale: "en" }),
		}));
	`;
	const run = Bun.spawnSync([process.execPath, "-e", script], { cwd: import.meta.dir });
	expect(run.stderr.toString()).toBe("");
	expect(run.exitCode).toBe(0);
	return JSON.parse(run.stdout.toString());
}

describe("client strategy: the page's <html lang> is the locale", () => {
	test("a pt-BR page renders pt-BR strings, from the same catalog the server rendered", () => {
		const out = inFreshProcess("pt-BR");
		expect(out.locale).toBe("pt-BR");
		expect(out.open).toBe("Abrir menu");
		expect(out.close).toBe("Fechar menu");
	});
	test("an explicit locale option still wins (the 404 page renders both languages that way)", () => {
		expect(inFreshProcess("pt-BR").explicitEn).toBe("Open menu");
	});
	test("an English page renders English strings", () => {
		const out = inFreshProcess("en");
		expect(out.locale).toBe("en");
		expect(out.open).toBe("Open menu");
	});
});
