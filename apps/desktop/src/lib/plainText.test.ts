// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { plainText } from "./plainText.ts";

test("a reply's markdown reads as one plain line in a one-line preview", () => {
	const reply =
		"## Done\n\n- fixed **the build** in `ci.yml`\n- see [the run](https://x/1)\n> all green\n```sh\nbun test\n```";
	expect(plainText(reply)).toBe("Done · fixed the build in ci.yml · see the run · all green · bun test");
});

// Seen in the sidebar on a real crew server: "## O que eu fiz\n\nLi src/app.ts…" read "O que eu fiz Li src/app.ts", a heading
// run into the sentence under it.
test("a block that does not end a sentence is set apart; a sentence and a soft wrap just continue", () => {
	expect(plainText("## O que eu fiz\n\nLi src/app.ts e o histórico recente.\nRodei os testes.")).toBe(
		"O que eu fiz · Li src/app.ts e o histórico recente. Rodei os testes.",
	);
	expect(plainText("Fixed it:\n- the build\n- the docs")).toBe("Fixed it: the build · the docs");
	expect(plainText("one paragraph\nsoft wrapped")).toBe("one paragraph soft wrapped");
});

test("text that only looks like markers mid-line is kept", () => {
	expect(plainText("3 - 1 = 2 and 2 * 3 = 6 #1")).toBe("3 - 1 = 2 and 2 * 3 = 6 #1");
});

// Seen in the chat's reply announcement and the sidebar: a sentence built around code lost its subject ("Alteração está em
// na working copy de (não commitado)"), and a preview cut inside a span kept a stray tick.
test("a code span keeps its text, closed or cut off by the preview's length limit", () => {
	expect(plainText("A alteração está em `src/app.ts` na working copy de `main` (não commitado).")).toBe(
		"A alteração está em src/app.ts na working copy de main (não commitado).",
	);
	expect(plainText("O comando falhou em `/var/lib/atlas/in")).toBe("O comando falhou em /var/lib/atlas/in");
});
