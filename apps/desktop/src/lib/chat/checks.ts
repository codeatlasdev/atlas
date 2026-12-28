/**
 * Owns: which commands of a turn are checks, and how each ended. Only an explicit list counts (tests, lint, typecheck,
 * build of the common tools and of package scripts), and pass or fail comes only from the call's own result: a command
 * whose exit status is not the check's (piped, `;`, followed by something else) is listed with no verdict. Pure.
 */
import type { ToolItem } from "./model.ts";
import { categoryOf } from "./tools.ts";

export interface Check {
	command: string;
	result: "passed" | "failed" | "unknown";
}

const SCRIPT = /^(test|lint|typecheck|type-check|check|build)(:[\w:.-]+)?$/;
/** Flags that make a check tool print something and check nothing. */
const ASKS = new Set([
	"--help",
	"-h",
	"--version",
	"-V",
	"--list",
	"--collect-only",
	"--init",
	"--print-config",
]);
/** Steps that only set up where a check runs. */
const SETUP = new Set(["cd", "export", "set", "source", "."]);
const TOOLS = new Set(["tsc", "eslint", "vitest", "jest", "pytest", "mypy", "svelte-check"]);
const SUB: Record<string, string[]> = {
	cargo: ["test", "clippy", "build", "check", "nextest"],
	go: ["test", "vet", "build"],
	flutter: ["test", "analyze", "build"],
	dart: ["test", "analyze"],
	deno: ["test", "lint", "check"],
	ruff: ["check"],
	biome: ["check", "lint", "ci"],
	make: ["test", "lint", "typecheck", "build", "check"],
	gradlew: ["test", "build", "lint", "check"],
};

interface Segment {
	words: string[];
	/** The operator before it. */
	after: string;
}

/** The command as the shell would cut it: quotes keep operators inside them; redirections are dropped. */
function segments(command: string): Segment[] | null {
	const out: Segment[] = [{ words: [], after: "" }];
	let word = "";
	let quoted = false;
	let skip = false;
	const end = () => {
		if (!word && !quoted) return;
		if (skip) skip = false;
		else out.at(-1)!.words.push(word);
		word = "";
		quoted = false;
	};
	for (let i = 0; i < command.length; i++) {
		const c = command[i]!;
		if (c === "'" || c === '"') {
			const close = command.indexOf(c, i + 1);
			if (close < 0) return null;
			word += command.slice(i + 1, close);
			quoted = true;
			i = close;
		} else if (c === "\\") word += command[++i] ?? "";
		else if (c === " " || c === "\t") end();
		else if (c === ">" || c === "<" || (c === "&" && command[i + 1] === ">")) {
			// A here-document feeds text that is not commands.
			if (command.startsWith("<<", i)) return null;
			if (/^\d$/.test(word)) word = "";
			end();
			while (">&<".includes(command[i + 1] ?? "\0")) i++;
			skip = true;
		} else if (c === "|" || c === "&" || c === ";" || c === "\n") {
			end();
			const two = command[i + 1] === c && (c === "|" || c === "&");
			if (two) i++;
			if (out.at(-1)!.words.length) out.push({ words: [], after: two ? c + c : c });
		} else word += c;
	}
	end();
	return out.filter((s) => s.words.length);
}

/** Without the assignments and wrappers in front of the program. */
function bare(words: string[]): string[] {
	let i = 0;
	while (i < words.length) {
		const w = words[i]!;
		if (/^\w+=/.test(w) || w === "env" || w === "time") i++;
		else if (w === "timeout") i += 2;
		else break;
	}
	return words.slice(i);
}

function isCheck(words: string[]): boolean {
	const [first, ...rest] = bare(words);
	if (!first || rest.some((a) => ASKS.has(a))) return false;
	const program = first.split("/").pop()!;
	const args = rest.filter((a) => !a.startsWith("-"));
	if (program === "bun" || program === "npm" || program === "pnpm" || program === "yarn") {
		const at = args[0] === "run" ? 1 : 0;
		const script = args[at];
		if (script === "exec" || script === "x") return isCheck(args.slice(at + 1));
		return !!script && (SCRIPT.test(script) || TOOLS.has(script));
	}
	if (program === "bunx" || program === "npx")
		return isCheck(rest.slice(rest.findIndex((a) => a[0] !== "-")));
	if (program === "python" || program === "python3") return rest[0] === "-m" && isCheck(rest.slice(1));
	if (TOOLS.has(program)) return true;
	return !!args[0] && (SUB[program]?.includes(args[0]) ?? false);
}

/** The checks a command line runs, and whether its exit status is theirs. */
export function checkOf(command: string): { command: string; exact: boolean } | undefined {
	const parts = segments(command.trim());
	if (!parts?.length) return;
	const [shell, flag, script] = parts[0]!.words;
	if (parts.length === 1 && /(^|\/)(ba|z)?sh$/.test(shell!) && /^-l?c$/.test(flag ?? "") && script)
		return checkOf(script);
	const ran: string[] = [];
	let exact = true;
	for (const part of parts) {
		// What follows `||` runs only when something failed: nothing shows that it did.
		if (part.after === "||") {
			exact = false;
			break;
		}
		if (part.after && part.after !== "&&") exact = false;
		if (isCheck(part.words)) ran.push(bare(part.words).join(" "));
		else if (!SETUP.has(part.words[0]!)) exact = false;
	}
	return ran.length ? { command: ran.join(" && "), exact } : undefined;
}

/** Each check once, as it last ended. */
export function checksOf(calls: Iterable<ToolItem>): Check[] {
	const by = new Map<string, Check>();
	for (const call of calls) {
		if (call.status === "running" || categoryOf(call.tool, call.verb) !== "run") continue;
		const said = call.input?.command;
		const found = checkOf(typeof said === "string" ? said : (call.summary ?? ""));
		if (!found) continue;
		// A call sent to the background ends before the command does.
		const exact = found.exact && call.input?.run_in_background !== true;
		const result =
			exact && call.status === "ok" ? "passed" : exact && call.status === "failed" ? "failed" : "unknown";
		by.delete(found.command);
		by.set(found.command, { command: found.command, result });
	}
	return [...by.values()];
}
