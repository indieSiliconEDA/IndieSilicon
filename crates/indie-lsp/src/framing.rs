//! LSP base protocol framing: `Content-Length: N\r\n\r\n` followed by N bytes of JSON.

use std::io::{self, BufRead, Write};

use serde_json::Value;

/// Messages bigger than this are refused instead of allocated (a corrupt length would
/// otherwise make us try to allocate gigabytes).
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    #[error("malformed header: {0}")]
    Header(String),
    #[error("message has no Content-Length header")]
    MissingLength,
    #[error("message of {0} bytes exceeds the {MAX_MESSAGE_BYTES} byte limit")]
    TooLarge(usize),
    #[error("stream ended in the middle of a message")]
    Truncated,
    #[error("body is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Reads one message. `Ok(None)` is a clean end of stream (EOF between messages).
pub fn read_message(r: &mut impl BufRead) -> Result<Option<Value>, FrameError> {
    let mut length: Option<usize> = None;
    let mut saw_header = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = r.read_until(b'\n', &mut line)?;
        if n == 0 {
            return if saw_header {
                Err(FrameError::Truncated)
            } else {
                Ok(None)
            };
        }
        saw_header = true;
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() {
            break;
        }
        let Some((name, value)) = text.split_once(':') else {
            return Err(FrameError::Header(text.to_string()));
        };
        if name.trim().eq_ignore_ascii_case("content-length") {
            let n: usize = value
                .trim()
                .parse()
                .map_err(|_| FrameError::Header(text.to_string()))?;
            length = Some(n);
        }
        // Content-Type and unknown headers are ignored, as the spec allows.
    }
    let len = length.ok_or(FrameError::MissingLength)?;
    if len > MAX_MESSAGE_BYTES {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            FrameError::Truncated
        } else {
            FrameError::Io(e)
        }
    })?;
    Ok(Some(serde_json::from_slice(&body)?))
}

/// The wire bytes of one message.
pub fn encode(msg: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(msg).expect("a JSON value always serializes");
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(&body);
    out
}

pub fn write_message(w: &mut impl Write, msg: &Value) -> io::Result<()> {
    w.write_all(&encode(msg))?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufReader, Cursor, Read};

    fn frame(body: &str) -> Vec<u8> {
        format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    #[test]
    fn round_trips_several_messages() {
        let mut wire = Vec::new();
        write_message(&mut wire, &json!({"id": 1, "method": "a"})).unwrap();
        write_message(&mut wire, &json!({"id": 2, "method": "b"})).unwrap();
        let mut r = Cursor::new(wire);
        assert_eq!(read_message(&mut r).unwrap().unwrap()["id"], 1);
        assert_eq!(read_message(&mut r).unwrap().unwrap()["id"], 2);
        assert!(read_message(&mut r).unwrap().is_none());
    }

    #[test]
    fn length_counts_bytes_not_characters() {
        let msg = json!({"text": "héllo ✓ 😀"});
        let wire = encode(&msg);
        let header_end = wire.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let declared: usize = std::str::from_utf8(&wire[..header_end])
            .unwrap()
            .trim()
            .strip_prefix("Content-Length: ")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(declared, wire.len() - header_end);
        assert_eq!(read_message(&mut Cursor::new(wire)).unwrap().unwrap(), msg);
    }

    #[test]
    fn header_name_is_case_insensitive_and_extra_headers_are_ignored() {
        let body = r#"{"a":1}"#;
        let wire = format!(
            "content-length: {}\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{body}",
            body.len()
        );
        let v = read_message(&mut Cursor::new(wire.into_bytes()))
            .unwrap()
            .unwrap();
        assert_eq!(v["a"], 1);
    }

    #[test]
    fn bare_lf_line_endings_are_tolerated() {
        let body = r#"{"a":2}"#;
        let wire = format!("Content-Length: {}\n\n{body}", body.len());
        let v = read_message(&mut Cursor::new(wire.into_bytes()))
            .unwrap()
            .unwrap();
        assert_eq!(v["a"], 2);
    }

    /// A reader that returns one byte per call, like a slow pipe.
    struct Trickle(Cursor<Vec<u8>>);
    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(1);
            self.0.read(&mut buf[..n])
        }
    }

    #[test]
    fn survives_one_byte_reads() {
        let mut wire = frame(r#"{"id":7}"#);
        wire.extend(frame(r#"{"id":8}"#));
        let mut r = BufReader::with_capacity(1, Trickle(Cursor::new(wire)));
        assert_eq!(read_message(&mut r).unwrap().unwrap()["id"], 7);
        assert_eq!(read_message(&mut r).unwrap().unwrap()["id"], 8);
        assert!(read_message(&mut r).unwrap().is_none());
    }

    #[test]
    fn rejects_bad_input() {
        let err = |bytes: &[u8]| read_message(&mut Cursor::new(bytes.to_vec())).unwrap_err();
        assert!(matches!(
            err(b"Content-Length: abc\r\n\r\n"),
            FrameError::Header(_)
        ));
        assert!(matches!(
            err(b"Content-Type: x\r\n\r\n{}"),
            FrameError::MissingLength
        ));
        assert!(matches!(
            err(b"no colon here\r\n\r\n"),
            FrameError::Header(_)
        ));
        assert!(matches!(
            err(b"Content-Length: 99999999999\r\n\r\n"),
            FrameError::TooLarge(_) | FrameError::Header(_)
        ));
        assert!(matches!(
            err(b"Content-Length: 10\r\n\r\n{}"),
            FrameError::Truncated
        ));
        assert!(matches!(
            err(b"Content-Length: 5\r\n"),
            FrameError::Truncated
        ));
        assert!(matches!(
            err(b"Content-Length: 3\r\n\r\nabc"),
            FrameError::Json(_)
        ));
    }
}
