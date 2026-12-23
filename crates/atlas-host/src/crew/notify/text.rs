//! What Telegram reads of a [`Report`], in the server's language (`TelegramBridge::lang`): never the language of the
//! chat or of the engine's reply. What an agent wrote (a result, a question, a reason) is passed as it is.

use atlas_i18n::t_in;

use super::state::{Out, Span};
use super::{Body, Category, Report};
use crate::crew::store::TaskAction;

/// Telegram refuses a message past this many characters.
const MAX: usize = 4000;

fn cut(text: String) -> String {
    if text.chars().count() <= MAX {
        return text;
    }
    text.chars().take(MAX).collect()
}

/// The message of one report. `None` for one with nothing to say as text (an approval and the cards that carry
/// buttons are sent by the bridge itself).
pub(super) fn single(lang: &'static str, r: &Report) -> Option<String> {
    let name = r.crewmate.as_str();
    let text = match &r.body {
        Body::Outcome {
            result,
            error,
            read_only,
        } => match (r.category, read_only) {
            (Category::Done, None) => t_in!(
                lang,
                "crew_telegram_task_done",
                name = name,
                result = result.as_deref().unwrap_or("")
            ),
            // A read-only task says so, and when hostd refused it calls, how to run it again with changes allowed.
            (Category::Done, Some(refused)) => {
                let mut text = t_in!(
                    lang,
                    "crew_telegram_task_done_read_only",
                    name = name,
                    result = result.as_deref().unwrap_or("")
                );
                if *refused > 0 {
                    text.push_str("\n\n");
                    text.push_str(&t_in!(
                        lang,
                        "crew_telegram_read_only_refused",
                        count = *refused
                    ));
                }
                text
            }
            (Category::Failed, read_only) => {
                let error = error
                    .clone()
                    .unwrap_or_else(|| t_in!(lang, "crew_telegram_error_unknown"));
                if read_only.is_some() {
                    t_in!(
                        lang,
                        "crew_telegram_task_failed_read_only",
                        name = name,
                        error = error
                    )
                } else {
                    t_in!(
                        lang,
                        "crew_telegram_task_failed",
                        name = name,
                        error = error
                    )
                }
            }
            _ => return None,
        },
        Body::Unanswered { tool } => t_in!(
            lang,
            "cmd_hostd_approval_unanswered",
            crewmate = name,
            tool = tool.as_str()
        ),
        Body::Ask { question } => t_in!(
            lang,
            "crew_telegram_ask",
            name = name,
            question = question.as_str()
        ),
        Body::Plan {
            engine,
            account,
            window,
            used_pct,
            resets_at,
        } => plan(lang, engine, account, window, *used_pct, *resets_at),
        Body::Card(action) => parked(lang, r, action)?,
        Body::Budget { limit, used, max } => budget(lang, name, limit, *used, *max),
        Body::Accounts {
            engine,
            from,
            to,
            until,
        } => accounts(lang, name, engine, from, to, *until),
        Body::None => r.title.clone(),
        Body::Approval { .. } => return None,
    };
    Some(cut(text))
}

/// What a crewmate whose engine account is at its plan limit says: it moved to `to`, or (no `to`) waits for the return.
fn accounts(
    lang: &'static str,
    name: &str,
    engine: &str,
    from: &str,
    to: &str,
    until: u64,
) -> String {
    let who = |l: &str| {
        if l.is_empty() {
            engine.to_string()
        } else {
            format!("{engine} · {l}")
        }
    };
    if to.is_empty() {
        t_in!(
            lang,
            "crew_telegram_accounts_parked",
            name = name,
            engine = engine,
            until = clock(lang, until)
        )
    } else {
        t_in!(
            lang,
            "crew_telegram_accounts_moved",
            name = name,
            from = who(from),
            to = who(to)
        )
    }
}

/// "claude · Work is at 92% of its weekly window".
fn plan(
    lang: &'static str,
    engine: &str,
    account: &str,
    window: &str,
    used_pct: u32,
    resets_at: Option<u64>,
) -> String {
    let who = if account.is_empty() {
        engine.to_string()
    } else {
        format!("{engine} · {account}")
    };
    let window = match window {
        "5h" => t_in!(lang, "crew_telegram_plan_window_5h"),
        "week" => t_in!(lang, "crew_telegram_plan_window_week"),
        "month" => t_in!(lang, "crew_telegram_plan_window_month"),
        other => other.to_string(),
    };
    let text = t_in!(
        lang,
        "crew_telegram_plan",
        account = who,
        pct = u64::from(used_pct),
        window = window
    );
    match resets_at.and_then(|at| jiff::Timestamp::from_second(at as i64).ok()) {
        Some(at) => {
            let when = at.strftime("%d/%m %H:%M UTC").to_string();
            format!(
                "{text} {}",
                t_in!(lang, "crew_telegram_plan_resets", when = when)
            )
        }
        None => text,
    }
}

/// `until` (unix seconds) as a time of day in UTC, for a message that has no time zone of its own to say it in.
fn clock(_lang: &'static str, until: u64) -> String {
    let s = until % 86_400;
    format!("{:02}:{:02} UTC", s / 3600, (s % 3600) / 60)
}

/// What a crewmate at a daily limit says: the limit's own sentence, in its own unit.
fn budget(lang: &'static str, name: &str, limit: &str, used: f64, max: f64) -> String {
    match limit {
        "usd_per_day" => t_in!(
            lang,
            "crew_telegram_budget_usd",
            name = name,
            used = format!("{used:.2}"),
            max = format!("{max:.2}")
        ),
        "tasks_per_day" => t_in!(
            lang,
            "crew_telegram_budget_tasks",
            name = name,
            used = used as u64,
            max = max as u64
        ),
        _ => t_in!(
            lang,
            "crew_telegram_budget_tokens",
            name = name,
            used = used as u64,
            max = max as u64
        ),
    }
}

/// The message of a card that has no buttons: what the task waits for. `None` for the two cards the bridge sends with
/// Override and Retry (`Refused`, `ProveUi`, `UnattendedEngine`).
fn parked(lang: &'static str, r: &Report, action: &TaskAction) -> Option<String> {
    let name = r.crewmate.as_str();
    Some(match action {
        TaskAction::Choose { question, options } => t_in!(
            lang,
            "crew_telegram_parked_choose",
            name = name,
            question = question.as_str(),
            options = options
                .iter()
                .map(|o| format!("- {o}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        TaskAction::Input { label, reason, .. } => t_in!(
            lang,
            "crew_telegram_parked_input",
            name = name,
            label = label.as_str(),
            reason = reason.as_str()
        ),
        TaskAction::ProvideSecret { label, reason, .. } => t_in!(
            lang,
            "crew_telegram_parked_secret",
            name = name,
            label = label.as_str(),
            reason = reason.as_str()
        ),
        TaskAction::ConnectGithub { reason } => t_in!(
            lang,
            "crew_telegram_parked_connect_github",
            name = name,
            reason = reason.as_str()
        ),
        TaskAction::SignInEngine { engine } => t_in!(
            lang,
            "crew_telegram_parked_sign_in",
            name = name,
            engine = engine.as_str()
        ),
        TaskAction::AddTrigger { reason, .. } => t_in!(
            lang,
            "crew_telegram_parked_add_trigger",
            name = name,
            reason = reason.as_str()
        ),
        TaskAction::Dropped { trigger_id, .. } => t_in!(
            lang,
            "crew_telegram_parked_dropped",
            name = name,
            trigger = trigger_id.as_str()
        ),
        // Told as a budget report (`Report::budget`), once a day, not as a card.
        TaskAction::Budget { .. } => return None,
        // Told as an accounts report (`Report::accounts`), once a day.
        TaskAction::EngineLimit { .. } => return None,
        TaskAction::Delegation {
            from_name,
            objective,
            context,
            context_chars,
            paths,
            ..
        } => {
            let mut told = t_in!(
                lang,
                "crew_telegram_parked_delegation",
                name = name,
                from = crate::crew::delegation::text::clean_name(from_name),
                objective = objective.as_str()
            );
            // What the recipient will read besides the objective: how much, and where it starts.
            if *context_chars > 0 || !paths.is_empty() {
                let start: String = context
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(300)
                    .collect();
                told.push('\n');
                told.push_str(&t_in!(
                    lang,
                    "crew_telegram_parked_delegation_detail",
                    chars = context_chars.to_string(),
                    context = start.as_str(),
                    paths = paths.len().to_string()
                ));
            }
            told
        }
        TaskAction::UncertainCall { calls, .. } => t_in!(
            lang,
            "crew_telegram_parked_uncertain",
            name = name,
            calls = calls
                .iter()
                .map(|c| format!("`{}`", c.summary))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TaskAction::Approval(c) => t_in!(
            lang,
            "crew_telegram_parked_approval",
            name = name,
            tool = c.tool.as_str(),
            hours = c
                .expires_at
                .saturating_sub(crate::crew::now_s())
                .div_ceil(3600)
                .to_string()
        ),
        TaskAction::Refused { .. }
        | TaskAction::ProveUi { .. }
        | TaskAction::UnattendedEngine { .. } => return None,
    })
}

/// "Eduardo (via Koatla)": a person outside the crew with the app they came through.
pub(crate) fn end_user_who(lang: &'static str, name: &str, via: Option<&str>) -> String {
    match via {
        Some(via) => t_in!(lang, "crew_telegram_end_user_who", name = name, via = via),
        None => name.to_string(),
    }
}

/// The message of a `choose` or `input` card that waits for the end user `who` (#1394): the crew's members read it and cannot
/// answer it, so it never says "Answer in the Atlas app". `None` for any other card.
pub(super) fn waiting_for_end_user(
    lang: &'static str,
    r: &Report,
    who: &crate::crew::author::Author,
) -> Option<String> {
    let Body::Card(action) = &r.body else {
        return None;
    };
    let name = r.crewmate.as_str();
    let who = end_user_who(lang, &who.name, who.via.as_deref());
    Some(cut(match action {
        TaskAction::Choose { question, options } => t_in!(
            lang,
            "crew_telegram_parked_choose_end_user",
            who = who.as_str(),
            name = name,
            question = question.as_str(),
            options = options
                .iter()
                .map(|o| format!("- {o}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        TaskAction::Input { label, reason, .. } => t_in!(
            lang,
            "crew_telegram_parked_input_end_user",
            who = who.as_str(),
            name = name,
            label = label.as_str(),
            reason = reason.as_str()
        ),
        _ => return None,
    }))
}

/// One message for `o.count` reports of one key: "Ana: failed 10 times in the last minute" for a burst of failures
/// (and of finished tasks), the latest report with how many more it stands for for any other, and for reports that
/// quiet hours held.
pub(super) fn counted(lang: &'static str, o: &Out, window_min: u32) -> String {
    let r = &o.report;
    let name = r.crewmate.as_str();
    if o.span == Span::Window
        && matches!(r.body, Body::Outcome { .. })
        && matches!(r.category, Category::Done | Category::Failed)
    {
        return match r.category {
            Category::Done => t_in!(
                lang,
                "crew_telegram_burst_done",
                name = name,
                count = o.count,
                minutes = window_min
            ),
            _ => t_in!(
                lang,
                "crew_telegram_burst_failed",
                name = name,
                count = o.count,
                minutes = window_min
            ),
        };
    }
    let latest = single(lang, r).unwrap_or_else(|| r.title.clone());
    let others = o.count.saturating_sub(1);
    cut(match o.span {
        Span::Window => t_in!(
            lang,
            "crew_telegram_more_in_window",
            text = latest,
            others = others,
            minutes = window_min
        ),
        Span::Held => t_in!(
            lang,
            "crew_telegram_more_held",
            text = latest,
            others = others
        ),
    })
}
