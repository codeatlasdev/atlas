/** Owns: reading a command line as plain words, for the approval cards of the project chat and the crew. Pure. */

/** Characters that make an unquoted word more than a literal (expansion, chaining, redirection, comments). */
const SHELL_SPECIAL = "&;|<>()$`*?[{}!";

/**
 * The words of a command line, or null when it is anything but plain words: an unquoted operator, expansion or glob, a
 * leading `~` or `#`, a line break, an unterminated quote, `$` or a backtick inside double quotes.
 */
export function shellWords(command: string): string[] | null {
	const words: string[] = [];
	let cur = "";
	let inWord = false;
	for (let i = 0; i < command.length; i++) {
		const c = command[i];
		if (c === "\n" || c === "\r") return null;
		if (c === " " || c === "\t") {
			if (inWord) words.push(cur);
			cur = "";
			inWord = false;
		} else if (c === "'") {
			const end = command.indexOf("'", i + 1);
			if (end < 0) return null;
			cur += command.slice(i + 1, end);
			inWord = true;
			i = end;
		} else if (c === '"') {
			let j = i + 1;
			for (; j < command.length && command[j] !== '"'; j++) {
				if ("$`\\!".includes(command[j])) return null;
				cur += command[j];
			}
			if (j >= command.length) return null;
			inWord = true;
			i = j;
		} else if (c === "\\") {
			if (i + 1 >= command.length || command[i + 1] === "\n") return null;
			cur += command[++i];
			inWord = true;
		} else if (SHELL_SPECIAL.includes(c) || (!inWord && (c === "~" || c === "#"))) {
			return null;
		} else {
			cur += c;
			inWord = true;
		}
	}
	if (inWord) words.push(cur);
	return words;
}
