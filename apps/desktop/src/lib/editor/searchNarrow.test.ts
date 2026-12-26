// @ts-nocheck bun test runtime types are not part of the app tsconfig
// In a split about 370 px wide the find bar's Previous, Next, Select all and Close were outside the pane: its one row
// did not wrap. happy-dom lays nothing out, so this reads the styles the editor really applies to the row.
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { openSearchPanel } from "@codemirror/search";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { findPanel } from "./search.ts";

test("the find and replace rows wrap instead of pushing their buttons out of a narrow pane", () => {
	const view = new EditorView({ state: EditorState.create({ doc: "a", extensions: findPanel }) });
	document.body.append(view.dom);
	openSearchPanel(view);
	const rows = [...view.dom.querySelectorAll(".cm-find-row")];
	expect(rows.map((r) => getComputedStyle(r).flexWrap)).toEqual(["wrap", "wrap"]);
	// The fields give way first: a floor wider than what is left would still push the row out.
	for (const f of view.dom.querySelectorAll(".cm-find-row .cm-textfield"))
		expect(getComputedStyle(f).minWidth).toBe("0px");
	view.destroy();
	view.dom.remove();
});
