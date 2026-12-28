//! Request lines off a connection, bounded, and the answer to one too long to take.

use serde_json::json;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

use crate::protocol::{self, MAX_LINE_BYTES};

/// What to do with a line over `MAX_LINE_BYTES`.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum LongLine {
    /// Skip it (the protocol drops it) and keep the connection: local clients.
    Skip,
    /// End the connection: peers from the network, which could otherwise stream one
    /// endless line forever.
    Close,
}

/// The reply to the request `id`, dropped for its size.
pub(crate) fn too_long(id: u64) -> String {
    let failure = atlas_core::progress::Coded::new(
        protocol::REQUEST_TOO_LARGE,
        json!({ "max": MAX_LINE_BYTES }),
        format!("request over {MAX_LINE_BYTES} bytes dropped: send large data in pieces"),
    );
    protocol::reply_failure(id, Err(failure.into()))
}

/// The `id` of a request from the head of its line: `HostClient` writes it first.
fn id_of(head: &[u8]) -> Option<u64> {
    let digits = head.strip_prefix(b"{\"id\":")?;
    let end = digits.iter().position(|b| !b.is_ascii_digit())?;
    std::str::from_utf8(&digits[..end]).ok()?.parse().ok()
}

/// Next request line, `""` for a skipped long one, or `None` when the peer closed (or
/// sent a long line under [`LongLine::Close`]). Never holds more than `MAX_LINE_BYTES`
/// of a line, so a peer cannot grow the buffer without bound.
pub(crate) async fn read_line<R: AsyncBufRead + Unpin>(
    r: &mut R,
    long_line: LongLine,
) -> Option<String> {
    next_line(r, long_line).await.map(Result::unwrap_or_default)
}

/// A line of a local client, or for one too long the id it was sent under.
pub(crate) async fn read_request<R: AsyncBufRead + Unpin>(
    r: &mut R,
) -> Option<Result<String, Option<u64>>> {
    next_line(r, LongLine::Skip).await
}

async fn next_line<R: AsyncBufRead + Unpin>(
    r: &mut R,
    long_line: LongLine,
) -> Option<Result<String, Option<u64>>> {
    let limit = MAX_LINE_BYTES as u64 + 1;
    let mut bytes = Vec::new();
    let mut skipped = None;
    loop {
        bytes.clear();
        match (&mut *r).take(limit).read_until(b'\n', &mut bytes).await {
            Ok(0) | Err(_) => return None,
            Ok(_) if bytes.ends_with(b"\n") => break,
            Ok(_) if (bytes.len() as u64) < limit => return None, // EOF mid-line
            Ok(_) if long_line == LongLine::Close => return None,
            Ok(_) => {
                skipped.get_or_insert_with(|| id_of(&bytes));
            }
        }
    }
    if skipped.is_none() && bytes.len() > MAX_LINE_BYTES {
        skipped = Some(id_of(&bytes));
    }
    Some(match skipped {
        Some(id) => Err(id),
        None => Ok(String::from_utf8_lossy(&bytes).trim_end().to_string()),
    })
}
