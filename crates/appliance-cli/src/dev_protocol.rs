use std::io::{self, BufRead};

pub const REQUEST_LIMIT: usize = 4096;
pub const OUTPUT_LIMIT: usize = 64 * 1024;
pub const TIMEOUT_LIMIT: u64 = 60;

pub fn encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

pub fn decode(text: &str) -> io::Result<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(io::Error::other("invalid guest exec frame"));
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).map_err(io::Error::other))
        .collect()
}

#[derive(Default)]
pub struct Frame {
    bytes: Vec<u8>,
    overflowing: bool,
}

impl Frame {
    // Retain partial frames across nonblocking reads or socket read timeouts.
    pub fn read(&mut self, reader: &mut impl BufRead, limit: usize) -> io::Result<Option<String>> {
        loop {
            let buffer = reader.fill_buf()?;
            if buffer.is_empty() {
                return Ok(None);
            }
            let newline = buffer.iter().position(|byte| *byte == b'\n');
            let end = newline.unwrap_or(buffer.len());
            if end + self.bytes.len() >= limit {
                self.overflowing = true;
            }
            if !self.overflowing {
                self.bytes.extend_from_slice(&buffer[..end]);
            }
            reader.consume(end + usize::from(newline.is_some()));
            if newline.is_some() {
                let bytes = std::mem::take(&mut self.bytes);
                if std::mem::take(&mut self.overflowing) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "overlong guest exec frame",
                    ));
                }
                return String::from_utf8(bytes)
                    .map(Some)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_argument_boundaries_and_binary_output() {
        let bytes = b"printf\0\0literal ; $HOME *\0\xff\n";
        assert_eq!(decode(&encode(bytes)).unwrap(), bytes);
        assert!(decode("0").is_err());
        assert!(decode("gg").is_err());
    }

    #[test]
    fn bounded_frames_resume_without_treating_the_tail_as_a_request() {
        let mut frame = Frame::default();
        let mut input = &b"oversized\nok\n"[..];
        assert_eq!(
            frame.read(&mut input, 4).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(frame.read(&mut input, 4).unwrap().as_deref(), Some("ok"));
        assert!(frame.read(&mut &b"par"[..], 8).unwrap().is_none());
        assert_eq!(
            frame.read(&mut &b"tial\n"[..], 8).unwrap().as_deref(),
            Some("partial")
        );
    }
}
