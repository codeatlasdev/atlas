// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The picture tells the state: with the words covered, two situations must not look the same.
import { expect, test } from "bun:test";
import { SCENES } from "./scenes.ts";

test("no two scenes share the drawing of their subject", () => {
	const seen = new Map<string, string>();
	const twins: string[] = [];
	for (const [name, scene] of Object.entries(SCENES)) {
		// The small mark is the subject alone, so it is the subject (and its colour) that has to differ.
		const look = JSON.stringify([scene.subject, "tone" in scene ? scene.tone : "accent"]);
		const other = seen.get(look);
		if (other) twins.push(`${other} = ${name}`);
		seen.set(look, name);
	}
	expect(twins).toEqual([]);
});
