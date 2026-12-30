/** A branch name from the first words written: plain letters, digits and hyphens. */
export function proposeName(text: string): string {
	const line = text.trim().split("\n")[0] ?? "";
	const words = line
		.normalize("NFD")
		.replace(/\p{M}/gu, "")
		.toLowerCase()
		.match(/[a-z0-9]+/g);
	return words?.slice(0, 5).join("-").slice(0, 40).replace(/-$/, "") ?? "";
}

/** A name the person typed, by conversation or worktree: still there when the view comes back. */
export const typedNames = new Map<string, string>();
