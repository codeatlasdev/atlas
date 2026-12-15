/**
 * What a crew server's version says about it next to this app's: the row on the server's settings page. Pure.
 * `info.version` is the hostd of the server (`atlas_host::server`); this app's is `system_info.app.version`.
 */
import { compareVersions } from "#lib/updates.ts";

/** `behind`: the server runs an older Atlas than this app (an update is on offer). `ahead`: a newer one. */
export type VersionState = "current" | "behind" | "ahead" | "unknown";

const SEMVER = /^v?\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;

/** The version of an `info` reply, or null when the reply has none (an old hostd) or it is not a semver. */
export function serverVersionOf(info: unknown): string | null {
	const v = (info as { version?: unknown } | null)?.version;
	return typeof v === "string" && SEMVER.test(v.trim()) ? v.trim().replace(/^v/, "") : null;
}

/** SemVer precedence, as the CLI compares them: a version that cannot be read on either side is `unknown`. */
export function versionState(
	server: string | null | undefined,
	app: string | null | undefined,
): VersionState {
	if (!server || !app || !SEMVER.test(server) || !SEMVER.test(app)) return "unknown";
	const c = compareVersions(server, app);
	return c < 0 ? "behind" : c > 0 ? "ahead" : "current";
}
