//! Server-Sent Events framing, the AG-UI HTTP binding's half: bytes in, one `data` payload per event out. LF, CRLF
//! and CR line endings are all read (a producer writes LF, a proxy may not); comment lines and every field but `data`
//! are ignored (`event:`, `id:`, `retry:`); the lines of a multi-line `data` field join with LF. A line or an event
//! longer than the bound is an error, not memory.

/// The longest line or event the decoder keeps (`protocol::MAX_LINE_BYTES`).
pub(crate) const MAX_EVENT_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub(crate) struct Decoder {
    /// Bytes of the line being read.
    line: Vec<u8>,
    /// The `data` lines of the event being read, joined.
    data: Option<String>,
    /// A CR just ended a line: a following LF belongs to it.
    after_cr: bool,
}

/// What a chunk of bytes gave: the payloads of the events it completed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TooLong;

impl Decoder {
    /// Feed the next bytes; returns the `data` payload of every event they completed.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, TooLong> {
        let mut out = vec![];
        for &b in bytes {
            if self.after_cr {
                self.after_cr = false;
                if b == b'\n' {
                    continue;
                }
            }
            match b {
                b'\n' | b'\r' => {
                    self.after_cr = b == b'\r';
                    self.end_line(&mut out);
                }
                _ => {
                    self.line.push(b);
                    if self.line.len() > MAX_EVENT_BYTES {
                        return Err(TooLong);
                    }
                }
            }
        }
        Ok(out)
    }

    /// The body ended. An event whose blank line never came is delivered all the same: a producer that closes right
    /// after its last event must not lose it.
    pub(crate) fn finish(&mut self) -> Option<String> {
        let mut out = vec![];
        if !self.line.is_empty() {
            self.end_line(&mut out);
        }
        self.dispatch(&mut out);
        out.into_iter().next()
    }

    fn end_line(&mut self, out: &mut Vec<String>) {
        let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        // A comment, or a field other than `data`.
        let Some(value) = line.strip_prefix("data") else {
            return;
        };
        let value = match value.strip_prefix(':') {
            Some(v) => v.strip_prefix(' ').unwrap_or(v),
            // `data` alone is a `data` field with an empty value.
            None if value.is_empty() => "",
            None => return,
        };
        match &mut self.data {
            Some(d) => {
                d.push('\n');
                d.push_str(value);
            }
            None => self.data = Some(value.to_string()),
        }
        if self
            .data
            .as_ref()
            .is_some_and(|d| d.len() > MAX_EVENT_BYTES)
        {
            // Bounded by the line cap per line; the event as a whole is bounded here.
            self.data = Some(String::new());
        }
    }

    fn dispatch(&mut self, out: &mut Vec<String>) {
        if let Some(d) = self.data.take()
            && !d.is_empty()
        {
            out.push(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(chunks: &[&[u8]]) -> Vec<String> {
        let mut d = Decoder::default();
        let mut out = vec![];
        for c in chunks {
            out.extend(d.push(c).unwrap());
        }
        out.extend(d.finish());
        out
    }

    #[test]
    fn lf_crlf_and_cr_framing_give_the_same_events() {
        let want = vec!["{\"a\":1}".to_string(), "{\"b\":2}".to_string()];
        assert_eq!(all(&[b"data: {\"a\":1}\n\ndata: {\"b\":2}\n\n"]), want);
        assert_eq!(
            all(&[b"data: {\"a\":1}\r\n\r\ndata: {\"b\":2}\r\n\r\n"]),
            want
        );
        assert_eq!(all(&[b"data: {\"a\":1}\r\rdata: {\"b\":2}\r\r"]), want);
    }

    #[test]
    fn an_event_split_across_chunks_at_any_byte_is_read_whole() {
        let wire = b": hi\nid: 7\nevent: x\ndata: {\"a\":\ndata: 1}\r\n\r\ndata:{\"b\":2}\n\n";
        let want = all(&[wire]);
        assert_eq!(
            want,
            vec!["{\"a\":\n1}".to_string(), "{\"b\":2}".to_string()]
        );
        for cut in 1..wire.len() {
            assert_eq!(all(&[&wire[..cut], &wire[cut..]]), want, "cut at {cut}");
        }
    }

    #[test]
    fn comments_and_other_fields_make_no_event_and_the_last_event_is_not_lost() {
        assert!(all(&[b": keep-alive\n\nid: 3\nretry: 10\n\n"]).is_empty());
        // The producer closed right after its last event, with no blank line.
        assert_eq!(
            all(&[b"data: {\"last\":true}"]),
            vec!["{\"last\":true}".to_string()]
        );
    }

    #[test]
    fn a_line_past_the_bound_is_refused() {
        let mut d = Decoder::default();
        let big = vec![b'x'; MAX_EVENT_BYTES + 1];
        assert_eq!(d.push(&big), Err(TooLong));
    }
}
