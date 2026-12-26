/**
 * Owns: reading a recruit answer the way a person wrote it. The conversation asks one thing at a time, but people answer
 * in sentences ("você é o Carlos e vai revisar os PRs do /srv/work/shop", "call yourself Ada"): this pulls out the name,
 * the job and the project a sentence gives, in English and Portuguese, so an answer is understood instead of refused.
 * It also says what an answer is not: a question, a "you choose", a greeting, or a description of the job, none of which
 * may end up as a name. Deterministic and local on purpose: the crew server is seconds away over SSH and an answer must
 * not wait for a model.
 */

/** What one answer says. Every field is absent when the answer does not say it. */
export interface Understood {
	name?: string;
	role?: string;
	project?: string;
}

/**
 * What kind of thing was typed: a `question` to the crewmate, a `pass` ("tanto faz", "you choose"), a `greeting`, or an
 * `answer`.
 */
export type Intent = "question" | "pass" | "greeting" | "answer";

/** `text` in lower case without accents or punctuation, one space between words: what the phrase lists match. */
const plain = (text: string): string =>
	text
		.normalize("NFD")
		.replace(/\p{M}/gu, "")
		.toLowerCase()
		.replace(/[^\p{L}\p{N}']+/gu, " ")
		.trim();

/** A whole answer that leaves the choice to Atlas, with whatever politeness comes around it. */
const PASS =
	/^(?:(?:ah|hm+|sei la|ai|eu|voce|vc|tu|um|um nome|nome|pra mim|para mim|por favor|pfv|please|for me|a name|one|then|entao|nao sei|sei nao|tanto faz|qualquer(?: um| uma| coisa| nome)?|escolh[ae](?: voce| vc| tu| ai)?|decid[ae](?: voce| vc| ai)?|voce (?:escolhe|decide)|vc (?:escolhe|decide)|como (?:voce |vc )?(?:quiser|preferir)|(?:faz )?o que (?:voce |vc )?quiser|me surpreend[ae]|i (?:do not|don't|dont) (?:know|care)|no idea|not sure|idk|dunno|whatever(?: you (?:want|like))?|anything(?: you (?:want|like))?|any(?: name| one)?|you (?:choose|pick|decide)|pick(?: one)?|choose(?: one)?|surprise me|up to you|your (?:choice|call))(?: |$))+$/;

/** The words of {@link PASS} that carry the meaning: politeness alone ("por favor") is not leaving the choice. */
const PASS_CORE =
	/\b(?:sei la|nao sei|sei nao|tanto faz|qualquer|escolh[ae]|decid[ae]|decide|quiser|preferir|surpreend[ae]|know|care|idea|sure|idk|dunno|whatever|anything|any|choose|pick|decide|surprise|up to you|your (?:choice|call))\b/;

const GREETING =
	/^(?:oi+|ola|opa|e ai|bom dia|boa (?:tarde|noite)|tudo (?:bem|bom)|hi+|hello|hey|yo|ok(?:ay)?|sim|nao|yes|no|beleza|blz|thanks|obrigad[oa])$/;

/** Openings that make a sentence a question even when the person leaves the mark out. */
const ASKS =
	/^(?:quem|oque|o que (?:voce|vc|e)|qual|quais|por ?que |como assim|what (?:can|do|are|is)|who|why|how do)\b/;

/** A suggestion asked as a question: "que tal Nina?", "how about Nina?". */
const SUGGESTS = /^\s*(?:que tal|how about)\s+(\p{L}[\p{L}'-]*(?:\s+\p{Lu}[\p{L}'-]*)?)\s*\?*\s*$/iu;

export function intentOf(text: string): Intent {
	const t = plain(text);
	if (!t) return "answer";
	if (PASS.test(t) && PASS_CORE.test(t)) return "pass";
	if (GREETING.test(t)) return "greeting";
	if (PROJECT.test(text) || SUGGESTS.test(text)) return "answer";
	if (ASKS.test(t)) return "question";
	// "Nina?" offers a name; a longer sentence with the mark asks something.
	return /\?\s*$/.test(text) && t.split(" ").length > 2 ? "question" : "answer";
}

/**
 * How a description of the job opens where a name was expected: an indefinite article, or words no name starts with.
 * A single word is never one ("Uma", "An" and "Reviewer" are names).
 */
const DESCRIBES =
	/^(?:um|uma|uns|alguem|someone|somebody|quero|preciso|i (?:want|need)|meu|minha|nosso|nossa|my|our|responsavel|responsible|muito|very|so|too|really|going|gonna|in|on|quem|cuida|cuidar|revisa|revisar|faz|fazer|corrige|corrigir|review|fix|write|watch|keep|handle|monitor|take care) /;

/** Lower-case words that say a job after an article, or after "you'll be": "o revisor", "reviewing PRs". */
const JOB_WORD =
	/^(?:revisor[a]?|desenvolvedor[a]?|programador[a]?|engenheir[oa]|agente|assistente|responsavel|robo|dev|bot|reviewer|developer|engineer|agent|assistant|one|person|guy|[a-z]+ing)$/;

/** Whether what follows a name intro (`rest`, with the article it was cut after) says the job instead of a name. */
function describesJob(rest: string, article: string | undefined): boolean {
	const t = plain(rest);
	// English "a"/"an" is read on the text as typed: the "A." of "A. J." is an initial.
	if (DESCRIBES.test(t) || /^\s*an?\s+\S/i.test(rest)) return true;
	const first = rest.trim().split(/\s+/)[0] ?? "";
	// Written in lower case: "você é o revisor" describes, "você é o Revisor" names.
	const lower = first === first.toLowerCase();
	return lower && JOB_WORD.test(plain(first)) && (article !== undefined || /ing$/.test(first));
}

/** A git URL (https, ssh, git or scp-style) or an absolute folder, anywhere in the text. */
const PROJECT = /(?:^|\s)((?:https?|git|ssh):\/\/\S+|[\w.-]+@[\w.-]+:[\w./~-]+|\/[\w./~-]+)/;

/**
 * The phrases that introduce a name. Each captures the definite article, if any, and what follows; the name is then cut
 * at the first clause break. "o"/"a" (Portuguese) and "the" after the verb are an article, not part of the name ("você é
 * o Carlos"); English "a"/"an" stays in what follows, where it marks a description ("you are a reviewer").
 */
const NAME_INTROS: RegExp[] = [
	// pt: você é (o) X, vc vai ser X, tu és X, você se chama X, seu nome é/será X, pode se chamar X
	/\b(?:voc[eê]|vc|tu|ce)\s+(?:[eé]|eh|és|es|ser[aá]|vai\s+ser|se\s+chama(?:r[aá])?|chama)\s+(?:(o|a)\s+(?=\S))?(.+)/i,
	/\b(?:seu|teu)\s+nome\s+(?:[eé]|eh|ser[aá]|vai\s+ser)\s+(?:(o|a)\s+(?=\S))?(.+)/i,
	/\b(?:pode\s+)?(?:se\s+)?chamar?(?:-se)?\s+(?:de\s+)?(?:(o|a)\s+(?=\S))?(.+)/i,
	/\b(?:te\s+chamo|vou\s+te\s+chamar)\s+(?:de\s+)?(?:(o|a)\s+(?=\S))?(.+)/i,
	/\bnome\s*[:=]\s*(?:(o|a)\s+(?=\S))?(.+)/i,
	// en: you are / you're / you'll be X, your name is X, call yourself X, I'll call you X, name: X
	/\b(?:you\s+are|you're|youre|you\s+will\s+be|you'll\s+be)\s+(?:(the)\s+)?(.+)/i,
	/\byour\s+name\s+(?:is|will\s+be)\s+(?:(the)\s+)?(.+)/i,
	/\b(?:call\s+yourself|i'?ll\s+call\s+you|i\s+will\s+call\s+you|call\s+you|named|name\s+is)\s+(?:(the)\s+)?(.+)/i,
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
	let name = words
		.map(capitalize)
		.join(" ")
		.replace(/[!?]+$/, "");
	// A closing period goes; the one of an initial ("A. J.") is part of the name.
	if (!/(?:^|[\s.])\p{L}\.$/u.test(name)) name = name.replace(/\.+$/, "");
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
	return (
		words.length <= 3 && !/[,;:!?]/.test(text) && !PROJECT.test(text) && !/^(?:voc[eê]|vc|you)\b/i.test(text)
	);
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
		const [, article, rest] = m;
		if (describesJob(rest, article) || intentOf(rest) === "pass") continue;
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
 * typed, or undefined when the text is no name: a sentence without one, a question, a "you choose", a greeting or a
 * description of the job.
 */
export function nameFrom(text: string): Understood | undefined {
	const u = understand(text);
	if (u.name) return u;
	const suggested = SUGGESTS.exec(text)?.[1];
	const bare = suggested ?? text.trim().replace(/\?+$/, "");
	if (intentOf(text) !== "answer" || !bareName(bare) || describesJob(bare, undefined)) return undefined;
	const name = cleanName(bare);
	return name ? { ...u, name } : undefined;
}
