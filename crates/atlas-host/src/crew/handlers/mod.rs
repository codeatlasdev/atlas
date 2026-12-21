//! The commands a crew server answers, by what they act on (`crew::handle` routes to them):
//! `crewmates` (definitions), `tasks` (a crewmate's tasks and what they ask), `settings` (memory,
//! routines, triggers, secrets, Telegram, push tokens, crew-wide settings), `audit` (reading the audit
//! logs). GitHub has its own module.

pub(crate) mod agui;
pub(super) mod audit;
pub(crate) mod audit_chain;
pub(crate) mod capability;
pub(crate) mod crewmates;
pub(super) mod dry_run;
pub(crate) mod first_mate;
pub(super) mod group_config;
pub(crate) mod groups;
pub(crate) mod org;
pub(crate) mod policy;
pub(super) mod resources;
pub(crate) mod secrets;
pub(super) mod settings;
pub(crate) mod status;
pub(super) mod tasks;
pub(super) mod toolchain;
