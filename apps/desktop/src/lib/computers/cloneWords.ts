/** What a refused or failed clone says to a person: what happened, then what to do. */
import { m } from "#lib/i18n/m.ts";

export function cloneError(code: string | undefined, path: string, detail = ""): string {
	switch (code) {
		case "clone.bad_source":
			return m.clone_error_bad_source();
		case "clone.secret_in_url":
			return m.clone_error_secret();
		case "clone.bad_folder":
			return m.clone_error_bad_folder({ path });
		case "clone.exists":
			return m.clone_error_exists({ path });
		case "clone.auth":
			return m.clone_error_auth();
		case "clone.host_key":
			return m.clone_error_host_key();
		case "clone.not_found":
			return m.clone_error_not_found();
		case "clone.network":
			return m.clone_error_network();
		case "clone.disk":
			return m.clone_error_disk();
		case "clone.denied":
			return m.clone_error_denied({ path });
		case "clone.no_git":
			return m.clone_error_no_git();
		default:
			return m.clone_error_failed({ detail: detail.trim().split("\n").at(-1) ?? "" });
	}
}

export function clonePhase(phase: string): string {
	switch (phase) {
		case "prepare":
			return m.clone_phase_prepare();
		case "receive":
			return m.clone_phase_receive();
		case "resolve":
			return m.clone_phase_resolve();
		case "checkout":
			return m.clone_phase_checkout();
		default:
			return m.clone_phase_connect();
	}
}
