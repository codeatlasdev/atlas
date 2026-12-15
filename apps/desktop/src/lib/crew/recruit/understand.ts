/**
 * Owns: reading a recruit answer the way a person wrote it. The conversation asks one thing at a time, but people answer
 * in sentences ("você é o Carlos e vai revisar os PRs do /srv/work/shop", "call yourself Ada"): this pulls out the name,
 * the job and the project a sentence gives, in English and Portuguese, so an answer is understood instead of refused.
 * Deterministic and local on purpose: the crew server is seconds away over SSH and an answer must not wait for a model.
 */

/** What one answer says. Every field is absent when the answer does not say it. */
export interface Understood {
	name?: string;
	role?: string;
	project?: string;
}

/** A git URL (https, ssh, git or scp-style) or an absolute folder, anywhere in the text. */
const PROJECT = /(?:^|\s)((?:https?|git|ssh):\/\/\S+|[\w.-]+@[\w.-]+:[\w./~-]+|\/[\w./~-]+)/;

/**
 * The phrases that introduce a name. Each captures what follows; the name is then cut at the first clause break.
 * "o"/"a"/"the" after the verb is an article, not part of the name ("você é o Carlos").
 */
const NAME_INTROS: RegExp[] = [
	// pt: você é (o) X, vc vai ser X, tu és X, você se chama X, seu nome é/será X, pode se chamar X
	/\b(?:voc[eê]|vc|tu|ce)\s+(?:[eé]|eh|és|es|ser[aá]|vai\s+ser|se\s+chama(?:r[aá])?|chama)\s+(?:(?:o|a)\s+)?(.+)/i,
	/\b(?:seu|teu)\s+nome\s+(?:[eé]|eh|ser[aá]|vai\s+ser)\s+(?:(?:o|a)\s+)?(.+)/i,
	/\b(?:pode\s+)?(?:se\s+)?chamar?(?:-se)?\s+(?:de\s+)?(?:(?:o|a)\s+)?(.+)/i,
	/\b(?:te\s+chamo|vou\s+te\s+chamar)\s+(?:de\s+)?(.+)/i,
	/\bnome\s*[:=]\s*(.+)/i,
	// en: you are / you're / you'll be X, your name is X, call yourself X, I'll call you X, name: X
	/\b(?:you\s+are|you're|youre|you\s+will\s+be|you'll\s+be)\s+(?:(?:the|a)\s+)?(.+)/i,
	/\byour\s+name\s+(?:is|will\s+be)\s+(.+)/i,
	/\b(?:call\s+yourself|i'?ll\s+call\s+you|i\s+will\s+call\s+you|call\s+you|named|name\s+is)\s+(.+)/i,
];

/** Where a name ends: a clause that starts saying what the crewmate does. */
const NAME_END =
	/\s*(?:[,;:.!?]|\s(?:e|and|que|who|which|pra|para|to|will|vai|irá|ira|cuida|cuidar|faz|fazer|do|da|de|no|na|on|for|in)\s)/i;

/** The phrases that introduce the job, after a name or alone. */
const ROLE_INTROS: RegExp[] = [
	/\b(?:e|que)\s+(?:vai|irá|ira|deve|precisa)\s+(.+)/i,
	/\b(?:vai|irá|ira)\s+(.+)/i,
	/\b(?:seu|teu)\s+trabalho\s+(?:[eé]|ser[aá])\s+(.+)/i,
	/\b(?:and|who)\s+(?:will|should|must|is\s+going\s+to)\s+(.+)/i,
	/\byour\s+job\s+(?:is|will\s+be)\s+(?:to\s+)?(.+)/i,
	/\b(?:will|should)\s+(.+)/i,
];

const capitalize = (s: string): string => (s ? s[0].toLocaleUpperCase() + s.slice(1) : s);

/** A name as a person writes it: at most four words, each word's first letter up, no closing punctuation. */
function cleanName(raw: string): string | undefined {
	const words = raw
		.replace(/["'“”‘’«»]/g, "")
		.trim()
		.split(/\s+/)
		.filter(Boolean)
		.slice(0, 4);
	const name = words
		.map(capitalize)
		.join(" ")
		.replace(/[.!?]+$/, "");
	return name || undefined;
}

/** A job as a sentence: its own first letter up, no trailing period, the project path taken out when it was in it. */
function cleanRole(raw: string, project?: string): string | undefined {
	let role = project ? raw.replace(project, "") : raw;
	role = role
		.replace(/\s+(?:do|da|de|no|na|em|in|on|of|at)\s*$/i, "")
		.replace(/[\s.!?,;]+$/, "")
		.trim();
	return role ? capitalize(role) : undefined;
}

/** Whether `text` is just a name: one to three words, nothing that reads as a sentence. */
function bareName(text: string): boolean {
	const words = text.trim().split(/\s+/);
	return words.length <= 3 && !/[,;:!?]/.test(text) && !PROJECT.test(text);
}

/** What `text` says about the crewmate: its name, its job and its project, as far as the sentence gives them. */
export function understand(text: string): Understood {
	const t = text.trim();
	if (!t) return {};
	const out: Understood = {};
	const project = PROJECT.exec(t)?.[1];
	if (project) out.project = project.replace(/[.,;!?]+$/, "");

	for (const intro of NAME_INTROS) {
		const m = intro.exec(t);
		if (!m) continue;
		const rest = m[1];
		const cut = NAME_END.exec(rest);
		const name = cleanName(cut ? rest.slice(0, cut.index) : rest);
		if (!name) continue;
		out.name = name;
		const after = cut ? rest.slice(cut.index) : "";
		for (const r of ROLE_INTROS) {
			const rm = r.exec(after);
			if (rm) {
				out.role = cleanRole(rm[1], out.project);
				break;
			}
		}
		return out;
	}
	return out;
}

/**
 * The answer to "what should I call myself?": the name a sentence gives ("você é o Carlos" → Carlos), a bare name as
 * typed, or undefined when the text is a sentence with no name in it.
 */
export function nameFrom(text: string): Understood | undefined {
	const u = understand(text);
	if (u.name) return u;
	if (bareName(text)) {
		const name = cleanName(text);
		return name ? { ...u, name } : undefined;
	}
	return undefined;
}
