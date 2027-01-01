//! A channel on disk (`channel.json` and the thread), and telling the clients it changed.

use super::*;

pub(super) fn root(hub: &Hub) -> PathBuf {
    hub.dir.join("channels")
}

/// The folder of a channel; none for an id hostd did not make.
pub(super) fn dir_of(hub: &Hub, id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| root(hub).join(id))
}

pub(super) fn load(hub: &Hub, id: &str) -> Result<Channel, Failure> {
    let dir = dir_of(hub, id).ok_or_else(|| not_found(id))?;
    let bytes = std::fs::read(dir.join("channel.json")).map_err(|_| not_found(id))?;
    serde_json::from_slice(&bytes).map_err(|_| not_found(id))
}

pub(super) fn all(hub: &Hub) -> Vec<Channel> {
    std::fs::read_dir(root(hub))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| load(hub, &e.file_name().into_string().ok()?).ok())
        .collect()
}

pub(super) fn store_failed(e: std::io::Error) -> Failure {
    fail(STORE, json!({}), format!("cannot keep the channel: {e}"))
}

pub(super) fn save(hub: &Hub, c: &Channel) -> Result<(), Failure> {
    let dir = root(hub).join(&c.id);
    std::fs::create_dir_all(&dir).map_err(store_failed)?;
    let bytes = serde_json::to_vec(c).unwrap_or_default();
    write_atomic(&dir.join("channel.json"), &bytes, Mode::OwnerOnly).map_err(store_failed)
}

pub(super) fn lines(dir: &Path) -> Vec<Line> {
    std::fs::read_to_string(dir.join("thread.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Write the next line of the thread.
pub(super) fn say(hub: &Hub, c: &mut Channel, mut line: Line) -> Result<u64, Failure> {
    use std::io::Write as _;
    c.seq += 1;
    line.seq = c.seq;
    line.at = now_ms();
    c.updated_ms = line.at;
    let dir = root(hub).join(&c.id);
    std::fs::create_dir_all(&dir).map_err(store_failed)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("thread.jsonl"))
        .map_err(store_failed)?;
    let mut text = serde_json::to_string(&line).unwrap_or_default();
    text.push('\n');
    file.write_all(text.as_bytes()).map_err(store_failed)?;
    Ok(line.seq)
}

pub(super) fn line(who: &str, name: &str, text: &str) -> Line {
    Line {
        seq: 0,
        at: 0,
        who: who.into(),
        name: name.into(),
        text: text.into(),
        to: Vec::new(),
        note: None,
        why: None,
    }
}

pub(super) fn note(
    hub: &Hub,
    c: &mut Channel,
    code: &str,
    member: Option<&Member>,
    why: Option<&str>,
) {
    let mut l = line("atlas", member.map_or("", |m| &m.name), "");
    l.note = Some(code.into());
    l.why = why.map(str::to_string);
    l.to = member.map(|m| vec![m.item.clone()]).unwrap_or_default();
    if let Err(e) = say(hub, c, l) {
        // i18n-ignore: log
        eprintln!("atlas hostd: channel {}: {}", c.id, String::from(e));
    }
}

pub(super) fn changed(hub: &Hub, id: &str) {
    hub.broadcast(
        json!({"ev": "channel_changed", "event": "channel_changed", "id": id}).to_string(),
    );
}
