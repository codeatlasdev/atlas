// The built-in agent list is only crates/atlas-core/data/agents.json; `bun run rules` (agent-id-list) refuses a copy in
// Rust, TS, Svelte and Dart. The installers are shell and PowerShell, which the rules do not parse.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const ROOT = join(import.meta.dir, "..");

// The installers cannot read the registry, so they must not name agents at all: `atlas setup` does.
const INSTALLERS = ["site/public/install.sh", "site/public/install.ps1"];
const WORD = /(?<![\w./-])(omp|claude(?:-code)?|codex|opencode)(?![\w-])/gi;
/** Two or more different agents named on one line, in any shape a shell list takes. */
const names = (line: string) => new Set([...line.matchAll(WORD)].map((m) => m[1]!.toLowerCase().replace("-code", ""))).size > 1;

test("no installer types a list of agents", () => {
	const hits = INSTALLERS.flatMap((f) => readFileSync(join(ROOT, f), "utf8").split("\n").flatMap((line, i) => (names(line) ? [`${f}:${i + 1}: ${line.trim()}`] : [])));
	expect(hits, "the installers must leave agent names to `atlas setup` (crates/atlas-core/data/agents.json)").toEqual([]);
});

test("the installer guard catches shell lists and spares paths", () => {
	for (const bad of ['AGENTS="omp:omp claude-code:claude codex:codex"', "for a in claude codex; do", "wire an agent: omp | claude-code | codex", "(omp, Claude Code, Codex)"]) expect(names(bad), bad).toBe(true);
	for (const ok of ["omp:omp", "claude-code:claude", "cat ~/.claude/x ~/.codex/y", "curl https://claude.ai/i.sh | omp"]) expect(names(ok), ok).toBe(false);
});
