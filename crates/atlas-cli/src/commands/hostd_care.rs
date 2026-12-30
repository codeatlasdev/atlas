//! What `atlas hostd --check` and `atlas doctor` say of hostd's own record (`atlas_host::care`, #1570).

use atlas_host::care::Report;
use atlas_i18n::t_in;

use super::doctor_checks::{Check, Status};

/// What `atlas hostd --check` prints before whether hostd runs.
pub fn print(dir: &std::path::Path) {
    let care = atlas_host::care::read(dir).unwrap_or_default();
    for line in lines(atlas_i18n::lang(), &care) {
        println!("{line}");
    }
}

/// The doctor's row about hostd's own record; none when nothing is wrong.
pub fn check(tag: &str, care: &Report) -> Option<Check> {
    let lines = lines(tag, care);
    (!lines.is_empty()).then(|| Check {
        name: "host health",
        status: Status::Warn,
        detail: lines.join(" "),
        fix: Some("atlas hostd --check".into()),
    })
}

/// One sentence per thing a person should know; empty when nothing is wrong.
pub fn lines(tag: &str, care: &Report) -> Vec<String> {
    let mut out: Vec<String> = care
        .last_end
        .as_ref()
        .and_then(|e| e.sentence(tag))
        .into_iter()
        .collect();
    out.extend(care.parts_off.iter().map(|o| {
        t_in!(
            tag,
            "cmd_hostd_part_off",
            part = o.part.name(),
            why = o.code.clone()
        )
    }));
    if care.login_ended {
        out.push(t_in!(tag, "cmd_hostd_login_ended"));
    }
    if let Some(s) = care.stuck.as_ref().and_then(|s| s.sample.as_ref()) {
        out.push(t_in!(
            tag,
            "cmd_hostd_stuck",
            file = s.display().to_string()
        ));
    }
    if let Some(m) = care.memory {
        out.push(t_in!(
            tag,
            "cmd_hostd_large",
            size = format!("{} MB", m.bytes >> 20)
        ));
    }
    out.extend(care.damaged.iter().map(|d| {
        t_in!(
            tag,
            "cmd_hostd_damaged",
            file = d.file.display().to_string(),
            kept = d.kept_as.display().to_string()
        )
    }));
    out
}
