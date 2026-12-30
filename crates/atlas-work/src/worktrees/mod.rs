//! Git worktrees as registry entries (`parent` = the main checkout's id), done by hostd itself so Atlas
//! Mobile can list, create and remove them (and start an agent in one) with the desktop closed.
//!
//! The desktop uses the same pieces: the [`registry`] file both processes edit, [`naming`] for names and
//! port offsets, [`clean`] for "would removing this lose work?". [`local`] is hostd's own create/list/remove
//! of a checkout on this machine; it follows the layout and rules of the desktop's `worktree_create`.
//!
//! `atlas work` is [`repo`] (who asks, about which repository), [`new`], [`save`], [`done`], [`journal`] (restore),
//! [`gc`] and [`adopt`].

pub mod adopt;
pub mod clean;
pub mod done;
pub mod gc;
mod git;
mod ignored;
pub mod journal;
pub mod local;
pub mod naming;
pub mod new;
pub mod origin;
pub mod registry;
pub mod repo;
#[cfg(all(test, unix))]
mod safety_tests;
pub mod save;
mod seeding;
pub mod tidy;
#[cfg(all(test, unix))]
mod work_tests;
