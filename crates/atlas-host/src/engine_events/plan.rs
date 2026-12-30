//! The plan a crewmate keeps while it works, as the `plan` run event ([`super::RunEvent`]): the list its engine ticks off
//! through a tool call, normalized to one shape whatever the engine.
//!
//! | engine   | tool                  | what it carries                                                         |
//! |----------|-----------------------|-------------------------------------------------------------------------|
//! | claude   | `TodoWrite`           | `todos: [{content, status, activeForm}]`, the whole list each time       |
//! | opencode | `todowrite`           | the same, plus a `priority`                                              |
//! | codex    | `update_plan`         | `plan: [{step, status}]`, the whole list each time                       |
//! | omp      | `todo` (its result)   | `details.phases: [{name, tasks: [{content, status}]}]`: its call is an operation (`start`, `done`, ...) on a list hostd cannot see, so the list is read from what the call returned |
//!
//! Every call is a whole snapshot, so the latest one wins and a client keeps no state of its own.

use serde::Serialize;
use serde_json::Value;

/// The most items a snapshot carries (the first ones; a plan that long is not read as a checklist anyway).
pub(crate) const MAX_ITEMS: usize = 50;
/// The longest an item's text is, in characters.
pub(crate) const MAX_ITEM_TEXT: usize = 160;

/// One line of the plan, as a client reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PlanItem {
    pub text: String,
    /// `pending`, `active` or `done`.
    pub status: &'static str,
}

/// The snapshot a call of `tool` with `input` publishes, `None` for a call that is not a plan tool (or has no list).
/// `scrub` runs on each text before it is cut: a secret cut at the limit would no longer match what is scrubbed.
pub(crate) fn from_call(
    tool: &str,
    input: &Value,
    scrub: impl Fn(&str) -> String,
) -> Option<Vec<PlanItem>> {
    let (list, text_key) = match tool {
        "TodoWrite" | "todowrite" => (input["todos"].as_array()?, "content"),
        "update_plan" => (input["plan"].as_array()?, "step"),
        _ => return None,
    };
    Some(items(
        list.iter().map(|i| (&i[text_key], &i["status"])),
        scrub,
    ))
}

/// The snapshot omp's `todo` tool returned: `phases` of its result `details`, flattened in order (a phase's name is
/// not a line of the checklist).
pub(crate) fn from_omp(phases: &Value, scrub: impl Fn(&str) -> String) -> Vec<PlanItem> {
    items(
        phases
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|p| p["tasks"].as_array().into_iter().flatten())
            .map(|t| (&t["content"], &t["status"])),
        scrub,
    )
}

fn items<'a>(
    list: impl Iterator<Item = (&'a Value, &'a Value)>,
    scrub: impl Fn(&str) -> String,
) -> Vec<PlanItem> {
    list.filter_map(|(text, status)| {
        let status = match status.as_str().unwrap_or_default() {
            "in_progress" => "active",
            "completed" => "done",
            // Given up: it is no longer part of what is left to do.
            "abandoned" | "cancelled" => return None,
            // `pending`, omp's `blocked`, a status this does not know yet: not done, not being done.
            _ => "pending",
        };
        let one: String = scrub(text.as_str()?)
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let text: String = one.trim().chars().take(MAX_ITEM_TEXT).collect();
        (!text.is_empty()).then_some(PlanItem { text, status })
    })
    .take(MAX_ITEMS)
    .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn same(s: &str) -> String {
        s.to_string()
    }

    fn pairs(items: &[PlanItem]) -> Vec<(&str, &str)> {
        items.iter().map(|i| (i.text.as_str(), i.status)).collect()
    }

    #[test]
    fn claudes_todowrite_is_the_whole_list_with_its_statuses_renamed() {
        let input = json!({"todos": [
            {"content": "Read the code", "status": "completed", "activeForm": "Reading the code"},
            {"content": "Fix the bug", "status": "in_progress", "activeForm": "Fixing the bug"},
            {"content": "Run the tests", "status": "pending", "activeForm": "Running the tests"},
        ]});
        let got = from_call("TodoWrite", &input, same).unwrap();
        assert_eq!(
            pairs(&got),
            [
                ("Read the code", "done"),
                ("Fix the bug", "active"),
                ("Run the tests", "pending")
            ]
        );
        // opencode's `todowrite` is the same list, with a priority and a status of its own for a dropped item.
        let oc = json!({"todos": [
            {"content": "a", "status": "pending", "priority": "high"},
            {"content": "b", "status": "cancelled", "priority": "low"},
        ]});
        assert_eq!(
            pairs(&from_call("todowrite", &oc, same).unwrap()),
            [("a", "pending")]
        );
    }

    #[test]
    fn codexs_update_plan_reads_the_step_not_the_explanation() {
        let input = json!({"explanation": "why the plan changed", "plan": [
            {"step": "Inspect", "status": "completed"},
            {"step": "Patch", "status": "in_progress"},
            {"step": "Verify", "status": "pending"},
        ]});
        let got = from_call("update_plan", &input, same).unwrap();
        assert_eq!(
            pairs(&got),
            [
                ("Inspect", "done"),
                ("Patch", "active"),
                ("Verify", "pending")
            ]
        );
    }

    #[test]
    fn omps_phases_are_one_list_in_order_and_blocked_is_not_done() {
        let phases = json!([
            {"name": "Investigate", "tasks": [
                {"content": "Reproduce", "status": "completed"},
                {"content": "Find the cause", "status": "blocked"},
            ]},
            {"name": "Fix", "tasks": [
                {"content": "Patch", "status": "in_progress"},
                {"content": "Old idea", "status": "abandoned"},
            ]},
        ]);
        assert_eq!(
            pairs(&from_omp(&phases, same)),
            [
                ("Reproduce", "done"),
                ("Find the cause", "pending"),
                ("Patch", "active")
            ]
        );
    }

    #[test]
    fn a_call_that_is_not_a_plan_or_has_no_list_publishes_nothing_but_an_empty_list_clears_it() {
        assert!(from_call("Bash", &json!({"command": "ls"}), same).is_none());
        // omp's `todo` call is an operation: its list is read from its result, never from its input.
        assert!(from_call("todo", &json!({"op": "done", "task": "Patch"}), same).is_none());
        assert!(from_call("TodoWrite", &json!({}), same).is_none());
        assert_eq!(
            from_call("TodoWrite", &json!({"todos": []}), same),
            Some(vec![])
        );
    }

    #[test]
    fn the_text_is_scrubbed_then_cut_and_the_list_is_bounded() {
        let long = format!("{}SECRET", "x".repeat(MAX_ITEM_TEXT - 3));
        let todos: Vec<Value> = std::iter::once(json!({"content": long, "status": "pending"}))
            .chain(std::iter::once(
                json!({"content": "  \n ", "status": "pending"}),
            ))
            .chain(std::iter::once(
                json!({"content": "two\nlines\t", "status": "pending"}),
            ))
            .chain(
                (0..MAX_ITEMS + 10)
                    .map(|i| json!({"content": format!("t{i}"), "status": "pending"})),
            )
            .collect();
        let got = from_call("TodoWrite", &json!({"todos": todos}), |s| {
            s.replace("SECRET", "[redacted]")
        })
        .unwrap();
        // The secret was replaced before the cut, so no half of it ("SEC") is left at the limit.
        assert_eq!(got[0].text.chars().count(), MAX_ITEM_TEXT);
        assert!(
            got[0].text.ends_with("x[re") && !got[0].text.contains("SEC"),
            "{}",
            got[0].text
        );
        // An empty text is dropped, a control character is a space, and the list stops at the cap.
        assert_eq!(got[1].text, "two lines");
        assert_eq!(got.len(), MAX_ITEMS);
    }
}
