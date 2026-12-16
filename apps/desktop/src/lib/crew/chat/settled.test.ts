// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { replyLine } from "./settled.ts";

// Regression (dogfood B9): "Dora replied: Removeu de O que mudou: Arquivo agora contém apenas JavaScript válido: função e
// Alteração está em na working copy de (não commitado)". hostd's `spoken` is the reply made for a voice (code spans and
// file names dropped), and it was preferred to the reply the person can read.
test("the announced line keeps what the reply says in code, not hostd's spoken version of it", () => {
	const line = replyLine({
		id: "t",
		state: "done",
		result: "Removi `legacy_mode` de `src/config.ts`. A alteração está na working copy.",
		spoken: "Removi de. A alteração está na working copy.",
	});
	expect(line).toBe("Removi legacy_mode de src/config.ts. A alteração está na working copy.");
});

test("a task with no reply text falls back to its spoken line, and a long reply is cut with an ellipsis", () => {
	expect(replyLine({ id: "t", state: "done", spoken: "Pronto." })).toBe("Pronto.");
	const long = replyLine({ id: "t", state: "done", result: "palavra ".repeat(100) });
	expect(long.endsWith("...")).toBe(true);
	expect(long.length).toBeLessThanOrEqual(283);
});
