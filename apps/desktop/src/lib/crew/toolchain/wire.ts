/**
 * The client half of `crew_toolchain_status` (#990): the Rust toolchains of a crew server's shared home and what its
 * projects pin that it lacks. Read defensively: a field an older hostd does not send reads as its default, an unknown
 * field is ignored. The shape is `testdata/crew/crew_toolchain.json`, written by hostd's serializer.
 */
import { dedupeBy } from "#lib/dedupe.ts";

/** What a project's pin lacks in the shared home. */
export interface Missing {
	/** The channel is not installed at all. */
	toolchain: boolean;
	components: string[];
	targets: string[];
}

/** One distinct pin of the crew's projects. */
export interface Pin {
	file: string;
	channel: string;
	components: string[];
	targets: string[];
	missing: Missing;
	met: boolean;
}

export interface ToolchainStatus {
	/** `false` on a server whose crewmates are not their own users: there is no shared home. */
	isolated: boolean;
	/** Names of the installed toolchains (`1.100.0-x86_64-unknown-linux-gnu`). */
	toolchains: string[];
	projects: Pin[];
}

const isObject = (v: unknown): v is Record<string, unknown> =>
	!!v && typeof v === "object" && !Array.isArray(v);
const strings = (v: unknown): string[] =>
	Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];

function parsePin(raw: unknown): Pin | null {
	if (!isObject(raw) || typeof raw.channel !== "string" || !raw.channel) return null;
	const missing = isObject(raw.missing) ? raw.missing : {};
	return {
		file: typeof raw.file === "string" ? raw.file : "rust-toolchain.toml",
		channel: raw.channel,
		components: strings(raw.components),
		targets: strings(raw.targets),
		missing: {
			toolchain: missing.toolchain === true,
			components: strings(missing.components),
			targets: strings(missing.targets),
		},
		met: raw.met === true,
	};
}

/** The `crew_toolchain_status` reply; `null` for anything that is not one (an older hostd answers an error instead). */
export function parseToolchainStatus(raw: unknown): ToolchainStatus | null {
	if (!isObject(raw)) return null;
	return {
		isolated: raw.isolated === true,
		toolchains: (Array.isArray(raw.toolchains) ? raw.toolchains : [])
			.map((t) => (isObject(t) && typeof t.name === "string" ? t.name : ""))
			.filter(Boolean),
		// Two projects with one pin are one row, unmet when either is.
		projects: dedupeBy(
			(Array.isArray(raw.projects) ? raw.projects : []).map(parsePin).filter((p): p is Pin => p !== null),
			(p) => `${p.channel}\0${p.components.join()}\0${p.targets.join()}`,
			(a, b) => (a.met ? b : a),
		),
	};
}

/** The components and targets of a pin that are missing, in one list for a sentence. */
export function missingParts(p: Pin): string {
	return [...p.missing.components, ...p.missing.targets].join(", ");
}
