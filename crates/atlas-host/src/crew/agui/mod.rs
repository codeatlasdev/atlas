//! AG-UI 1.0 at the edge of Atlas Crew (R9 #706 inbound, R10 #707 outbound): the wire types, the consumer that
//! verifies a stream, the engine that makes a remote AG-UI agent a crewmate. The design and the decisions are in
//! `docs/architecture/crew-autonomous-organizations/agui.md`.

pub(crate) mod config;
pub(crate) mod consume;
pub(crate) mod engine;
pub(crate) mod patch;
pub(crate) mod sse;
pub(crate) mod types;

#[cfg(test)]
mod tests;
