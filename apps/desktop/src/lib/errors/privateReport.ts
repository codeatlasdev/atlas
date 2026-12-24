/**
 * The parts of a private report (`atlas_core::report`) out of an error report. Rust redacts, cuts and builds the
 * message; what it answers is what the person reads and what is sent. Loaded on demand (`PrivateReport.svelte`).
 */
import { machineLines } from "./machine.ts";
import type { ErrorReport } from "./report.ts";

export interface Part {
	id: string;
	text: string;
}

export interface Draft {
	kind: "error" | "crash";
	fingerprint?: string;
	note: string;
	parts: Part[];
}

export function draftOf(r: ErrorReport): Draft {
	const d = r.context?.diagnostics;
	const environment = [
		`Atlas ${r.version ?? d?.versions.app ?? "?"}`,
		`Where: ${r.kind ? `${r.where} (${r.kind})` : r.where}`,
		...(d ? machineLines(d) : []),
	].join("\n");
	const parts: [string, string][] = [
		["error", r.message],
		["environment", environment],
		["stack", r.stack],
		["app_log", d?.appLog ?? ""],
		["stderr_log", d?.stderrLog ?? ""],
		["host_log", d?.hostdLog ?? ""],
		["activity", (r.context?.breadcrumbs ?? []).map((b) => b.text).join("\n")],
	];
	return {
		kind: r.kind === "crash" ? "crash" : "error",
		...(r.fingerprint ? { fingerprint: r.fingerprint } : {}),
		note: "",
		parts: parts.filter(([, text]) => text.trim()).map(([id, text]) => ({ id, text })),
	};
}
