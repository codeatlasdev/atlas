// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The one mock of `@codeatlasdev/ui` for the suites that stub `document` and the runes by hand (hostCall,
 * hostErrors, workspace): the real kit builds its stores at import time and would throw under that stub, and those
 * suites only need `toast`. Component tests (Tip, kitOverlays) get real components through `useRealKit` /
 * `realKitComponent`, which extend this same module instead of replacing it.
 */
import { afterAll } from "bun:test";
import { realKitExports, stubKit } from "./mockModule.ts";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";

// A module mock is process-wide and the last `mock.module` of the specifier wins, so within one file the stubs and the
// real components are ONE module that every call extends: a suite that asks for a real `Tooltip` must not take `toast`
// away from a suite that shares its file. Across files it is undone (#857): a stub kit left behind made the status-bar
// test render nothing when an editor suite happened to run before it.
const KIT_COMPONENTS = [
	"Button",
	"ButtonGroup",
	"Dialog",
	"Drawer",
	"Tooltip",
	"IconButton",
	"Spinner",
	"Kbd",
	"Select",
	"Switch",
	"Checkbox",
	"Chip",
	"DropdownMenu",
	"DropdownMenuItem",
	"DropdownMenuSeparator",
	"DropdownMenuLabel",
	// The crewmate's menu (Mode submenu, right-click): every suite that mounts a crew row or the chat header imports them.
	"DropdownMenuRadioGroup",
	"DropdownMenuRadioItem",
	"DropdownMenuSub",
	"DropdownMenuSubTrigger",
	"ContextMenu",
	"NotificationBell",
	"Skeleton",
	"SchemeAsset",
	"Popover",
	"CopyButton",
	// Settings → Mobile (MobileSettings.test.ts): every name the pane imports must exist in whichever mock comes first.
	"Alert",
	"Collapsible",
	"Progress",
	"SettingItem",
	"TextField",
	// Source Control (commit box) and Settings → Updates (channel cards).
	"TextArea",
	"SegmentedControl",
	"Skeleton",
	// The notifications bell (InboxBell.test.ts) and the Pull request tab (PrTab.test.ts).
	"Badge",
	"StatusChip",
	// The connect step's SSH host picker (and the model picker): the Combobox.
	"Combobox",
	// A crew server's settings page (AppSettings nav) and the number and time fields of the rows it holds.
	"AppSettings",
	"NumberField",
	"RadioGroup",
	"ChipGroup",
	"ColorPicker",
	"TimeField",
	"Time",
	"EmptyState",
	// The look editor's tabs (crew profile and recruit offer mount the editor).
	"Tabs",
	"TabsList",
	"TabsTrigger",
	"TabsContent",
	// The automation dialog's reply window (AutomationFields.queued.test.ts mounts the fields).
	"NumberField",
];
const Stub = () => {};
const kit = {
	// The corner draws the queue (`KitToasts`): the real one always has it, empty at rest.
	toast: { items: [], error() {}, info() {}, success() {} },
	// The shell store reads the theme from it at import time (steadyMotionProject.test.ts mounts sidebar rows).
	colorScheme: { preset: "", setPreset() {} },
	...Object.fromEntries(KIT_COMPONENTS.map((n) => [n, Stub])),
};
const base = { ...kit };
// The stub and the real components a file asked for end with the file: the next one starts from `base`, and the real
// kit comes back (test/mockModule.ts).
const publish = async () => {
	// The corner column asks the real layer stack which dialog is on top (`cornerLayers.ts`): it is a store, not a component.
	kit.layers = (await realKitExports())?.layers ?? { modalOpen: false, blocks: () => false };
	// ⌘W asks the same stack to close its top layer first.
	kit.dismissTopLayer = (await realKitExports())?.dismissTopLayer ?? (() => false);
	await stubKit(() => ({ ...kit }));
	afterAll(() => {
		for (const k of Object.keys(kit)) delete kit[k];
		Object.assign(kit, base);
	});
};

export async function installUiKit() {
	// Every export a component in these suites' import graphs names (Tip's Tooltip, ErrorPanel's Button, …) must exist,
	// or an unrelated file that loads later in the run fails with "Export named 'X' not found": a stub component each.
	await publish();
}

/**
 * A real kit component, loaded by its file under the package (`dist/components/<Name>/<Name>.svelte`) so a
 * `mock.module("@codeatlasdev/ui")` elsewhere in the run, which replaces the package entry, cannot replace it.
 * A sub-component that shares its parent's folder is `Dir/Name` (`DropdownMenu/DropdownMenuItem`); its export is `Name`.
 */
export async function realKitComponent(name) {
	// From the kit as it was before any stub: a component an earlier file already loaded (BehaviourCard mounts a real
	// `Button`) is rewritten in place into the stub by the next stub of the entry, and its path would then give the stub
	// back (#1184: BrowsersRow rendered no buttons after behaviourMcp.test.ts in the same process).
	const real = (await realKitExports())?.[name.split("/").pop()];
	if (real) return real;
	return (await import(realKitPath(name))).default;
}

/** The file of a kit component (`Name` or `Dir/Name`) under the installed package. */
export function realKitPath(name) {
	const root = dirname(createRequire(import.meta.url).resolve("@codeatlasdev/ui/package.json"));
	const [dir, file = dir] = name.split("/");
	return join(root, "dist/components", dir, `${file}.svelte`);
}

/**
 * Point `@codeatlasdev/ui` at real kit components for the current file (a later `mock.module` of the same specifier
 * wins), for a component test whose subject imports from the package entry (`Tip` imports `Tooltip`).
 */
export async function useRealKit(...names) {
	Object.assign(
		kit,
		Object.fromEntries(
			await Promise.all(names.map(async (n) => [n.split("/").pop(), await realKitComponent(n)])),
		),
	);
	await publish();
}

/** A real kit module by its path under `dist/` (plain `.js`: no component, no store), same reason as `realKitComponent`. */
export async function realKitModule(path) {
	const root = dirname(createRequire(import.meta.url).resolve("@codeatlasdev/ui/package.json"));
	return import(join(root, "dist", path));
}
