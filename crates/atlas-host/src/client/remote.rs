//! Another computer of this person, reached through the local hostd (`computer_tunnel`).

use std::path::Path;

use anyhow::{Context as _, Result};
use atlas_core::ipc;
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt as _, BufReader};

use super::{HostClient, RawPty, deadline_for, reply_line, reply_within};
use crate::paths;

/// A connection to the hostd of `computer` (its name or id), through the local hostd at `socket` (`computer_tunnel`):
/// the reader, the writer and that computer's `info`. The first request sent on it is already the computer's.
pub async fn tunnel(
    socket: &Path,
    token: &str,
    client: &str,
    computer: &str,
) -> Result<(BufReader<ipc::ReadHalf>, ipc::WriteHalf, Value)> {
    let stream = ipc::connect(socket).await?;
    let (r, mut w) = ipc::split(stream);
    let mut reader = BufReader::new(r);
    let who = crate::client_name::who(client, |k| std::env::var(k).ok());
    let hello = crate::protocol::hello_line(token, &who);
    let req = json!({"id": 1, "cmd": "computer_tunnel", "args": {"computer": computer}});
    w.write_all(format!("{hello}\n{req}\n").as_bytes()).await?;
    let _hello = reply_line(&mut reader).await?;
    // Dialling takes as long as the routes do, not as long as a local answer.
    let info = reply_within(&mut reader, deadline_for("computer_tunnel", &Value::Null)).await?;
    Ok((reader, w, info))
}

/// The client of another computer, through the local hostd of `dir`.
pub async fn computer(dir: &Path, client: &str, computer: &str) -> Result<HostClient> {
    // i18n-ignore: context of an error chain (names the file being read), read in logs
    let token = paths::read_token(dir).context("hostd token")?;
    let (r, w, _) = tunnel(&paths::socket(dir), &token, client, computer).await?;
    Ok(HostClient::over(r, w))
}

/// [`attach_raw`] for a terminal of another computer: a stream of its own, with its own flow control.
pub async fn attach_raw_computer(
    dir: &Path,
    computer: &str,
    pty: &str,
    replay: bool,
) -> Result<RawPty> {
    // i18n-ignore: context of an error chain (names the file being read), read in logs
    let token = paths::read_token(dir).context("hostd token")?;
    let (mut reader, mut w, _) = tunnel(&paths::socket(dir), &token, "raw", computer).await?;
    let req = json!({"id": 2, "cmd": "pty_attach_raw", "args": {"pty": pty, "replay": replay}});
    w.write_all(format!("{req}\n").as_bytes()).await?;
    Ok(RawPty {
        info: reply_line(&mut reader).await?,
        reader,
        _w: w,
    })
}
