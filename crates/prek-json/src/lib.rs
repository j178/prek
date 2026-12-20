//! Single-pass JSON, JSONC, and JSON5 validation and strict JSON formatting.
//!
//! Numbers are checked lexically. Object keys are compared after unescaping,
//! without applying Unicode normalization.

mod format;
mod json5;
mod keys;
mod string;

use std::borrow::Cow;

use thiserror::Error;

pub use format::FormatOptions;
use keys::{KeyBuffer, Keys};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dialect {
    Json,
    /// Accept comments and documents containing only whitespace or comments.
    Jsonc {
        allow_trailing_commas: bool,
    },
    Json5,
}

// Select a grammar once per document so the compiler can remove dialect
// checks from the loops that scan strings, numbers and whitespace.
trait Syntax {
    const ALLOW_COMMENTS: bool = false;
    const ALLOW_EMPTY_DOCUMENT: bool = false;
    const JSON5: bool = false;

    fn allow_trailing_commas(&self) -> bool {
        false
    }

    fn is_quote(byte: u8) -> bool {
        byte == b'"' || (Self::JSON5 && byte == b'\'')
    }

    fn is_number_start(byte: u8) -> bool {
        matches!(byte, b'-' | b'0'..=b'9')
            || (Self::JSON5 && matches!(byte, b'+' | b'.' | b'I' | b'N'))
    }

    fn is_line_terminator(ch: char) -> bool {
        matches!(ch, '\n' | '\r') || (Self::JSON5 && matches!(ch, '\u{2028}' | '\u{2029}'))
    }
}

struct Json;

impl Syntax for Json {}

struct Jsonc {
    allow_trailing_commas: bool,
}

impl Syntax for Jsonc {
    const ALLOW_COMMENTS: bool = true;
    const ALLOW_EMPTY_DOCUMENT: bool = true;

    fn allow_trailing_commas(&self) -> bool {
        self.allow_trailing_commas
    }
}

struct Json5;

impl Syntax for Json5 {
    const ALLOW_COMMENTS: bool = true;
    const JSON5: bool = true;

    fn allow_trailing_commas(&self) -> bool {
        true
    }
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
    #[error("invalid identifier")]
    InvalidIdentifier,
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
    #[error("formatting nesting limit exceeded")]
    NestingLimit,
}

/// Check syntax in the selected dialect. Duplicate object names are allowed.
/// Strings must represent Unicode scalar values, so unpaired surrogates fail.
pub fn validate(input: &str, dialect: Dialect) -> Result<(), Error> {
    parse(input, dialect, DuplicateKeys::Allow)
}

/// Validate a document in the selected dialect and reject duplicate keys
/// within each object. Only JSON5 treats a UTF-8 BOM as whitespace.
pub fn check(input: &str, dialect: Dialect) -> Result<(), Error> {
    parse(input, dialect, DuplicateKeys::Reject)
}

fn parse(input: &str, dialect: Dialect, duplicates: DuplicateKeys) -> Result<(), Error> {
    match dialect {
        Dialect::Json => Parser::new(input, Json, duplicates).parse(&mut ()),
        Dialect::Jsonc {
            allow_trailing_commas,
        } => {
            let syntax = Jsonc {
                allow_trailing_commas,
            };
            Parser::new(input, syntax, duplicates).parse(&mut ())
        }
        Dialect::Json5 => Parser::new(input, Json5, duplicates).parse(&mut ()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DuplicateKeys {
    Allow,
    Reject,
}

// The parser owns the traversal stack, including the lifetime of each
// object's layout state. A validator needs no state beyond duplicate checks.
trait Visitor<'a> {
    type Object: Copy;
    const MAX_DEPTH: usize = usize::MAX;

    fn begin_object(&mut self) -> Self::Object;

    #[expect(
        clippy::ptr_arg,
        reason = "Sorting can retain a borrowed input key. A &str would lose its input lifetime."
    )]
    fn key(&mut self, _object: Self::Object, _key: &Cow<'a, str>) {}
    fn end_member(&mut self, _object: Self::Object) {}
    fn end_object(&mut self, _object: Self::Object) {}

    fn begin_array(&mut self) {}
    fn end_array(&mut self) {}
    fn comma(&mut self) {}
    fn literal(&mut self, _raw: &str) {}
    fn exponent(&mut self, _base: &str, _digits: &str) {}
    fn string(&mut self, _value: Cow<'a, str>) {}

    // A layout mismatch can make the remaining text unnecessary. The parser
    // must still validate the rest of the input, including duplicate keys.
    fn active(&self) -> bool {
        false
    }
}

impl Visitor<'_> for () {
    type Object = ();

    fn begin_object(&mut self) {}
}

struct Parser<'a, S> {
    input: &'a str,
    pos: usize,
    syntax: S,
    duplicates: DuplicateKeys,
    keys: KeyBuffer<'a>,
}

enum Frame<'a, O> {
    Array,
    Object { keys: Keys<'a>, layout: O },
}

impl<'a, S: Syntax> Parser<'a, S> {
    fn new(input: &'a str, syntax: S, duplicates: DuplicateKeys) -> Self {
        Self {
            input,
            pos: 0,
            syntax,
            duplicates,
            keys: KeyBuffer::default(),
        }
    }

    #[cold]
    fn error(&self, kind: ErrorKind, offset: usize) -> Error {
        let (line, line_start) = Self::line_number_and_start(&self.input[..offset]);
        Error {
            kind,
            offset,
            line,
            column: offset - line_start + usize::from(offset < self.input.len()),
        }
    }

    fn line_number_and_start(prefix: &str) -> (usize, usize) {
        // Count LF in bulk unless we need to handle CRLF, bare CR, or
        // JSON5's Unicode line separators.
        let bytes = prefix.as_bytes();
        if (!S::JSON5 || prefix.is_ascii()) && memchr::memchr(b'\r', bytes).is_none() {
            let line = memchr::memchr_iter(b'\n', bytes).count() + 1;
            let start = memchr::memrchr(b'\n', bytes).map_or(0, |i| i + 1);
            return (line, start);
        }

        let mut line = 1;
        let mut line_start = 0;
        for (i, ch) in prefix.char_indices() {
            if !S::is_line_terminator(ch) {
                continue;
            }
            if ch != '\n' || !prefix[..i].ends_with('\r') {
                line += 1;
            }
            line_start = i + ch.len_utf8();
        }
        (line, line_start)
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

    fn parse<V: Visitor<'a>>(&mut self, visitor: &mut V) -> Result<(), Error> {
        let mut stack = Vec::new();
        self.whitespace()?;
        if S::ALLOW_EMPTY_DOCUMENT && self.peek().is_none() {
            return Ok(());
        }

        // Closing a container also completes one value in its parent.
        loop {
            if let Some(frame) = self.value(stack.len(), visitor)? {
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
                    Frame::Object { layout, .. } => {
                        visitor.end_member(*layout);
                        b'}'
                    }
                };
                if self.next_member(close)? {
                    visitor.comma();
                    if let Frame::Object { keys, layout } = frame {
                        self.key(keys, *layout, visitor)?;
                    }
                    break;
                }
                if let Some(Frame::Object { keys, layout }) = stack.pop() {
                    self.keys.close(keys);
                    visitor.end_object(layout);
                } else {
                    visitor.end_array();
                }
            }
        }
    }

    // A nonempty container leaves a frame waiting for its first child.
    fn value<V: Visitor<'a>>(
        &mut self,
        depth: usize,
        visitor: &mut V,
    ) -> Result<Option<Frame<'a, V::Object>>, Error> {
        match self.peek() {
            Some(b'[' | b'{') if depth >= V::MAX_DEPTH => {
                return Err(self.error(ErrorKind::NestingLimit, self.pos));
            }
            Some(b'[') => {
                self.pos += 1;
                self.whitespace()?;
                if !self.eat(b']') {
                    visitor.begin_array();
                    return Ok(Some(Frame::Array));
                }
                visitor.literal("[]");
            }
            Some(b'{') => {
                self.pos += 1;
                self.whitespace()?;
                if !self.eat(b'}') {
                    let mut keys = self.keys.open();
                    let layout = visitor.begin_object();
                    self.key(&mut keys, layout, visitor)?;
                    return Ok(Some(Frame::Object { keys, layout }));
                }
                visitor.literal("{}");
            }
            Some(b) if S::is_quote(b) => {
                if visitor.active() {
                    visitor.string(self.string(true)?);
                } else {
                    self.string(false)?;
                }
            }
            Some(b) if S::is_number_start(b) => self.number(visitor)?,
            Some(b't') => visitor.literal(self.literal("true")?),
            Some(b'f') => visitor.literal(self.literal("false")?),
            Some(b'n') => visitor.literal(self.literal("null")?),
            Some(_) => return Err(self.error(ErrorKind::ExpectedValue, self.pos)),
            None => return Err(self.error(ErrorKind::Eof, self.pos)),
        }
        Ok(None)
    }

    #[inline]
    fn next_member(&mut self, close: u8) -> Result<bool, Error> {
        let comma = self.pos;
        if !self.eat(b',') {
            if self.eat(close) {
                return Ok(false);
            }
            return Err(self.error(ErrorKind::ExpectedSeparator(close.into()), self.pos));
        }
        self.whitespace()?;
        if !self.eat(close) {
            return Ok(true);
        }
        if self.syntax.allow_trailing_commas() {
            return Ok(false);
        }
        Err(self.error(ErrorKind::TrailingComma, comma))
    }

    fn key<V: Visitor<'a>>(
        &mut self,
        keys: &mut Keys<'a>,
        layout: V::Object,
        visitor: &mut V,
    ) -> Result<(), Error> {
        let start = self.pos;
        // A borrowed JSON5 key can contain a literal double quote, so it
        // cannot safely be matched as the contents of a double-quoted key.
        let reused = if S::JSON5 {
            None
        } else {
            self.keys.reuse(keys, &self.input.as_bytes()[start..])
        };
        let key = if let Some(name) = reused {
            self.pos += name.len() + 2;
            Cow::Borrowed(name)
        } else if self.peek().is_some_and(S::is_quote) {
            self.string(self.duplicates == DuplicateKeys::Reject)?
        } else if S::JSON5 {
            self.identifier()?
        } else {
            return Err(self.error(ErrorKind::ExpectedKey, start));
        };

        if visitor.active() {
            visitor.key(layout, &key);
        }
        if reused.is_none()
            && self.duplicates == DuplicateKeys::Reject
            && let Some(duplicate) = self.keys.insert(keys, key)
        {
            return Err(self.error(ErrorKind::DuplicateKey(duplicate.into_owned()), start));
        }

        if !self.eat(b':') {
            self.whitespace()?;
            if !self.eat(b':') {
                return Err(self.error(ErrorKind::ExpectedColon, self.pos));
            }
        }
        self.whitespace()
    }

    fn literal(&mut self, value: &'static str) -> Result<&'static str, Error> {
        for byte in value.bytes() {
            if !self.eat(byte) {
                return Err(self.error(ErrorKind::ExpectedValue, self.pos));
            }
        }
        Ok(value)
    }

    fn number(&mut self, visitor: &mut impl Visitor<'a>) -> Result<(), Error> {
        let start = self.pos;
        if self.peek() == Some(b'-') || (S::JSON5 && self.peek() == Some(b'+')) {
            self.pos += 1;
        }

        if S::JSON5 && self.non_decimal_number()? {
            visitor.literal(&self.input[start..self.pos]);
            return Ok(());
        }

        // JSON5 accepts both .5 and 5., but a bare dot has no digits.
        if S::JSON5 && self.eat(b'.') {
            self.digits(u8::is_ascii_digit)?;
        } else {
            self.integer()?;
            if self.eat(b'.') && (!S::JSON5 || matches!(self.peek(), Some(b'0'..=b'9'))) {
                self.digits(u8::is_ascii_digit)?;
            }
        }

        // Pass both parts through so formatting never needs to rescan a number.
        let base = &self.input[start..self.pos];
        if self.eat(b'e') || self.eat(b'E') {
            let exponent = self.pos;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            self.digits(u8::is_ascii_digit)?;
            visitor.exponent(base, &self.input[exponent..self.pos]);
        } else {
            visitor.literal(base);
        }
        Ok(())
    }

    fn integer(&mut self) -> Result<(), Error> {
        if !self.eat(b'0') {
            return self.digits(u8::is_ascii_digit);
        }
        if matches!(self.peek(), Some(b'0'..=b'9')) {
            return Err(self.error(ErrorKind::InvalidNumber, self.pos));
        }
        Ok(())
    }

    fn digits(&mut self, is_digit: impl Fn(&u8) -> bool) -> Result<(), Error> {
        let start = self.pos;
        while self.input.as_bytes().get(self.pos).is_some_and(&is_digit) {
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
                Some(b'/') if S::ALLOW_COMMENTS => {
                    if !self.comment()? {
                        return Ok(());
                    }
                }
                Some(0x0b | 0x0c | 0x80..=0xff) if S::JSON5 => {
                    match self.input[self.pos..].chars().next() {
                        Some(ch) if json5::is_whitespace(ch) => self.pos += ch.len_utf8(),
                        _ => return Ok(()),
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn comment(&mut self) -> Result<bool, Error> {
        let rest = &self.input[self.pos..];
        if rest.starts_with("//") {
            self.pos += if S::JSON5 {
                rest.find(S::is_line_terminator)
            } else {
                memchr::memchr2(b'\n', b'\r', rest.as_bytes())
            }
            .unwrap_or(rest.len());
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
