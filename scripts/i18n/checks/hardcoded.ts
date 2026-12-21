// Hardcoded user-facing text, as four ratchets (rule `hardcoded`): Svelte templates (apps/desktop, site), the format
// strings of println!/bail!/anyhow! in the user-facing crates, the rest of Rust's UI text (native menus and
// notifications, `.context("..")`, ratatui spans), and the Dart of the phone app (apps/mobile/lib). New offenders fail; see ratchets.ts and i18n/README.md.
import { DART, RUST, RUST_UI, SVELTE, runRatchet } from "../ratchets.ts";
import type { Checker } from "../types.ts";

const checker: Checker = {
	name: "hardcoded",
	async run(ctx) {
		return [...runRatchet(ctx, SVELTE), ...runRatchet(ctx, RUST), ...runRatchet(ctx, RUST_UI), ...runRatchet(ctx, DART)];
	},
};

export default checker;
