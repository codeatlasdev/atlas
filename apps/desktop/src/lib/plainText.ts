/**
 * Markdown as the text a reader would see, on one line: headings, list and quote markers and code fences are dropped,
 * links keep their label, code spans their content, bold and italic lose their markers. For surfaces that cannot render
 * HTML: the "Updated to X" card, a notification, a crewmate's one-line preview in the sidebar.
 */
export function plainText(markdown: string): string {
	return markdown
		.replace(/^\s*```.*$/gm, "")
		.replace(/^\s{0,3}(?:#{1,6}\s+|[-*+]\s+|\d+[.)]\s+|>\s?)/gm, "")
		.replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
		.replace(/`([^`]*)`/g, "$1")
		.replace(/(\*\*|__)(.+?)\1/g, "$2")
		.replace(/(^|[\s(])[*_]([^*_\s][^*_]*?)[*_](?=$|[\s).,;:!?])/g, "$1$2")
		.replace(/\s+/g, " ")
		.trim();
}
