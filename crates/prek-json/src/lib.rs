//! Single-pass JSON and JSONC validation over UTF-8 input.
//!
//! Numbers are checked lexically. Object keys are compared after unescaping,
//! without applying Unicode normalization.

mod keys;
mod string;

use thiserror::Error;

use keys::{KeyBuffer, Keys};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dialect {
    Json,
    /// Accept comments and documents containing only whitespace or comments.
    Jsonc {
        allow_trailing_commas: bool,
    },
}

/// A syntax or duplicate-key error. The byte offset is zero-based.
/// Lines and byte columns start at one. At EOF the column is the number
/// of bytes on the last line, which may be zero.
#[derive(Debug, Error)]
#[error("{kind} at line {line} column {column}")]
pub struct Error {
    pub kind: ErrorKind,
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ErrorKind {
    #[error("expected value")]
    ExpectedValue,
    #[error("EOF while parsing a value")]
    Eof,
    #[error("trailing characters")]
    TrailingCharacters,
    #[error("trailing comma")]
    TrailingComma,
    #[error("expected `,` or `{0}`")]
    ExpectedSeparator(char),
    #[error("key must be a string")]
    ExpectedKey,
    #[error("expected `:`")]
    ExpectedColon,
    #[error("duplicate key `{}`", .0.escape_debug())]
    DuplicateKey(String),
    #[error("invalid number")]
    InvalidNumber,
    #[error("EOF while parsing a string")]
    UnterminatedString,
    #[error("control character found while parsing a string")]
    ControlCharacter,
    #[error("invalid escape")]
    InvalidEscape,
    #[error("invalid unicode escape")]
    InvalidUnicode,
    #[error("unterminated block comment")]
    UnterminatedComment,
}

/// Check syntax in the selected dialect. Duplicate object names are allowed.
/// Strings must represent Unicode scalar values, so unpaired surrogates fail.
pub fn validate(input: &str, dialect: Dialect) -> Result<(), Error> {
    Parser::new(input, dialect, DuplicateKeys::Allow).parse()
}

/// Validate a document in the selected dialect and reject duplicate keys
/// within each object. The caller handles any leading UTF-8 BOM.
pub fn check(input: &str, dialect: Dialect) -> Result<(), Error> {
    Parser::new(input, dialect, DuplicateKeys::Reject).parse()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DuplicateKeys {
    Allow,
    Reject,
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
    dialect: Dialect,
    duplicates: DuplicateKeys,
    keys: KeyBuffer<'a>,
}

enum Frame<'a> {
    Array,
    Object(Keys<'a>),
}

impl<'a> Parser<'a> {
    fn new(input: &'a str, dialect: Dialect, duplicates: DuplicateKeys) -> Self {
        Self {
            input,
            pos: 0,
            dialect,
            duplicates,
            keys: KeyBuffer::default(),
        }
    }

    #[cold]
    fn error(&self, kind: ErrorKind, offset: usize) -> Error {
        let prefix = &self.input.as_bytes()[..offset];
        let mut line = 1;
        let mut line_start = 0;
        for i in memchr::memchr2_iter(b'\n', b'\r', prefix) {
            if prefix[i] != b'\n' || i == 0 || prefix[i - 1] != b'\r' {
                line += 1;
            }
            line_start = i + 1;
        }
        Error {
            kind,
            offset,
            line,
            column: offset - line_start + usize::from(offset < self.input.len()),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse(&mut self) -> Result<(), Error> {
        let mut stack = Vec::new();
        self.whitespace()?;
        if self.peek().is_none() && matches!(self.dialect, Dialect::Jsonc { .. }) {
            return Ok(());
        }

        // Closing a container also completes one value in its parent.
        loop {
            if let Some(frame) = self.value()? {
                stack.push(frame);
                continue;
            }

            loop {
                self.whitespace()?;
                let Some(frame) = stack.last_mut() else {
                    if self.peek().is_some() {
                        return Err(self.error(ErrorKind::TrailingCharacters, self.pos));
                    }
                    return Ok(());
                };
                let close = match frame {
                    Frame::Array => b']',
                    Frame::Object(_) => b'}',
                };
                if self.next_member(close)? {
                    if let Frame::Object(keys) = frame {
                        self.key(keys)?;
                    }
                    break;
                }
                if let Some(Frame::Object(keys)) = stack.pop() {
                    self.keys.close(keys);
                }
            }
        }
    }

    // A nonempty container leaves a frame waiting for its first child.
    fn value(&mut self) -> Result<Option<Frame<'a>>, Error> {
        match self.peek() {
            Some(b'[') => {
                self.pos += 1;
                self.whitespace()?;
                if !self.eat(b']') {
                    return Ok(Some(Frame::Array));
                }
            }
            Some(b'{') => {
                self.pos += 1;
                self.whitespace()?;
                if !self.eat(b'}') {
                    let mut keys = self.keys.open();
                    self.key(&mut keys)?;
                    return Ok(Some(Frame::Object(keys)));
                }
            }
            Some(b'"') => {
                self.string(false)?;
            }
            Some(b'-' | b'0'..=b'9') => self.number()?,
            Some(b't') => self.literal("true")?,
            Some(b'f') => self.literal("false")?,
            Some(b'n') => self.literal("null")?,
            Some(_) => return Err(self.error(ErrorKind::ExpectedValue, self.pos)),
            None => return Err(self.error(ErrorKind::Eof, self.pos)),
        }
        Ok(None)
    }

    fn next_member(&mut self, close: u8) -> Result<bool, Error> {
        if self.eat(close) {
            return Ok(false);
        }
        let comma = self.pos;
        if !self.eat(b',') {
            return Err(self.error(ErrorKind::ExpectedSeparator(close.into()), self.pos));
        }
        self.whitespace()?;
        if !self.eat(close) {
            return Ok(true);
        }
        if matches!(
            self.dialect,
            Dialect::Jsonc {
                allow_trailing_commas: true
            }
        ) {
            return Ok(false);
        }
        Err(self.error(ErrorKind::TrailingComma, comma))
    }

    fn key(&mut self, keys: &mut Keys<'a>) -> Result<(), Error> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return Err(self.error(ErrorKind::ExpectedKey, start));
        }
        let key = self.string(self.duplicates == DuplicateKeys::Reject)?;
        if self.duplicates == DuplicateKeys::Reject
            && let Some(duplicate) = self.keys.insert(keys, key)
        {
            return Err(self.error(ErrorKind::DuplicateKey(duplicate.into_owned()), start));
        }

        self.whitespace()?;
        if !self.eat(b':') {
            return Err(self.error(ErrorKind::ExpectedColon, self.pos));
        }
        self.whitespace()
    }

    fn literal(&mut self, value: &str) -> Result<(), Error> {
        for byte in value.bytes() {
            if !self.eat(byte) {
                return Err(self.error(ErrorKind::ExpectedValue, self.pos));
            }
        }
        Ok(())
    }

    fn number(&mut self) -> Result<(), Error> {
        self.eat(b'-');
        self.integer()?;
        if self.eat(b'.') {
            self.digits()?;
        }
        if self.eat(b'e') || self.eat(b'E') {
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            self.digits()?;
        }
        Ok(())
    }

    fn integer(&mut self) -> Result<(), Error> {
        if !self.eat(b'0') {
            return self.digits();
        }
        if matches!(self.peek(), Some(b'0'..=b'9')) {
            return Err(self.error(ErrorKind::InvalidNumber, self.pos));
        }
        Ok(())
    }

    fn digits(&mut self) -> Result<(), Error> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.error(ErrorKind::InvalidNumber, self.pos));
        }
        Ok(())
    }

    fn whitespace(&mut self) -> Result<(), Error> {
        loop {
            match self.peek() {
                // Indentation often contains long runs of spaces.
                Some(b' ') => while self.eat(b' ') {},
                Some(b'\r' | b'\n' | b'\t') => self.pos += 1,
                Some(b'/') if self.dialect != Dialect::Json => {
                    if !self.comment()? {
                        return Ok(());
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn comment(&mut self) -> Result<bool, Error> {
        let rest = &self.input[self.pos..];
        if rest.starts_with("//") {
            self.pos += memchr::memchr2(b'\n', b'\r', rest.as_bytes()).unwrap_or(rest.len());
        } else if let Some(body) = rest.strip_prefix("/*") {
            let Some(end) = memchr::memmem::find(body.as_bytes(), b"*/") else {
                return Err(self.error(ErrorKind::UnterminatedComment, self.pos));
            };
            self.pos += end + 4;
        } else {
            return Ok(false);
        }
        Ok(true)
    }
}
