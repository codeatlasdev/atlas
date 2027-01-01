//! Images on a task (#209): what a user sends with a prompt (a screenshot, a photo of a screen), kept on the
//! crew server next to the task and shown to the agent as files in its work dir.
//!
//! The rules live here and nowhere else, so every way in (the apps' `crewmate_task`, a Telegram photo) is
//! held to the same ones:
//! - at most [`MAX_ATTACHMENTS`] per task, [`MAX_BYTES`] each;
//! - png, jpeg, webp or gif **by the file's own first bytes**: the declared mime is never believed;
//! - the name is the sender's, so it is reduced to one safe path component ([`safe_name`]): a `../` or an
//!   absolute path can never leave the task's folder.
//!
//! On disk: `<crewmate dir>/attachments/<task id>/<name>` is the task's copy (the source of truth the apps
//! fetch with `crewmate_attachment`); `<work dir>/.atlas/attachments/<task id>/<name>` is the agent's copy,
//! rewritten each time the task starts so a restart or an edited work tree never loses it.
//!
//! A line on the hostd protocol is at most 1 MiB (`protocol::MAX_LINE_BYTES`, both ways), so bytes travel in
//! pieces of [`CHUNK`]: `crewmate_attachment_put` uploads, `crewmate_attachment` downloads. An image small
//! enough for one line may instead ride inline in `crewmate_task` itself.

use std::io;
use std::path::{Path, PathBuf};

use atlas_core::progress::{Coded, Failure};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::spawn::layout;
use super::store::CrewStore;

/// Images a task takes.
pub(crate) const MAX_ATTACHMENTS: usize = 4;
/// The largest image, in bytes (5 MiB).
pub(crate) const MAX_BYTES: usize = 5 * 1024 * 1024;
/// Raw bytes per protocol line: base64 makes 4/3 of it, well under `MAX_LINE_BYTES`.
pub(crate) const CHUNK: usize = 512 * 1024;
/// `args: {max_bytes, name}`.
pub(crate) const TOO_BIG: &str = "crew.attachment.too_big";
/// `args: {max}`.
pub(crate) const TOO_MANY: &str = "crew.attachment.too_many";
/// What a file that is no picture is said to be.
const FILE_MIME: &str = "application/octet-stream";

pub(crate) fn too_big(name: &str) -> Failure {
    let why = format!("{} is over {} MiB", shown(name), MAX_BYTES / (1024 * 1024));
    Coded::new(
        TOO_BIG,
        serde_json::json!({"max_bytes": MAX_BYTES, "name": name}),
        why,
    )
    .into()
}

pub(crate) fn too_many(max: usize, why: String) -> Failure {
    Coded::new(TOO_MANY, serde_json::json!({ "max": max }), why).into()
}

/// The longest file name kept, in bytes.
const MAX_NAME: usize = 100;

/// An image kept with a task: what `Task.attachments` holds and the apps read. The bytes are never in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    /// A single safe path component, unique within its task.
    pub name: String,
    /// `image/png|jpeg|webp|gif`, from the bytes.
    pub mime: String,
    pub bytes_len: u64,
    /// Lowercase hex SHA-256 of the bytes.
    pub sha256: String,
    /// Where the agent finds it, relative to its work dir: `.atlas/attachments/<task id>/<name>`.
    pub path: String,
    /// Who attached it: `"agent"` for a capture the crewmate took, empty for what the owner sent (left out of
    /// the JSON then, so records and clients that predate this read exactly what they always did).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

/// [`Attachment::source`] of the captures an agent took.
pub(crate) const SOURCE_AGENT: &str = "agent";
/// Images the agent may attach to one task (captures: a matrix is up to 16 a call). Not the owner's cap.
pub(crate) const MAX_AGENT_ATTACHMENTS: usize = 32;
/// Agent images a `ui` task needs before it is `done` (before and after).
pub(crate) const PROOF_IMAGES: usize = 2;

/// The image kind of `bytes` by its signature, `None` for anything else (an SVG, a PDF, a renamed `.exe`).
pub(crate) fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The extension a kind gets when the sender's name has none that fits.
fn ext(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        _ => "webp",
    }
}

/// `name` as one path component that stays inside a folder: its last path segment, with every character
/// outside `[A-Za-z0-9._-]` turned into `_`, no leading dot, cut to [`MAX_NAME`]. Its extension is made to
/// match `mime` (the bytes decide what the file is, not what the sender called it).
pub(crate) fn safe_name(name: &str, mime: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let (stem, sent_ext) = cleaned.rsplit_once('.').unwrap_or((&cleaned, ""));
    let stem = stem.trim_matches(|c| c == '.' || c == '_');
    let picture = mime != FILE_MIME;
    let stem = if stem.is_empty() {
        if picture { "image" } else { "file" }
    } else {
        stem
    };
    let ext = if picture {
        ext(mime)
    } else {
        &sent_ext[..sent_ext.len().min(16)]
    };
    let mut name: String = stem.chars().take(MAX_NAME - 1 - ext.len().max(4)).collect();
    if !ext.is_empty() {
        name.push('.');
        name.push_str(ext);
    }
    name
}

/// One image as it arrives, before it is stored.
pub(crate) struct Incoming {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Check `images` and turn them into the records the task keeps. Refused with a message the sender can
/// read: too many, empty, over [`MAX_BYTES`], not an image by its bytes. Names are made safe and unique
/// (`a.png`, `a-2.png`) in order. Nothing is written.
#[cfg(test)]
pub(crate) fn check(
    task_id: &str,
    images: &[Incoming],
) -> Result<Vec<(Attachment, Vec<u8>)>, Failure> {
    if images.len() > MAX_ATTACHMENTS {
        return Err(too_many(
            MAX_ATTACHMENTS,
            format!(
                "a task takes at most {MAX_ATTACHMENTS} files, got {}",
                images.len()
            ),
        ));
    }
    check_more(task_id, &[], images)
}

/// [`check`] for images that join the `taken` ones: the names it makes are unique against those too, and
/// the count is not capped here (the caller owns the cap: [`add`]).
fn check_more(
    task_id: &str,
    taken: &[Attachment],
    images: &[Incoming],
) -> Result<Vec<(Attachment, Vec<u8>)>, Failure> {
    let mut out: Vec<(Attachment, Vec<u8>)> = Vec::with_capacity(images.len());
    for img in images {
        if img.bytes.is_empty() {
            return Err(format!("{} is empty", shown(&img.name)).into());
        }
        if img.bytes.len() > MAX_BYTES {
            return Err(too_big(&img.name));
        }
        let mime = sniff(&img.bytes).unwrap_or(FILE_MIME);
        let mut name = safe_name(&img.name, mime);
        let mut n = 2;
        while out.iter().any(|(a, _)| a.name == name) || taken.iter().any(|a| a.name == name) {
            let (stem, e) = match name.rsplit_once('.') {
                Some((stem, e)) => (stem, format!(".{e}")),
                None => (name.as_str(), String::new()),
            };
            let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-');
            name = format!("{stem}-{n}{e}");
            n += 1;
        }
        let mut sha = Sha256::new();
        sha.update(&img.bytes);
        out.push((
            Attachment {
                path: format!("{}/{task_id}/{name}", WORK_SUBDIR),
                name,
                mime: mime.to_string(),
                bytes_len: img.bytes.len() as u64,
                sha256: hex::encode(sha.finalize()),
                source: String::new(),
            },
            img.bytes.clone(),
        ));
    }
    Ok(out)
}

/// A name for an error message: the sender's, shortened and printable.
fn shown(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    if n.is_empty() {
        "an image".to_string()
    } else {
        format!("\"{n}\"")
    }
}

/// Where the agent's copies live inside its work dir.
pub(crate) const WORK_SUBDIR: &str = ".atlas/attachments";

/// `<crewmate dir>/attachments/<task id>/`
pub(crate) fn task_dir(store: &CrewStore, crewmate_id: &str, task_id: &str) -> PathBuf {
    store
        .crewmate_dir(crewmate_id)
        .join("attachments")
        // tree-access: task_id is a stored task's id: hostd's own (task.id) or the one `hook_server::task_of_pane` found in the store
        .join(task_id)
}

/// Write the checked images under the task's folder (0600). Either all land or the folder is removed.
pub(crate) fn save(
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    files: &[(Attachment, Vec<u8>)],
) -> io::Result<()> {
    let dir = task_dir(store, crewmate_id, task_id);
    for (a, bytes) in files {
        if let Err(e) = crate::paths::write_private(&dir.join(&a.name), bytes) {
            // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    }
    Ok(())
}

/// The bytes of one stored image, `name` being one of the task's recorded names (anything else is a miss:
/// the name is looked up in the record, never joined to a path as given).
pub(crate) fn read(
    store: &CrewStore,
    crewmate_id: &str,
    task: &super::store::Task,
    name: &str,
) -> Result<(Attachment, Vec<u8>), String> {
    let a = task
        .attachments
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| format!("task {} has no attachment {name:?}", task.id))?;
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    let bytes = std::fs::read(task_dir(store, crewmate_id, &task.id).join(&a.name))
        .map_err(|e| format!("attachment {name:?} cannot be read: {e}"))?;
    Ok((a.clone(), bytes))
}

/// Copy the task's images into `work_dir/.atlas/attachments/<task id>/` for the agent (readable by it, never
/// following a link in its tree), and return the
/// paths (relative to the work dir) that now exist. An image whose stored copy is gone is skipped and
/// named in hostd's log: the task still runs, the prompt only lists what the agent can open.
pub(crate) fn stage(
    store: &CrewStore,
    crewmate_id: &str,
    task: &super::store::Task,
    work_dir: &Path,
) -> Vec<String> {
    let names: Vec<&str> = task.attachments.iter().map(|a| a.name.as_str()).collect();
    stage_named(store, crewmate_id, &task.id, &names, work_dir)
}

/// [`stage`] for the stored images of task `task_id` called `names` only: what the `capture` tool just took, so
/// the paths it answers with are files already, not after the next start. `names` are the task's recorded names
/// (never joined to a path as given by a client: they come from [`store_agent`]).
pub(crate) fn stage_named<S: AsRef<str>>(
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    names: &[S],
    work_dir: &Path,
) -> Vec<String> {
    let mut staged = vec![];
    for name in names {
        let name = name.as_ref();
        let src = task_dir(store, crewmate_id, task_id).join(name);
        let rel = format!("{WORK_SUBDIR}/{task_id}/{name}");
        // The checkout is the crewmate's: every component is opened without following a link (N5).
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        let copied = std::fs::File::open(&src)
            .and_then(|mut f| layout::write_beneath(work_dir, &rel, &mut f));
        match copied {
            Ok(()) => staged.push(rel),
            // i18n-ignore: log
            Err(e) => eprintln!("atlas crew: attachment {name} of task {task_id} not staged: {e}"),
        }
    }
    if !staged.is_empty() {
        keep_out_of_git(work_dir);
    }
    staged
}

/// Put a `.gitignore` of `*` in `.atlas/attachments/`, so an agent's `git add -A` never commits the user's
/// screenshots (the project's own `.gitignore` is never touched, and the file ignores itself too). It is
/// hostd's own file in a directory hostd made: the checkout and its `.git` are the crewmate's, and hostd
/// neither runs git in them nor edits what is inside `.git`. Best effort.
pub(crate) fn keep_out_of_git(work_dir: &Path) {
    let ignore = format!("{WORK_SUBDIR}/.gitignore");
    let _ = layout::write_beneath(work_dir, &ignore, &mut &b"*\n"[..]);
}

/// The line of the prompt that names the task's images, empty without any. Ours, not the sender's: it holds
/// only paths built from sanitized names, so it goes before the (possibly untrusted) task text.
pub(crate) fn prompt_block(staged: &[String], attached: &[Attachment]) -> String {
    if staged.is_empty() {
        return String::new();
    }
    let list = staged.join(", ");
    let pictures = attached.iter().all(|a| a.mime.starts_with("image/"));
    let (what, open) = if pictures {
        ("image", "Open and look at")
    } else {
        ("file", "Open and read")
    };
    let (many, it) = if staged.len() == 1 {
        ("", "it")
    } else {
        ("s", "them")
    };
    format!(
        "The user attached {} {what}{many} to this task, in your working directory: {list}. {open} {it} before you answer.\n\n",
        staged.len(),
    )
}

/// A reply piece of a stored image, for `crewmate_attachment`: `limit` is clamped to [`CHUNK`].
pub(crate) fn piece(bytes: &[u8], offset: u64, limit: Option<u64>) -> (String, bool) {
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(bytes.len());
    let n = usize::try_from(limit.unwrap_or(CHUNK as u64))
        .unwrap_or(CHUNK)
        .clamp(1, CHUNK);
    let end = (start + n).min(bytes.len());
    (B64.encode(&bytes[start..end]), end >= bytes.len())
}

/// The `crewmate_attachment` reply for the piece of `bytes` at `offset`. Built here for the handler and for
/// the contract fixtures both apps read, so they cannot drift.
pub(crate) fn reply(
    a: &Attachment,
    bytes: &[u8],
    offset: u64,
    limit: Option<u64>,
) -> serde_json::Value {
    let (data_b64, last) = piece(bytes, offset, limit);
    serde_json::json!({
        "name": a.name,
        "mime": a.mime,
        "bytes_len": a.bytes_len,
        "offset": offset,
        "data_b64": data_b64,
        "last": last,
    })
}

/// Decode a sender's base64, refusing early what could never fit so a huge string is not decoded at all.
pub(crate) fn decode(name: &str, data_b64: &str) -> Result<Vec<u8>, Failure> {
    if data_b64.len() > MAX_BYTES.div_ceil(3) * 4 + 4 {
        return Err(too_big(name));
    }
    B64.decode(data_b64.trim())
        .map_err(|_| format!("{} is not valid base64", shown(name)).into())
}

/// One image in a `crewmate_task`: its bytes inline (`data_b64`, for one that fits a protocol line) or
/// by the id of an upload (`crewmate_attachment_put`). The `mime` a client declares is ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Sent {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub data_b64: Option<String>,
    #[serde(default)]
    pub upload: Option<String>,
}

/// An upload id is a client-chosen token that becomes a folder name: only `[A-Za-z0-9_-]`, 8 to 64 long.
fn valid_upload(id: &str) -> bool {
    (8..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `<crewmate dir>/uploads/<upload id>/`: pieces of images on their way, before a task owns them.
fn upload_dir(store: &CrewStore, crewmate_id: &str, upload: &str) -> PathBuf {
    store.crewmate_dir(crewmate_id).join("uploads").join(upload)
}

/// How long an upload may sit without a new piece before it is thrown away (an app killed mid-send, a network
/// that dropped). Each piece renews it.
pub(crate) const UPLOAD_TTL: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Unfinished uploads one crewmate may hold at once: two tasks' worth of images. A new upload past this is
/// refused; continuing one that exists never is. Together with the 5 MiB cap per upload and the TTL it bounds
/// what a client (or bad luck over months) can leave on the crew server's disk.
const MAX_LIVE_UPLOADS: usize = MAX_ATTACHMENTS * 2;

/// The upload dirs of `uploads` (a crewmate's `uploads/`): real directories with a valid upload id for a name.
/// A stray file or an odd name is not ours and is never listed, so never removed.
fn upload_dirs(uploads: &Path) -> Vec<PathBuf> {
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    let Ok(rd) = std::fs::read_dir(uploads) else {
        return vec![];
    };
    rd.filter_map(Result::ok)
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| e.file_name().to_str().is_some_and(valid_upload))
        .map(|e| e.path())
        .collect()
}

fn live_uploads(uploads: &Path) -> usize {
    upload_dirs(uploads).len()
}

/// When an upload last got a piece: its `seq` file is rewritten by every one. A dir without it (a crash between
/// creating the dir and the first write) falls back to the dir's own time, so it too ages out.
fn upload_touched(dir: &Path) -> Option<std::time::SystemTime> {
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    std::fs::metadata(dir.join("seq"))
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        .or_else(|_| std::fs::metadata(dir))
        .and_then(|m| m.modified())
        .ok()
}

/// Remove the uploads of one `uploads/` dir that are older than [`UPLOAD_TTL`]. Best effort, logged: a sweep
/// that cannot remove something must never fail the upload that triggered it.
fn sweep_dir(uploads: &Path) {
    let now = std::time::SystemTime::now();
    for dir in upload_dirs(uploads) {
        let stale = upload_touched(&dir)
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > UPLOAD_TTL);
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        if stale && let Err(e) = std::fs::remove_dir_all(&dir) {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: stale upload {} not removed: {e}",
                dir.display()
            );
        }
    }
}

/// Remove every crewmate's stale uploads. Run when the crew server starts: an upload abandoned before a restart
/// would otherwise wait for its crewmate's next upload to be noticed, and a crewmate that never uploads again
/// would keep it forever.
pub(crate) fn sweep_stale_uploads(store: &CrewStore) {
    for c in store.list_crewmate_dirs() {
        sweep_dir(&c.join("uploads"));
    }
}

/// Stage piece `seq` of upload `upload`. Pieces arrive in order from 0 (a gap, a repeat or a piece over
/// [`CHUNK`] is refused), and the whole may never pass [`MAX_BYTES`]: a client cannot fill the disk with
/// an upload it never finishes. Returns the bytes staged so far.
pub(crate) fn put_piece(
    store: &CrewStore,
    crewmate_id: &str,
    upload: &str,
    seq: u32,
    data_b64: &str,
) -> Result<u64, Failure> {
    use std::io::Write as _;
    if !valid_upload(upload) {
        return Err("upload must be 8 to 64 letters, digits, - or _"
            .to_string()
            .into());
    }
    if data_b64.len() > CHUNK.div_ceil(3) * 4 + 4 {
        return Err(format!("a piece is at most {} KiB", CHUNK / 1024).into());
    }
    let bytes = B64
        .decode(data_b64.trim())
        .map_err(|_| "piece is not valid base64".to_string())?;
    // Before this one is looked at: whatever was abandoned is thrown away, so a stale upload never counts
    // against the limit below. A crewmate can only ever hold so many unfinished uploads.
    let uploads = store.crewmate_dir(crewmate_id).join("uploads");
    sweep_dir(&uploads);
    let dir = upload_dir(store, crewmate_id, upload);
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    if !dir.exists() && live_uploads(&uploads) >= MAX_LIVE_UPLOADS {
        return Err(format!(
            "too many unfinished uploads ({MAX_LIVE_UPLOADS}); send the task or wait"
        )
        .into());
    }
    let file = dir.join("data");
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    let have = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    let expected = std::fs::read_to_string(dir.join("seq"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    if seq != expected {
        return Err(format!("expected piece {expected}, got {seq}").into());
    }
    if have + bytes.len() as u64 > MAX_BYTES as u64 {
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        let _ = std::fs::remove_dir_all(&dir);
        return Err(too_big(upload));
    }
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    atlas_core::sys::owner_only(std::fs::OpenOptions::new().create(true).append(true))
        .open(&file)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| format!("upload: {e}"))?;
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    std::fs::write(dir.join("seq"), (seq + 1).to_string()).map_err(|e| e.to_string())?;
    Ok(have + bytes.len() as u64)
}

/// The staged bytes of `upload`, which is then removed (an upload belongs to one task).
fn take_upload(store: &CrewStore, crewmate_id: &str, upload: &str) -> Result<Vec<u8>, String> {
    if !valid_upload(upload) {
        return Err("upload must be 8 to 64 letters, digits, - or _".into());
    }
    let dir = upload_dir(store, crewmate_id, upload);
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    let bytes = std::fs::read(dir.join("data"))
        .map_err(|_| format!("upload {upload} was not found (send its pieces first)"))?;
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    let _ = std::fs::remove_dir_all(&dir);
    Ok(bytes)
}

/// Remove the staged pieces of `uploads` (a task that was refused must not leave its images on disk).
pub(crate) fn discard_uploads(store: &CrewStore, crewmate_id: &str, sent: &[Sent]) {
    for u in sent.iter().filter_map(|s| s.upload.as_deref()) {
        if valid_upload(u) {
            // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
            let _ = std::fs::remove_dir_all(upload_dir(store, crewmate_id, u));
        }
    }
}

/// The images of a `crewmate_task`, decoded and read from their uploads, ready for [`check`]. An item with
/// neither bytes nor an upload, or with both, is refused.
pub(crate) fn resolve(
    store: &CrewStore,
    crewmate_id: &str,
    sent: &[Sent],
) -> Result<Vec<Incoming>, Failure> {
    if sent.len() > MAX_ATTACHMENTS {
        return Err(too_many(
            MAX_ATTACHMENTS,
            format!(
                "a task takes at most {MAX_ATTACHMENTS} files, got {}",
                sent.len()
            ),
        ));
    }
    sent.iter()
        .map(|s| {
            let bytes = match (&s.data_b64, &s.upload) {
                (Some(d), None) => decode(&s.name, d)?,
                (None, Some(u)) => take_upload(store, crewmate_id, u)?,
                _ => {
                    return Err(format!(
                        "{} needs data_b64 or upload, not both or neither",
                        shown(&s.name)
                    )
                    .into());
                }
            };
            Ok(Incoming {
                name: s.name.clone(),
                bytes,
            })
        })
        .collect()
}

pub(crate) fn not_a_picture(name: &str) -> Failure {
    format!("{} is not a png, jpeg, webp or gif image", shown(name)).into()
}

/// Check `images`, store them and record them on `task` (`task.attachments`). The one door every way in
/// goes through (the apps' `crewmate_task`, a Telegram photo). Nothing is left on disk when it fails.
pub(crate) fn attach(
    store: &CrewStore,
    crewmate_id: &str,
    task: &mut super::store::Task,
    images: &[Incoming],
) -> Result<(), Failure> {
    add(store, crewmate_id, task, images, "")
}

/// [`attach`] for images that join the ones the task already has: the owner's marked screenshot with a
/// retry (`source` ""), or the agent's captures ([`SOURCE_AGENT`]). Names stay unique against what is
/// there, and the cap is the task's total for that source ([`MAX_ATTACHMENTS`] for the owner,
/// [`MAX_AGENT_ATTACHMENTS`] for the agent). Nothing is left on disk when it fails.
pub(crate) fn add(
    store: &CrewStore,
    crewmate_id: &str,
    task: &mut super::store::Task,
    images: &[Incoming],
    source: &str,
) -> Result<(), Failure> {
    if images.is_empty() {
        return Ok(());
    }
    let cap = if source == SOURCE_AGENT {
        MAX_AGENT_ATTACHMENTS
    } else {
        MAX_ATTACHMENTS
    };
    let have = task
        .attachments
        .iter()
        .filter(|a| a.source == source)
        .count();
    if have + images.len() > cap {
        return Err(too_many(
            cap,
            format!(
                "a task takes at most {cap} {}files, it has {have} and {} more were sent",
                if source == SOURCE_AGENT {
                    "capture "
                } else {
                    ""
                },
                images.len()
            ),
        ));
    }
    // What the agent says it captured is shown as a picture: it must be one.
    if source == SOURCE_AGENT
        && let Some(other) = images.iter().find(|i| sniff(&i.bytes).is_none())
    {
        return Err(not_a_picture(&other.name));
    }
    let mut files = check_more(&task.id, &task.attachments, images)?;
    for (a, _) in &mut files {
        a.source = source.to_string();
    }
    save(store, crewmate_id, &task.id, &files).map_err(|e| format!("attachment: {e}"))?;
    task.attachments.extend(files.into_iter().map(|(a, _)| a));
    Ok(())
}

/// Store the agent's `files` (PNGs a capture wrote) as images of the task `task_id`, source
/// [`SOURCE_AGENT`], and return the names they are kept under. Runs from the hook route while the runner
/// holds its own copy of the task: it records on the stored task in one locked step
/// (`CrewStore::update_task`), and the runner's own writes keep the attachments it finds there
/// (`CrewStore::append_runner_state`).
pub(crate) fn store_agent(
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    files: &[PathBuf],
) -> Result<Vec<String>, String> {
    let incoming = files
        .iter()
        .map(|f| {
            Ok(Incoming {
                name: f
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| format!("bad file name: {}", f.display()))?
                    .to_string(),
                // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
                bytes: std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    store
        .update_task(crewmate_id, task_id, |task| {
            let before = task.attachments.len();
            add(store, crewmate_id, task, &incoming, SOURCE_AGENT).map_err(String::from)?;
            Ok(task.attachments[before..]
                .iter()
                .map(|a| a.name.clone())
                .collect())
        })?
        .map(|(_, names)| names)
        .ok_or_else(|| format!("task {task_id} not found"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const JPG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10];

    fn img(name: &str, bytes: &[u8]) -> Incoming {
        Incoming {
            name: name.into(),
            bytes: bytes.to_vec(),
        }
    }

    // The declared mime is the sender's word; the bytes are the file. Each kind by its signature,
    // and the formats that look like images but are not allowed (SVG can carry script).
    #[test]
    fn the_type_comes_from_the_bytes() {
        assert_eq!(sniff(PNG), Some("image/png"));
        assert_eq!(sniff(JPG), Some("image/jpeg"));
        assert_eq!(sniff(b"GIF89a\x01\0"), Some("image/gif"));
        assert_eq!(sniff(b"GIF87a\x01\0"), Some("image/gif"));
        assert_eq!(sniff(b"RIFF\x24\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"RIFF\x24\0\0\0WAVEfmt "), None, "RIFF is not WebP");
        assert_eq!(sniff(b"<svg xmlns='http://www.w3.org/2000/svg'/>"), None);
        assert_eq!(sniff(b"%PDF-1.7"), None);
        assert_eq!(sniff(b"MZ\x90\0"), None);
        assert_eq!(sniff(b""), None);
        assert_eq!(
            sniff(b"\x89PNG"),
            None,
            "a truncated signature is not a PNG"
        );
    }

    // A path in the name must never leave the task's folder, on either separator.
    #[test]
    fn a_name_is_one_safe_component() {
        for hostile in [
            "../../etc/passwd",
            "..\\..\\windows\\system32\\x.png",
            "/etc/shadow",
            "C:\\Users\\me\\a.png",
            "a/b/c.png",
            "..",
            ".",
            "",
            "....png",
            "a\0b.png",
            "sub/../..",
        ] {
            let n = safe_name(hostile, "image/png");
            assert!(
                !n.contains('/') && !n.contains('\\') && !n.contains('\0') && !n.starts_with('.'),
                "{hostile:?} -> {n:?}"
            );
            assert!(n.ends_with(".png"), "{hostile:?} -> {n:?}");
            assert!(
                Path::new(&n).components().count() == 1,
                "{hostile:?} -> {n:?}"
            );
        }
        assert_eq!(
            safe_name("shot 1 (final).PNG", "image/png"),
            "shot_1__final.png"
        );
        // The extension follows the bytes, not the sender: a JPEG called .png is saved .jpg.
        assert_eq!(safe_name("a.png", "image/jpeg"), "a.jpg");
        let long = "x".repeat(500);
        assert!(safe_name(&long, "image/png").len() <= MAX_NAME);
    }

    #[test]
    fn five_images_are_refused_and_four_are_taken() {
        let four: Vec<_> = (0..4).map(|i| img(&format!("{i}.png"), PNG)).collect();
        assert_eq!(check("t", &four).unwrap().len(), 4);
        let five: Vec<_> = (0..5).map(|i| img(&format!("{i}.png"), PNG)).collect();
        let e = String::from(check("t", &five).unwrap_err());
        assert!(e.contains("at most 4"), "{e}");
    }

    // The edge: exactly the cap passes, one byte over is refused.
    #[test]
    fn the_size_cap_is_five_mib_exactly() {
        let mut at = PNG.to_vec();
        at.resize(MAX_BYTES, 0);
        assert!(check("t", &[img("a.png", &at)]).is_ok());
        at.push(0);
        let e = String::from(check("t", &[img("a.png", &at)]).unwrap_err());
        assert!(e.contains("over 5 MiB"), "{e}");
    }

    #[test]
    fn an_empty_file_is_refused_and_a_script_named_as_a_picture_is_a_plain_file() {
        let empty = String::from(check("t", &[img("a.png", b"")]).unwrap_err());
        assert!(empty.contains("empty"), "{empty}");
        // Named .png, declared image/png by the client, but it is a script: never shown as a picture.
        let got = check("t", &[img("evil.png", b"#!/bin/sh\nrm -rf /")]).unwrap();
        assert_eq!(got[0].0.mime, FILE_MIME);
    }

    // Two screenshots with the same name (every phone camera roll does this) both survive.
    #[test]
    fn equal_names_are_made_unique_in_order() {
        let got = check(
            "t",
            &[
                img("shot.png", PNG),
                img("shot.png", PNG),
                img("shot.png", PNG),
            ],
        )
        .unwrap();
        let names: Vec<_> = got.iter().map(|(a, _)| a.name.as_str()).collect();
        assert_eq!(names, ["shot.png", "shot-2.png", "shot-3.png"]);
    }

    #[test]
    fn the_record_describes_the_bytes() {
        let got = check("task9", &[img("a.png", PNG)]).unwrap();
        let (a, bytes) = &got[0];
        assert_eq!(a.mime, "image/png");
        assert_eq!(a.bytes_len, PNG.len() as u64);
        assert_eq!(a.path, ".atlas/attachments/task9/a.png");
        assert_eq!(a.sha256.len(), 64);
        assert_eq!(bytes, PNG);
        // Same bytes, same hash; other bytes, other hash.
        let again = check("task9", &[img("b.png", PNG)]).unwrap();
        assert_eq!(again[0].0.sha256, a.sha256);
        let other = check("task9", &[img("c.jpg", JPG)]).unwrap();
        assert_ne!(other[0].0.sha256, a.sha256);
    }

    #[test]
    fn a_piece_is_at_most_a_chunk_and_the_last_says_so() {
        let bytes = vec![7u8; CHUNK * 2 + 10];
        let (a, last) = piece(&bytes, 0, None);
        assert!(!last);
        assert_eq!(B64.decode(a).unwrap().len(), CHUNK);
        let (b, last) = piece(&bytes, (CHUNK * 2) as u64, None);
        assert!(last);
        assert_eq!(B64.decode(b).unwrap().len(), 10);
        // A limit over the chunk is clamped; an offset past the end is an empty last piece.
        let (c, _) = piece(&bytes, 0, Some(u64::MAX));
        assert_eq!(B64.decode(c).unwrap().len(), CHUNK);
        let (d, last) = piece(&bytes, u64::MAX, None);
        assert!(last && d.is_empty());
    }

    #[test]
    fn a_huge_base64_string_is_refused_before_it_is_decoded() {
        let huge = "A".repeat(MAX_BYTES * 2);
        assert!(String::from(decode("a.png", &huge).unwrap_err()).contains("over 5 MiB"));
        assert!(String::from(decode("a.png", "!!!not base64").unwrap_err()).contains("base64"));
        assert_eq!(decode("a.png", &B64.encode(PNG)).unwrap(), PNG);
    }

    // ── abandoned uploads: an app killed mid-send must not keep a piece on the crew server forever ──

    fn upload_exists(store: &CrewStore, crewmate: &str, upload: &str) -> bool {
        upload_dir(store, crewmate, upload).exists()
    }

    /// Make `upload` look as if its last piece arrived `age` ago (the clock the sweep reads is its `seq` file).
    fn age_upload(store: &CrewStore, crewmate: &str, upload: &str, age: std::time::Duration) {
        let seq = upload_dir(store, crewmate, upload).join("seq");
        let f = std::fs::OpenOptions::new().write(true).open(seq).unwrap();
        f.set_modified(std::time::SystemTime::now() - age).unwrap();
    }

    fn piece_b64() -> String {
        B64.encode(PNG)
    }

    // The bug: nothing ever removed an upload whose task was never sent.
    #[test]
    fn an_upload_older_than_the_ttl_is_gone_after_the_next_put_of_another_upload() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        put_piece(&store, "c1", "stale-upload-01", 0, &piece_b64()).unwrap();
        put_piece(&store, "c1", "fresh-upload-01", 0, &piece_b64()).unwrap();
        age_upload(
            &store,
            "c1",
            "stale-upload-01",
            UPLOAD_TTL + std::time::Duration::from_secs(60),
        );

        put_piece(&store, "c1", "other-upload-01", 0, &piece_b64()).unwrap();

        assert!(
            !upload_exists(&store, "c1", "stale-upload-01"),
            "stale upload kept"
        );
        assert!(upload_exists(&store, "c1", "fresh-upload-01"));
        assert!(upload_exists(&store, "c1", "other-upload-01"));
    }

    // The edge: just inside the TTL is kept; and a slow but alive upload (a piece every few minutes) is never
    // swept, because each piece renews its clock.
    #[test]
    fn an_upload_inside_the_ttl_is_kept_and_each_piece_renews_it() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        put_piece(&store, "c1", "slow-upload-001", 0, &piece_b64()).unwrap();
        age_upload(
            &store,
            "c1",
            "slow-upload-001",
            UPLOAD_TTL - std::time::Duration::from_secs(60),
        );
        put_piece(&store, "c1", "other-upload-01", 0, &piece_b64()).unwrap();
        assert!(upload_exists(&store, "c1", "slow-upload-001"));

        // Its next piece renews the clock: aged to the brink again, still not stale after another put.
        put_piece(&store, "c1", "slow-upload-001", 1, &piece_b64()).unwrap();
        put_piece(&store, "c1", "other-upload-02", 0, &piece_b64()).unwrap();
        assert!(upload_exists(&store, "c1", "slow-upload-001"));
    }

    // One crewmate's stale uploads are not another's business, and never another crewmate's files.
    #[test]
    fn a_put_sweeps_only_its_own_crewmates_uploads() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        put_piece(&store, "c1", "stale-upload-01", 0, &piece_b64()).unwrap();
        age_upload(
            &store,
            "c1",
            "stale-upload-01",
            UPLOAD_TTL + std::time::Duration::from_secs(60),
        );
        put_piece(&store, "c2", "other-upload-01", 0, &piece_b64()).unwrap();
        assert!(upload_exists(&store, "c1", "stale-upload-01"));
    }

    #[test]
    fn the_new_upload_past_the_live_limit_is_refused_but_an_existing_one_continues() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        let limit = MAX_ATTACHMENTS * 2;
        for i in 0..limit {
            put_piece(
                &store,
                "c1",
                &format!("live-upload-{i:02}"),
                0,
                &piece_b64(),
            )
            .unwrap();
        }
        let e =
            String::from(put_piece(&store, "c1", "one-too-many-01", 0, &piece_b64()).unwrap_err());
        assert!(e.contains("too many unfinished uploads"), "{e}");
        assert!(
            !upload_exists(&store, "c1", "one-too-many-01"),
            "refused upload left a dir"
        );

        // Continuing any of the live ones is always allowed.
        put_piece(&store, "c1", "live-upload-00", 1, &piece_b64()).unwrap();
        put_piece(
            &store,
            "c1",
            &format!("live-upload-{:02}", limit - 1),
            1,
            &piece_b64(),
        )
        .unwrap();
        // Another crewmate has its own budget.
        put_piece(&store, "c2", "one-too-many-01", 0, &piece_b64()).unwrap();
    }

    // Taking an upload for a task frees its place; so does the sweep of a stale one.
    #[test]
    fn a_taken_or_swept_upload_gives_its_place_back() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        let limit = MAX_ATTACHMENTS * 2;
        for i in 0..limit {
            put_piece(
                &store,
                "c1",
                &format!("live-upload-{i:02}"),
                0,
                &piece_b64(),
            )
            .unwrap();
        }
        assert_eq!(take_upload(&store, "c1", "live-upload-00").unwrap(), PNG);
        put_piece(&store, "c1", "new-upload-0001", 0, &piece_b64()).unwrap();

        // Everything else goes stale: the next new upload sweeps them all first, so it is not refused.
        for i in 1..limit {
            age_upload(
                &store,
                "c1",
                &format!("live-upload-{i:02}"),
                UPLOAD_TTL + std::time::Duration::from_secs(60),
            );
        }
        put_piece(&store, "c1", "newer-upload-01", 0, &piece_b64()).unwrap();
        assert!(!upload_exists(&store, "c1", "live-upload-01"));
    }

    #[test]
    fn the_startup_sweep_removes_stale_uploads_of_every_crewmate_and_keeps_fresh_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        put_piece(&store, "c1", "stale-upload-01", 0, &piece_b64()).unwrap();
        put_piece(&store, "c1", "fresh-upload-01", 0, &piece_b64()).unwrap();
        put_piece(&store, "c2", "stale-upload-02", 0, &piece_b64()).unwrap();
        for (c, u) in [("c1", "stale-upload-01"), ("c2", "stale-upload-02")] {
            age_upload(
                &store,
                c,
                u,
                UPLOAD_TTL + std::time::Duration::from_secs(60),
            );
        }
        // A crewmate dir with no uploads, and a stray file in uploads/, must not trip the sweep.
        std::fs::create_dir_all(store.crewmate_dir("c3")).unwrap();
        std::fs::write(
            store.crewmate_dir("c1").join("uploads").join("stray.txt"),
            b"x",
        )
        .unwrap();

        sweep_stale_uploads(&store);

        assert!(!upload_exists(&store, "c1", "stale-upload-01"));
        assert!(!upload_exists(&store, "c2", "stale-upload-02"));
        assert!(upload_exists(&store, "c1", "fresh-upload-01"));
        assert!(
            store
                .crewmate_dir("c1")
                .join("uploads")
                .join("stray.txt")
                .exists()
        );
    }

    // A directory with no `seq` (a crash between create_dir and the first write) has no clock: it is judged by
    // the directory's own mtime, so it is swept once old instead of living forever.
    #[test]
    fn an_upload_dir_without_a_seq_file_is_swept_by_its_directory_age() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(tmp.path());
        let dir = upload_dir(&store, "c1", "no-seq-upload-01");
        std::fs::create_dir_all(&dir).unwrap();
        set_dir_mtime(
            &dir,
            std::time::SystemTime::now() - UPLOAD_TTL - std::time::Duration::from_secs(60),
        );
        sweep_stale_uploads(&store);
        assert!(!dir.exists());
    }

    /// Set a directory's mtime. Windows opens a directory only with FILE_FLAG_BACKUP_SEMANTICS
    /// (a plain open is "Access is denied").
    fn set_dir_mtime(dir: &std::path::Path, t: std::time::SystemTime) {
        let mut o = std::fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            o.write(true).custom_flags(0x0200_0000); // FILE_FLAG_BACKUP_SEMANTICS
        }
        #[cfg(not(windows))]
        o.read(true);
        o.open(dir).unwrap().set_modified(t).unwrap();
    }

    // The staged screenshots must never reach a commit (`git add -A`), without hostd running git in or editing
    // the crewmate's `.git`: a `.gitignore` of `*` inside the staged directory does it.
    #[test]
    fn staged_images_stay_out_of_git_add_without_touching_the_repos_own_files() {
        let t = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .args(args)
                .current_dir(t.path())
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8_lossy(&o.stdout).into_owned()
        };
        git(&["init", "-q"]);
        let shot = t.path().join(WORK_SUBDIR).join("task1/a.png");
        std::fs::create_dir_all(shot.parent().unwrap()).unwrap();
        std::fs::write(&shot, PNG).unwrap();
        std::fs::write(t.path().join("code.rs"), "fn main() {}").unwrap();
        keep_out_of_git(t.path());
        keep_out_of_git(t.path()); // idempotent
        let status = git(&["status", "--porcelain", "--untracked-files=all"]);
        assert_eq!(status.trim(), "?? code.rs", "{status}");
        let ignore =
            std::fs::read_to_string(t.path().join(WORK_SUBDIR).join(".gitignore")).unwrap();
        assert_eq!(ignore, "*\n");
    }

    /// A task with one stored image, and the checkout it is staged into.
    #[cfg(unix)]
    fn staging() -> (
        tempfile::TempDir,
        CrewStore,
        super::super::store::Task,
        PathBuf,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(&tmp.path().join("hostd"));
        let mut task = super::super::store::Task::new("test", "look");
        let name = "a.png".to_string();
        let a = Attachment {
            name: name.clone(),
            mime: "image/png".into(),
            bytes_len: PNG.len() as u64,
            sha256: String::new(),
            path: format!("{WORK_SUBDIR}/{}/{name}", task.id),
            source: String::new(),
        };
        task.attachments = vec![a.clone()];
        save(&store, "c1", &task.id, &[(a, PNG.to_vec())]).unwrap();
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        (tmp, store, task, work)
    }

    // Security review of the crew isolation, N5: hostd (the crew user) copied the images into the crewmate's
    // `work/.atlas/attachments/` with `create_dir_all` and `fs::copy`, following every link. A crewmate that
    // turned `.atlas`, `.atlas/attachments` or the task's folder into a link to a directory the crew user can
    // write (another crewmate's `work/`, the crew home) made hostd create files there, and the `.gitignore` of
    // `*` hostd adds went through the same links. Staging now opens each component without following links.
    #[cfg(unix)]
    #[test]
    fn staging_never_writes_through_a_link_the_crewmate_planted() {
        for planted in [".atlas", ".atlas/attachments"] {
            let (tmp, store, task, work) = staging();
            let victim = tmp.path().join("victim");
            // The victim already has the directories hostd would otherwise find on the other side.
            std::fs::create_dir_all(victim.join("attachments")).unwrap();
            if let Some(parent) = Path::new(planted).parent() {
                std::fs::create_dir_all(work.join(parent)).unwrap();
            }
            std::os::unix::fs::symlink(
                if planted == ".atlas" {
                    victim.clone()
                } else {
                    victim.join("attachments")
                },
                work.join(planted),
            )
            .unwrap();
            let staged = stage(&store, "c1", &task, &work);
            assert!(
                staged.is_empty(),
                "{planted}: staged through a link: {staged:?}"
            );
            let wrote: Vec<_> = walkdir_files(&victim);
            assert!(
                wrote.is_empty(),
                "{planted}: hostd wrote through the link: {wrote:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn staging_never_overwrites_a_file_a_link_stands_in_for() {
        let (tmp, store, task, work) = staging();
        let secret = tmp.path().join("hostd.token");
        std::fs::write(&secret, "the token").unwrap();
        let dir = work.join(WORK_SUBDIR).join(&task.id);
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(&secret, dir.join("a.png")).unwrap();
        assert!(stage(&store, "c1", &task, &work).is_empty());
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), "the token");
    }

    #[cfg(unix)]
    #[test]
    fn the_gitignore_of_staged_images_is_not_written_through_a_link() {
        let (tmp, _store, _task, work) = staging();
        let victim = tmp.path().join("victim");
        std::fs::create_dir_all(victim.join("attachments")).unwrap();
        std::os::unix::fs::symlink(&victim, work.join(".atlas")).unwrap();
        keep_out_of_git(&work);
        assert!(walkdir_files(&victim).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn staging_into_a_real_tree_works_and_the_crewmate_can_read_what_hostd_wrote() {
        use std::os::unix::fs::MetadataExt;
        let (_tmp, store, task, work) = staging();
        let staged = stage(&store, "c1", &task, &work);
        assert_eq!(staged, vec![format!("{WORK_SUBDIR}/{}/a.png", task.id)]);
        let file = work.join(&staged[0]);
        assert_eq!(std::fs::read(&file).unwrap(), PNG);
        // The agent is another user: the file must not be hostd-private (the stored copy is 0600).
        assert_eq!(std::fs::metadata(&file).unwrap().mode() & 0o044, 0o044);
        assert_eq!(
            std::fs::read_to_string(work.join(WORK_SUBDIR).join(".gitignore")).unwrap(),
            "*\n"
        );
    }

    #[cfg(unix)]
    fn walkdir_files(dir: &Path) -> Vec<PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                out.extend(walkdir_files(&e.path()));
            } else {
                out.push(e.path());
            }
        }
        out
    }
}
