//! The output of a command until it exits, whatever still holds its pipes.

use tokio::io::{AsyncBufReadExt, BufReader};

/// How long the last lines of a command that ended may take to arrive.
const LAST_LINES: std::time::Duration = std::time::Duration::from_secs(2);

async fn pump<R: tokio::io::AsyncRead + Unpin>(rd: R, mut line: impl FnMut(String)) {
    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        line(atlas_tui::runtime::text::strip_ansi(&l));
    }
}

/// Hand each output line of `child` to `heard` until it EXITS; how it ended, and the last thing it said on stderr (the
/// error, on failure) as `heard` returned it. Not until its output ends: what it leaves running (the terminal host that
/// an update starts) may hold the pipes for as long as it lives (#1590).
pub(super) async fn until_exit(
    child: &mut tokio::process::Child,
    heard: impl Fn(String) -> Option<String>,
) -> std::io::Result<(std::process::ExitStatus, String)> {
    let out = child.stdout.take().expect("piped");
    let err = child.stderr.take().expect("piped");
    let last = parking_lot::Mutex::new(String::new());
    let read = async {
        tokio::join!(
            pump(out, |l| drop(heard(l))),
            pump(err, |l| {
                if let Some(said) = heard(l) {
                    *last.lock() = said;
                }
            })
        )
    };
    tokio::pin!(read);
    let status = tokio::select! {
        status = child.wait() => {
            let _ = tokio::time::timeout(LAST_LINES, read.as_mut()).await;
            status?
        }
        _ = read.as_mut() => child.wait().await?,
    };
    let last = last.lock().clone();
    Ok((status, last))
}

#[cfg(all(test, unix))]
mod tests {
    use super::until_exit;
    use std::process::Stdio;

    /// #1590: the terminal host that an update starts held the update's output open, and the screen stayed on
    /// "Updating…" for as long as that host lived.
    #[tokio::test]
    async fn an_update_is_over_when_its_command_exits_whatever_it_left_running() {
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", "echo installed; echo 'no room' >&2; sleep 8 & exit 3"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let heard = parking_lot::Mutex::new(Vec::new());
        let over = until_exit(&mut child, |l| {
            heard.lock().push(l.clone());
            Some(l)
        });
        let (status, last) = tokio::time::timeout(std::time::Duration::from_secs(6), over)
            .await
            .expect("still waiting for the output of what the command left running")
            .unwrap();
        assert_eq!((status.code(), last.as_str()), (Some(3), "no room"));
        let mut heard = heard.into_inner();
        heard.sort();
        assert_eq!(heard, ["installed", "no room"]);
    }
}
