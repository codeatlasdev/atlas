// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Defect: nothing applied a `workspace/applyEdit` a language server asked for, so every code action that works through a
// command was answered `applied: false`, changed nothing and said nothing (the command's own failure was swallowed too).
import { beforeEach, expect, test } from "bun:test";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { tauriMock } from "../../../test/tauri.ts";
import { mockModule } from "../../../test/mockModule.ts";
import { b64encode } from "#lib/b64.ts";

const toasts: string[] = [];
await mockModule("@codeatlasdev/ui", () => ({
	toast: { error: (t: string) => toasts.push(t), info() {}, success() {} },
}));

const handlers: Record<string, (e: { payload: unknown }) => void> = {};
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, handler) => ((handlers[name] = handler), () => {}),
}));

let files: Record<string, { text: string; truncated?: boolean }>;
let writes: string[];
let results: { id: string; applied: boolean }[];
let answered: () => void;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (_cmd, { cmd, args }) => {
		if (cmd === "lsp_status") return { servers: [] };
		if (cmd === "fs_read")
			return { data: b64encode(files[args.path].text), truncated: !!files[args.path].truncated };
		if (cmd === "fs_write") {
			if (args.path === "/p/locked.ts") throw new Error("Permission denied (os error 13)");
			writes.push(args.path);
			return null;
		}
		if (cmd === "lsp_apply_edit_result") {
			results.push(args);
			answered();
		}
		return null;
	},
}));

const { startLspEvents } = await import("#lib/lsp/client.svelte.ts");
const { setEditorResolver } = await import("#lib/lsp/apply.ts");
const { runCodeAction } = await import("#lib/lsp/actions.ts");
const { lspEnv } = await import("#lib/lsp/context.ts");

beforeEach(() => {
	toasts.length = 0;
	writes = [];
	results = [];
	files = {};
	setEditorResolver(() => undefined);
});

/** The push hostd sends for a server's `workspace/applyEdit` (crates/atlas-host/src/lsp.rs), and the answer to it. */
async function serverAsks(path: string) {
	const answer = Promise.withResolvers<void>();
	answered = answer.resolve;
	startLspEvents();
	handlers["host://event"]({
		payload: {
			ev: "lsp_apply_edit",
			id: "1-0",
			edit: {
				changes: {
					[`file://${path}`]: [
						{
							range: { start: { line: 0, character: 6 }, end: { line: 0, character: 7 } },
							newText: "b",
						},
					],
				},
			},
		},
	});
	await answer.promise;
}

test("a server's edit changes the open document and is answered as applied", async () => {
	const view = new EditorView({ state: EditorState.create({ doc: "const a = 1;\n" }) });
	setEditorResolver((p) => (p === "/p/a.ts" ? view : undefined));
	await serverAsks("/p/a.ts");
	expect(view.state.doc.toString()).toBe("const b = 1;\n");
	expect(results).toEqual([{ id: "1-0", applied: true }]);
	expect(toasts).toEqual([]);
	view.destroy();
});

test("an edit that cannot be written is answered as not applied, and the person is told why", async () => {
	files["/p/locked.ts"] = { text: "const a = 1;\n" };
	await serverAsks("/p/locked.ts");
	expect(results).toEqual([{ id: "1-0", applied: false }]);
	expect(toasts).toEqual([expect.stringContaining("Permission denied")]);
});

test("a file too large to read whole is not rewritten from its first part", async () => {
	files["/p/big.ts"] = { text: "const a = 1;\n", truncated: true };
	await serverAsks("/p/big.ts");
	expect(writes).toEqual([]);
	expect(results).toEqual([{ id: "1-0", applied: false }]);
	expect(toasts).toHaveLength(1);
});

test("a code action whose command fails says so", async () => {
	const doc = {
		open: true,
		caps: {},
		path: "/p/a.ts",
		request: async () => {
			throw new Error("organize imports crashed");
		},
	};
	const view = new EditorView({ state: EditorState.create({ extensions: [lspEnv.of({ doc })] }) });
	await runCodeAction(view, { title: "Organize imports", command: { title: "x", command: "organize" } });
	expect(toasts).toEqual(["Organize imports failed: organize imports crashed"]);
	view.destroy();
});
