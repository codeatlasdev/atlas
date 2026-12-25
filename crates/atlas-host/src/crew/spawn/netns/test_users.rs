//! What the tests of the sibling modules share.

use super::*;

pub(super) fn user(c: char) -> String {
    format!("atlas-cm-{}", c.to_string().repeat(12))
}

pub(super) fn pol() -> Policy {
    Policy::default()
}
