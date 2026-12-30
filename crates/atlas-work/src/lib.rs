//! The work of many agents (and people) on one repository, with no window, terminal or daemon in it: the CLI, hostd,
//! Atlas Desktop and the MCP server are thin callers of this crate, so a rule has one place and one test.

pub mod board;
pub mod check;
pub mod guard;
pub mod land;
pub mod merged;
pub mod status;
pub mod stop;
pub mod worktrees;
