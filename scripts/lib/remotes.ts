// The remote machines an agent instance knows about. A script that clicks through the app must not do it on one of the
// owner's: `ATLAS_AGENT_SSH_ALLOW` names the fixtures, the same list `atlas_core::ssh` lets the instance reach.
export function foreignRemotes(
	known: { servers?: { host: string; transport?: string }[]; projects?: { host?: string | null }[]; sshHosts?: string[] },
	allow: string | undefined,
): string[] {
	const fixtures = new Set((allow ?? "").split(",").map((h) => h.trim()));
	const hosts = [...(known.servers ?? []).map((s) => s.host), ...(known.projects ?? []).map((p) => p.host), ...(known.sshHosts ?? [])];
	return [...new Set(hosts.filter((h): h is string => !!h && !fixtures.has(h)))];
}
