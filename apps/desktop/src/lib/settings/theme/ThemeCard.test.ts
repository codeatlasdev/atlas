// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const kit = await import("../../../../test/uiKit.ts");
await kit.installUiKit();
const { flushSync, mount, unmount } = await import("svelte");
const { default: ThemeCard } = await import("./ThemeCard.svelte");
const { themes } = await import("#lib/stores/theme.svelte.ts");

// Regression: picture 46, two themes were ticked and nothing on screen said which was for dark and which for light.
test("a ticked theme says in words which appearance it is picked for", () => {
	for (const appearance of ["dark", "light"]) {
		const theme = themes.list.find((t) => t.appearance === appearance);
		const target = document.createElement("div");
		const app = flushSync(() => mount(ThemeCard, { target, props: { theme, selected: true, tabindex: 0 } }));
		expect(target.querySelector(".meta").textContent).toContain(appearance === "dark" ? "Dark" : "Light");
		unmount(app);
	}
});
