/** Owns: whether words written under a held call are a yes, which must never be sent as the reason of a no. Pure. */
const YES =
	/^(y|yes|yep|yeah|ok|okay|sure|allow|approve|approved|go|go ahead|do it|sim|s|isso|pode|pode ir|pode sim|manda|manda ver|permitir|permito|aprovar|aprovado|autorizo|claro|beleza|blz|👍|✅)$/u;

/** `yes`: nothing but a yes. `maybe`: begins as one and says more ("yes, but…"). */
export function readsAsYes(text: string): "yes" | "maybe" | undefined {
	const said = text
		.trim()
		.toLowerCase()
		.replace(/[.!,\s]+$/u, "");
	if (YES.test(said)) return "yes";
	const [first = "", ...rest] = said.split(/[,.;:!\n]|\s+/u).filter(Boolean);
	if (rest.length && /^(yes|yep|yeah|ok|okay|sure|sim|pode|claro|beleza)$/u.test(first)) return "maybe";
}
