//! What a client of hostd says it is.

/// How a client names itself. Inside a crewmate's agent (hostd gives it ATLAS_CREWMATE_ID) every client says so, and
/// hostd then refuses what only the owner may do. Inside any agent's session (`atlas_core::agents::inside_agent`), any
/// client but the desktop app says it is an agent's: the project chats then refuse it what is the person's to decide.
pub(crate) fn who(client: &str, env: impl Fn(&str) -> Option<String>) -> String {
    if let Some(id) = env("ATLAS_CREWMATE_ID").filter(|v| !v.is_empty()) {
        return format!("crewmate:{id}");
    }
    if client.starts_with("crewmate:") {
        return client.to_string();
    }
    if client != "desktop" && atlas_core::agents::inside_agent(env) {
        return format!("agent:{client}");
    }
    client.to_string()
}

#[cfg(test)]
mod tests {
    use super::who;

    /// Every terminal of Atlas has a pane key, the person's too; an agent says so itself, or Atlas does when it starts
    /// one.
    #[test]
    fn a_plain_terminal_is_the_persons_and_an_agents_shell_is_not() {
        let named = |client: &str, set: &[(&str, &str)]| {
            who(client, |k| {
                set.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            })
        };
        let pane = ("ATLAS_PANE_KEY", "p1");
        assert_eq!(named("cli", &[pane]), "cli");
        for marker in atlas_core::agents::agent_markers().filter(|m| *m != "ATLAS_CREWMATE_ID") {
            assert_eq!(
                named("cli", &[pane, (marker, "1")]),
                "agent:cli",
                "{marker}"
            );
            // The app started from such a shell is still the person's.
            assert_eq!(named("desktop", &[pane, (marker, "1")]), "desktop");
        }
        assert_eq!(
            named("desktop", &[("ATLAS_CREWMATE_ID", "c1")]),
            "crewmate:c1"
        );
        // A name that already lowers what the connection may do is never replaced by one that lowers it less.
        assert_eq!(
            named("crewmate:c1", &[pane, ("ATLAS_AGENT", "omp")]),
            "crewmate:c1"
        );
    }
}
