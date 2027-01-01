// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { questionsOf } from "./thread.ts";

// omp asks with an HTML form: the question is the fieldset's legend, each `<label>` one option. The card's title was
// the first option ("Round half up") and the question itself was lost.
test("a form's choices are read under their question, not under the first option", () => {
	const html =
		'<form><fieldset><legend>Which rounding should the cart use?</legend><label><input type="radio" name="q" value="Round half up"> Round half up</label><label><input type="radio" name="q" value="Banker rounding"> Banker rounding</label></fieldset></form>';
	expect(questionsOf({ id: "a", kind: "question", tool: "ask", html })).toEqual([
		{
			id: "q",
			question: "Which rounding should the cart use?",
			options: [{ label: "Round half up" }, { label: "Banker rounding" }],
		},
	]);
});

test("a field of its own is asked with its label", () => {
	const html = '<form><label>Name <input type="text" name="n"></label></form>';
	expect(questionsOf({ id: "a", kind: "question", tool: "ask", html })[0].question).toBe("Name");
});
