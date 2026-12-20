// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Tests run in the base language; one that needs another renders inside `inLocale` and gets the previous one back. The
 * kit's own strings follow, as they do in the app (`hooks.client.ts` wires `followLocale` to the kit's `setLocale`).
 */
import { appLocale, setAppLocale } from "#lib/i18n/locale.svelte.ts";

export async function inLocale<T>(tag: "en" | "pt-BR", fn: () => T | Promise<T>): Promise<T> {
	const { realKitModule } = await import("./uiKit.ts");
	const { setLocale: setKitLocale } = await realKitModule("i18n/state.svelte.js");
	const before = appLocale();
	setAppLocale(tag);
	setKitLocale(tag);
	try {
		return await fn();
	} finally {
		setAppLocale(before);
		setKitLocale(before);
	}
}
