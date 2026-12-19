/** Search over the settings catalog and the breadcrumb shown with a result. */
import { SETTINGS_INDEX, type SettingEntry } from "./catalog.ts";
import { REGISTRY } from "./registry.ts";
import { SECTIONS, SECTION_TABS } from "./sections.ts";

const norm = (s: string) => s.toLowerCase().normalize("NFKD").replace(/\p{M}/gu, "");

/**
 * Settings matching `query`: every word must appear in the label, description,
 * group or keywords. Label hits rank above description-only hits.
 */
export function searchSettings(query: string, index: SettingEntry[] = SETTINGS_INDEX): SettingEntry[] {
	const words = norm(query).split(/\s+/).filter(Boolean);
	if (!words.length) return [];
	const scored: { e: SettingEntry; score: number; order: number }[] = [];
	index.forEach((e, order) => {
		const label = norm(e.label);
		const rest = norm(`${e.description} ${e.group} ${e.keywords ?? ""}`);
		let score = 0;
		for (const w of words) {
			if (label.startsWith(w) || label.includes(` ${w}`)) score += 3;
			else if (label.includes(w)) score += 2;
			else if (rest.includes(w)) score += 1;
			else return;
		}
		scored.push({ e, score, order });
	});
	return scored.sort((a, b) => b.score - a.score || a.order - b.order).map((x) => x.e);
}

/**
 * The hits of a crew server's page (its own category) for the servers this computer has. Those settings exist once per
 * server: with none there is nowhere to open them (dropped); with one the page opens on it; with several each hit is
 * listed once per server, so choosing the hit is choosing the server.
 */
export function withServers(
	results: SettingEntry[],
	servers: readonly { key: string; name: string }[],
): SettingEntry[] {
	return results.flatMap((e) => {
		if (e.section !== "crew-server") return [e];
		if (servers.length < 2) return servers.length === 1 ? [e] : [];
		return servers.map((server) => ({ ...e, server: { key: server.key, name: server.name } }));
	});
}

/** Breadcrumb for a result: `Editor › Languages`. The section's first tab is its default page, so it is not repeated. */
export function crumb(e: SettingEntry): string {
	if (e.section === "crew-server") {
		// Not a page of the dialog: the crew server's page, its section, and which server when there are several.
		const c = REGISTRY.find((x) => x.id === e.section)!;
		const page = c.pages.find((p) => p.id === e.tab)?.label;
		return [c.label, page].filter(Boolean).join(" › ") + (e.server ? ` · ${e.server.name}` : "");
	}
	const section = SECTIONS.find((s) => s.id === e.section)!.label;
	const tabs = SECTION_TABS[e.section];
	const tab = e.tab && e.tab !== tabs?.[0]?.id ? tabs?.find((t) => t.id === e.tab)?.label : undefined;
	return tab ? `${section} › ${tab}` : section;
}
