// @ts-nocheck bun test runtime types are not part of the app tsconfig
// "Format document" from the page: what it asks the backend for and what it does with the reply, which is the
// command's real shape (a string, or a rejection with a string). The formatting itself: cmds/format.rs.
import { beforeEach, expect, test } from "bun:test";
import { indentUnit } from "@codemirror/language";
import { EditorState } from "@codemirror/state";
import { tauriMock } from "../../../test/tauri.ts";

const EDITORCONFIG =
	"root = true\n[*]\nindent_style = tab\nmax_line_length = 100\ninsert_final_newline = false\n";
let calls: Record<string, unknown>[] = [];
let reply: (args) => Promise<string>;
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "format_document") {
			calls.push(args);
			return reply(args);
		}
		if (cmd === "host_call" && args.cmd === "fs_read" && args.args.path === "/w/.editorconfig")
			return { data: btoa(EDITORCONFIG), truncated: false };
		throw "not found";
	},
}));

const { formatActive } = await import("./formatAction.ts");
const { editorFiles } = await import("#lib/symbols.ts");

function editor(path: string, doc: string) {
	const view = {
		state: EditorState.create({ doc, extensions: indentUnit.of("  ") }),
		dispatch(spec) {
			this.state = this.state.update(spec).state;
		},
	};
	editorFiles.set(view, { root: "/w", path });
	return view;
}

beforeEach(() => {
	calls = [];
});

test("sends the text with the .editorconfig style and applies the reply", async () => {
	reply = async () => "const a = 1;";
	const view = editor("src/a.ts", "const a=1");
	expect(await formatActive(view)).toBe(true);
	expect(calls).toEqual([
		{ text: "const a=1", lang: "typescript", style: { indent: "\t", finalNewline: false, width: 100 } },
	]);
	expect(view.state.doc.toString()).toBe("const a = 1;");
});

test("a syntax error leaves the text untouched", async () => {
	reply = async () => Promise.reject("1:7: expected an expression");
	const view = editor("a.ts", "const =");
	expect(await formatActive(view)).toBe(false);
	expect(view.state.doc.toString()).toBe("const =");
});

test("an edit made while the formatter ran is not overwritten", async () => {
	const view = editor("a.ts", "const a=1");
	reply = async () => {
		view.dispatch({ changes: { from: 0, insert: "// new\n" } });
		return "const a = 1;\n";
	};
	expect(await formatActive(view)).toBe(false);
	expect(view.state.doc.toString()).toBe("// new\nconst a=1");
});
