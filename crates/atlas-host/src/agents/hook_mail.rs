//! What a hook's status post is answered with (`crate::mail`), and what that answer needs to know of a pane.

use serde_json::Value;

use super::AgentHub;

pub(super) type HookMail = Box<dyn Fn(&str, &str, &Value) -> Option<String> + Send + Sync>;

/// A subagent's transcript lives under its parent's session dir (`<parent>.jsonl` →
/// `<parent>/<Name>.jsonl`, nested ones deeper).
pub(super) fn is_subagent_file(parent: Option<&str>, file: Option<&str>) -> bool {
    let (Some(parent), Some(file)) = (parent, file) else {
        return false;
    };
    let dir = parent.strip_suffix(".jsonl").unwrap_or(parent);
    file.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

impl AgentHub {
    pub(crate) fn on_hook(
        &self,
        f: impl Fn(&str, &str, &Value) -> Option<String> + Send + Sync + 'static,
    ) {
        let _ = self.hook_mail.set(Box::new(f));
    }

    /// The mail that answers the status `body` of `pane`, after it was applied.
    pub(crate) fn mail_for(&self, pane: &str, agent: &str, body: &Value) -> Option<String> {
        self.hook_mail.get()?(pane, agent, body)
    }

    /// The agent of `pane` said its session ended.
    pub(crate) fn ended(&self, pane: &str) -> bool {
        self.panes.lock().get(pane).is_some_and(|s| s.ended)
    }

    /// `file` is the transcript of a subagent of `pane`'s session.
    pub(crate) fn is_subagent(&self, pane: &str, file: Option<&str>) -> bool {
        let panes = self.panes.lock();
        is_subagent_file(
            panes.get(pane).and_then(|s| s.session_file.as_deref()),
            file,
        )
    }
}
