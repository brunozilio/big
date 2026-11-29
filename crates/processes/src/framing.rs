use std::io::{self, BufRead, Write};

use serde::Deserialize;
use serde_json::Value;

const MAX_BODY: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Framing {
    ContentLength,
    Lines,
}

impl Framing {
    pub fn write(self, out: &mut impl Write, message: &Value) -> io::Result<()> {
        let body = serde_json::to_vec(message)?;
        match self {
            Self::ContentLength => {
                write!(out, "Content-Length: {}\r\n\r\n", body.len())?;
                out.write_all(&body)?;
            }
            Self::Lines => {
                out.write_all(&body)?;
                out.write_all(b"\n")?;
            }
        }
        out.flush()
    }

    pub fn read(self, input: &mut impl BufRead) -> io::Result<Option<Value>> {
        match self {
            Self::ContentLength => read_counted(input),
            Self::Lines => read_line(input),
        }
    }
}

fn read_line(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line.len() > MAX_BODY {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "a line longer than a message may be"));
        }
        if let Ok(value) = serde_json::from_str::<Value>(line.trim()) {
            return Ok(Some(value));
        }
    }
}

fn read_counted(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    let mut header = String::new();
    loop {
        header.clear();
        if input.read_line(&mut header)? == 0 {
            return Ok(None);
        }
        let line = header.trim_end();
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            length = Some(value.trim().parse::<usize>().ok());
        }
    }
    let length = length
        .flatten()
        .filter(|length| *length <= MAX_BODY)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a message without a valid Content-Length"))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    serde_json::from_slice(&body).map(Some).map_err(io::Error::from)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use super::*;

    #[test]
    fn a_counted_message_is_framed_by_its_length_in_bytes() {
        let mut out = Vec::new();
        Framing::ContentLength.write(&mut out, &json!({"id": 1, "text": "ação"})).expect("write");
        let body = r#"{"id":1,"text":"ação"}"#;
        assert_eq!(String::from_utf8(out).expect("utf8"), format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    }

    #[test]
    fn counted_messages_are_read_back_one_by_one_whatever_their_headers() {
        let mut stream = Vec::new();
        Framing::ContentLength.write(&mut stream, &json!({"id": 1})).expect("write");
        stream
            .extend_from_slice(b"Content-Type: application/json; charset=utf-8\r\ncontent-length: 8\r\n\r\n{\"id\":2}");
        let mut input = Cursor::new(stream);
        assert_eq!(Framing::ContentLength.read(&mut input).expect("first"), Some(json!({"id": 1})));
        assert_eq!(Framing::ContentLength.read(&mut input).expect("second"), Some(json!({"id": 2})));
        assert_eq!(Framing::ContentLength.read(&mut input).expect("end"), None);
    }

    #[test]
    fn a_header_block_without_a_length_is_an_error() {
        let mut input = Cursor::new(b"X: 1\r\nContent-Length: many\r\n\r\n{}".to_vec());
        assert!(Framing::ContentLength.read(&mut input).is_err());
    }

    #[test]
    fn lines_carry_one_message_each_and_what_is_not_json_is_skipped() {
        let mut stream = Vec::new();
        Framing::Lines.write(&mut stream, &json!({"id": 1})).expect("write");
        stream.extend_from_slice(b"starting up\n\n{\"id\":2}\n");
        assert!(stream.starts_with(b"{\"id\":1}\n"));
        let mut input = Cursor::new(stream);
        assert_eq!(Framing::Lines.read(&mut input).expect("first"), Some(json!({"id": 1})));
        assert_eq!(Framing::Lines.read(&mut input).expect("second"), Some(json!({"id": 2})));
        assert_eq!(Framing::Lines.read(&mut input).expect("end"), None);
    }
}
