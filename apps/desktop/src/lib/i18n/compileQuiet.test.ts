// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Incident (2027-01-01): "Atlas could not display its window". The app was open from `desktop:dev` while tests ran in the
// same checkout. The tests compiled the messages without the pseudo-locale the dev server has, which rewrote every one
// of them, and Vite reloaded the page once per file: it never opened within its 30 seconds.
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { compiledKind, oneReloadPerCompile } from "../../../scripts/paraglide.ts";

test("a compile beside a dev server keeps the languages the dev server compiled", () => {
	const app = mkdtempSync(join(tmpdir(), "atlas-kind-"));
	try {
		expect(compiledKind(app)).toBe(false);
		mkdirSync(join(app, "src/lib/paraglide"), { recursive: true });
		writeFileSync(
			join(app, "src/lib/paraglide/runtime.js"),
			'export const locales = ["en", "pt-BR", "en-XA"];',
		);
		expect(compiledKind(app)).toBe(true);
	} finally {
		rmSync(app, { recursive: true, force: true });
	}
});

test("thousands of messages written at once reload the page once; any other file is Vite's own business", async () => {
	const sent = [];
	const plugin = oneReloadPerCompile(20);
	const env = { environment: { name: "client", hot: { send: (p) => sent.push(p) } } };
	const change = (file) => plugin.hotUpdate.handler.call(env, { file });
	const messages = new URL("../paraglide/messages/", import.meta.url).pathname;
	for (let i = 0; i < 3000; i++) expect(change(`${messages}m${i}.js`)).toEqual([]);
	expect(change(new URL("../chat/Chat.svelte", import.meta.url).pathname)).toBeUndefined();
	expect(sent).toEqual([]);
	await Bun.sleep(60);
	expect(sent).toEqual([{ type: "full-reload" }]);
});
