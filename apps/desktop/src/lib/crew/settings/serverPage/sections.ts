/**
 * The sections of a crew server's settings page, in the order of its left nav. They are the pages of the `crew-server`
 * category of the Settings registry (`settings/registryIds.ts`), which owns their ids, names and rows: a deep link or a
 * search hit names `crew-server/<section>`, and `sections.test.ts` pins that this list and the registry are one.
 * No text here: the nav labels come from the registry. Pure: no Svelte, no IPC.
 */
export const SERVER_SECTIONS = [
	"overview",
	"people",
	"permissions",
	"agents",
	"integrations",
	"notifications",
	"resources",
	"voice",
	"knowledge",
	"devices",
] as const;

export type ServerSection = (typeof SERVER_SECTIONS)[number];

/** `id` as a section; anything else (a stale deep link, no value) is Overview. */
export function serverSection(id: string | undefined): ServerSection {
	return (SERVER_SECTIONS as readonly string[]).includes(id ?? "") ? (id as ServerSection) : "overview";
}
