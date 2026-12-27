// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Regression (#1531): a row's "…" button shows on hover only, and it is what its menu hangs from. Hidden while the
 * menu was open, the menu was placed against nothing, its top outside the window. The components' own styles, in WebKit.
 */
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { compile } from "svelte/compiler";

/** A component's compiled styles and the class that scopes them. */
function styles(file: string) {
	const { code } = compile(readFileSync(join(import.meta.dir, file), "utf8"), { filename: file }).css!;
	return { code, scope: code.match(/svelte-[a-z0-9]+/)![0] };
}

describe.skipIf(process.platform !== "darwin")("the button a row's menu hangs from", () => {
	test("stays on the page while its menu is open, and only then without the pointer", async () => {
		const sidebar = styles("../Sidebar.svelte");
		const rows = { project: styles("ProjectHead.svelte"), item: styles("WorktreeRow.svelte") };
		const row = ([name, { scope }]) =>
			["true", "false"]
				.map(
					(open) =>
						`<div class="${name} ${scope}"><button id="${name}-${open}" class="hover-btn" aria-expanded="${open}">…</button></div>`,
				)
				.join("");
		const page = `<style>${[sidebar, ...Object.values(rows)].map((s) => s.code).join("\n")}</style>
			<div class="list ${sidebar.scope}">${Object.entries(rows).map(row).join("")}</div>`;
		await using view = new Bun.WebView({ width: 400, height: 300, backend: "webkit" });
		await view.navigate(`data:text/html;charset=utf-8,${encodeURIComponent(page)}`);
		const shown = await view.evaluate(
			`Object.fromEntries([...document.querySelectorAll("button")].map((b) => [b.id, b.getClientRects().length > 0]))`,
		);
		expect(shown).toEqual({
			"project-true": true,
			"project-false": false,
			"item-true": true,
			"item-false": false,
		});
	});
});
