/**
 * A project the person typed, checked on the crew server that will work in it: a git URL must be readable there (a
 * private repository or a typo is found now, not on the crewmate's first task), a folder must exist there as a
 * folder. The recruit conversation and the profile's "Change project" both ask it.
 */
import { errText } from "#lib/api.ts";
import { githubCrew } from "#lib/crew/githubCrew.svelte.ts";
import { readProject } from "#lib/crew/crewSetup.ts";
import type { CrewmateProjectRef } from "#lib/crew/projectRef.ts";
import { checkGitAccess } from "#lib/crew/remoteAgent.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";

export type ProjectCheck =
	| { ok: true; project: CrewmateProjectRef }
	/** `connectGithub`: a GitHub repository the server cannot read while it has no GitHub login, so connecting is the likely fix. */
	| { ok: false; error: string; connectGithub?: boolean };

export async function checkProjectOn(hostKey: string, raw: string): Promise<ProjectCheck> {
	const read = readProject(raw);
	if (!read.ok) {
		return {
			ok: false,
			error:
				read.reason === "empty"
					? m.crew_recruit_error_project_empty()
					: m.crew_recruit_error_project_relative(),
		};
	}
	if (read.project.kind === "git") {
		const url = read.project.url ?? "";
		let reason: string;
		try {
			const r = await checkGitAccess(hostKey, url);
			if (r.ok) return read;
			reason = r.reason;
		} catch (e) {
			reason = errText(e);
		}
		return {
			ok: false,
			error: m.crew_recruit_error_project_git_unreadable({ url, reason }),
			connectGithub: /github\.com/i.test(url) && !githubCrew.statuses.get(hostKey)?.login,
		};
	}
	const path = read.project.path ?? "";
	try {
		const stat = await hostCall<{ kind: string }>("fs_stat", { ...(hostKey ? { host: hostKey } : {}), path });
		return stat.kind === "file"
			? { ok: false, error: m.crew_recruit_error_project_not_folder({ path }) }
			: read;
	} catch (e) {
		// hostd's own sentence for a missing path is the file explorer's ("refresh the file tree…"); here it is a folder
		// typed in a conversation, so it gets a sentence of its own. Read off the code: `HostError` would pull every hostd
		// message into this module.
		if ((e as { code?: unknown } | null)?.code === "fs.not_found")
			return { ok: false, error: m.crew_recruit_error_project_no_folder({ path }) };
		return { ok: false, error: m.crew_recruit_error_project_missing({ path, reason: errText(e) }) };
	}
}
