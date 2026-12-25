/**
 * Owns: what "Add a crew server" says a server needs, from the one list the installer enforces
 * (`crates/atlas-core/data/crew-server.json`, which `atlas crew install` embeds).
 */
import support from "../../../../../../crates/atlas-core/data/crew-server.json";
import { list } from "#lib/i18n/fmt.ts";

/** "x86_64 or aarch64", in the app's language. */
export const serverArches = (): string => list(support.arches, "disjunction");

/** "Ubuntu 22.04, 24.04, 26.04 and Debian 12, 13": the releases the screenshot browsers install on. */
export function browserReleases(): string {
	const byDistro = new Map<string, string[]>();
	for (const { id } of support.browser_releases) {
		const [distro, version] = id.split(" ");
		byDistro.set(distro, [...(byDistro.get(distro) ?? []), version]);
	}
	return list(
		[...byDistro].map(
			([distro, versions]) => `${distro[0].toUpperCase()}${distro.slice(1)} ${versions.join(", ")}`,
		),
	);
}
