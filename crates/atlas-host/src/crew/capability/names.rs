//! The name an engine reports for an MCP tool call, read back into a server and a tool.
//!
//! | engine | form | example (the real binaries, 2026-12-09) |
//! |---|---|---|
//! | claude, codex | `mcp__<server>__<tool>` | `mcp__my-lin__create_issue` (Claude Code 2.1.332, the tool call of its stream) |
//! | omp | `mcp__<server>_<tool>`, every character of the server's name that is not a letter, a digit or `_` written as `_` | `mcp__my_lin_create_issue` (omp 19.4.9, the `toolName` its approval extension receives for the server `my-lin`) |
//!
//! Server names have no `_` ([`super::server::valid_name`]) and no two registered names are [`super::server::ambiguous`]
//! in omp's form, so the server of an omp name is the one registered name whose omp form followed by `_` starts it.
//! A name that begins with `mcp__` and cannot be read as a registered server's is [`Called::Unknown`]: the caller
//! refuses it, so an engine release that changes the form stops external tools and never skips the gate.

use super::server::omp_form;

pub(crate) const PREFIX: &str = "mcp__";

/// What a tool name is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Called {
    /// Not an MCP tool.
    NotMcp,
    /// A tool of hostd's own server (`atlas`).
    Own,
    /// A tool of an external server: its name (as registered, or as the engine spelled it when it is not registered) and
    /// the tool's name as the engine reported it.
    External { server: String, tool: String },
    /// An MCP tool of a server that cannot be named from what the engine reported.
    Unknown,
}

/// Whether `tool` has the prefix every engine gives an MCP tool.
pub(crate) fn is_mcp(tool: &str) -> bool {
    tool.get(..PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
}

/// Whether the engine writes characters of a tool's name that are not letters, digits or `_` as `_`.
pub(crate) fn sanitizes(engine: &str) -> bool {
    engine.eq_ignore_ascii_case("omp")
}

/// Read `tool`, reported by `engine`. `registered` are the names of the servers on disk (only omp's form needs them).
pub(crate) fn parse(engine: &str, tool: &str, registered: &[String]) -> Called {
    if !is_mcp(tool) {
        return Called::NotMcp;
    }
    let rest = &tool[PREFIX.len()..];
    if sanitizes(engine) {
        let matching: Vec<&String> = registered
            .iter()
            .filter(|n| rest.starts_with(&format!("{}_", omp_form(n))))
            .collect();
        // A name a registered server and hostd's own server (or two registered servers) could both own is nobody's.
        if rest.starts_with("atlas_") {
            return if matching.is_empty() {
                Called::Own
            } else {
                Called::Unknown
            };
        }
        return matching
            .into_iter()
            .max_by_key(|n| n.len())
            .map_or(Called::Unknown, |n| {
                let at = omp_form(n).len() + 1;
                Called::External {
                    server: n.clone(),
                    tool: rest[at..].to_string(),
                }
            });
    }
    match rest.split_once("__") {
        Some(("atlas", _)) => Called::Own,
        Some((server, tool)) if !server.is_empty() && !tool.is_empty() => Called::External {
            server: server.to_string(),
            tool: tool.to_string(),
        },
        _ => Called::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn external(server: &str, tool: &str) -> Called {
        Called::External {
            server: server.into(),
            tool: tool.into(),
        }
    }

    // The strings below are what the real binaries reported (see the module docs); a release that changes them
    // fails here, and in the real-engine tests that record them again.
    #[test]
    fn claude_and_codex_report_server_double_underscore_tool() {
        for engine in ["claude", "codex", "opencode"] {
            assert_eq!(
                parse(engine, "mcp__my-lin__create_issue", &[]),
                external("my-lin", "create_issue"),
                "{engine}"
            );
            assert_eq!(parse(engine, "mcp__atlas__atlas_status", &[]), Called::Own);
        }
        assert_eq!(
            parse("claude", "mcp__ghost__x", &[]),
            external("ghost", "x")
        );
        assert_eq!(parse("claude", "mcp__nothing", &[]), Called::Unknown);
        assert_eq!(parse("claude", "mcp____x", &[]), Called::Unknown);
        assert_eq!(parse("claude", "Bash", &[]), Called::NotMcp);
        assert_eq!(parse("claude", "MCP__a__b", &[]), external("a", "b"));
    }

    #[test]
    fn omp_reports_the_servers_hyphen_as_an_underscore_and_joins_with_one() {
        let names = reg(&["my-lin", "linear"]);
        assert_eq!(
            parse("omp", "mcp__my_lin_create_issue", &names),
            external("my-lin", "create_issue")
        );
        assert_eq!(
            parse("omp", "mcp__linear_list_issues", &names),
            external("linear", "list_issues")
        );
        assert_eq!(parse("omp", "mcp__atlas_ask_user", &names), Called::Own);
        // A server nobody registered cannot be named, so the call is refused as an unknown one.
        assert_eq!(parse("omp", "mcp__ghost_x", &names), Called::Unknown);
        assert_eq!(parse("omp", "bash", &names), Called::NotMcp);
    }

    #[test]
    fn a_name_both_hostd_and_a_registered_server_could_own_is_refused() {
        // A hand-written `atlas-x` definition: `mcp__atlas_x_t` is also the tool `x_t` of hostd's own server.
        let names = reg(&["atlas-x"]);
        assert_eq!(parse("omp", "mcp__atlas_x_t", &names), Called::Unknown);
        assert_eq!(parse("omp", "mcp__atlas_status", &names), Called::Own);
    }

    #[test]
    fn omp_reading_takes_the_longest_registered_name() {
        // `a` and `a-b` could not be registered together ([`super::super::server::ambiguous`]); `a` and `ab-c` can.
        let names = reg(&["a", "ab-c"]);
        assert_eq!(parse("omp", "mcp__a_x_y", &names), external("a", "x_y"));
        assert_eq!(parse("omp", "mcp__ab_c_x", &names), external("ab-c", "x"));
    }
}
