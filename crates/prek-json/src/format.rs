use std::borrow::Cow;
use std::ops::Range;

use super::{DuplicateKeys, Error, Json, Parser, Visitor};

/// Layout for strict JSON. Both operations reject duplicate keys and
/// documents with more than 127 nested containers.
#[derive(Debug)]
pub struct FormatOptions {
    /// Literal indentation for each level of nesting.
    pub indent: String,
    /// Escape non-ASCII characters with lowercase UTF-16 escapes.
    pub ensure_ascii: bool,
    /// Sort keys after the priority keys by Unicode scalar value.
    pub sort_keys: bool,
    /// Keys to put first in every object, in order of first occurrence here.
    pub top_keys: Vec<String>,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            indent: "  ".to_owned(),
            ensure_ascii: true,
            sort_keys: true,
            top_keys: Vec::new(),
        }
    }
}

impl FormatOptions {
    /// Format strict JSON with LF line endings and a final newline.
    /// Keep all numeric digits, using a lowercase `e` and an explicit exponent sign.
    pub fn format(&self, input: &str) -> Result<String, Error> {
        let mut text = String::with_capacity(input.len());
        let mut printer = Printer::new(self, Output::Write(&mut text));
        Parser::new(input, Json, DuplicateKeys::Reject).parse(&mut printer)?;
        text.push('\n');
        Ok(text)
    }

    /// Check the same layout without building the formatted document.
    /// LF, CRLF and CR compare equally. Invalid JSON, including duplicate
    /// names, is an error even after a formatting difference is found.
    pub fn is_formatted(&self, input: &str) -> Result<bool, Error> {
        let mut printer = Printer::new(self, Output::Compare(input));
        Parser::new(input, Json, DuplicateKeys::Reject).parse(&mut printer)?;
        printer.output.write("\n");
        Ok(matches!(printer.output, Output::Compare("")))
    }
}

enum Output<'a, 'out> {
    Compare(&'a str),
    Different,
    Write(&'out mut String),
}

impl Output<'_, '_> {
    // Most calls write a short constant such as a quote or a separator.
    #[inline]
    fn write(&mut self, text: &str) {
        match self {
            Self::Write(out) => out.push_str(text),
            Self::Compare(rest) => {
                if let Some(tail) = rest.strip_prefix(text) {
                    *rest = tail;
                } else if text == "\n"
                    && let Some(tail) = rest.strip_prefix('\r')
                {
                    *rest = tail.strip_prefix('\n').unwrap_or(tail);
                } else {
                    *self = Self::Different;
                }
            }
            Self::Different => {}
        }
    }
}

struct Printer<'a, 'out> {
    options: &'out FormatOptions,
    output: Output<'a, 'out>,
    indent: String,
    members: Vec<Member<'a>>,
    scratch: String,
}

struct Member<'a> {
    order: (usize, Cow<'a, str>),
    span: Range<usize>,
}

impl<'a, 'out> Printer<'a, 'out> {
    fn new(options: &'out FormatOptions, output: Output<'a, 'out>) -> Self {
        Self {
            options,
            output,
            indent: String::new(),
            members: Vec::new(),
            scratch: String::new(),
        }
    }

    fn newline(&mut self) {
        self.output.write("\n");
        self.output.write(&self.indent);
    }

    fn open(&mut self, delimiter: &str) {
        if self.active() {
            self.output.write(delimiter);
            self.indent.push_str(&self.options.indent);
            self.newline();
        }
    }

    fn close(&mut self, delimiter: &str) {
        if self.active() {
            self.indent
                .truncate(self.indent.len() - self.options.indent.len());
            self.newline();
            self.output.write(delimiter);
        }
    }

    fn quoted(&mut self, text: &str, was_escaped: bool) {
        self.output.write("\"");
        // A borrowed JSON string has no escapes, quotes or control characters.
        if !was_escaped && (!self.options.ensure_ascii || text.is_ascii()) {
            self.output.write(text);
        } else {
            self.escaped(text);
        }
        self.output.write("\"");
    }

    fn escaped(&mut self, text: &str) {
        let mut start = 0;
        for (i, ch) in text.char_indices() {
            let escape = match ch {
                '"' => Some(r#"\""#),
                '\\' => Some(r"\\"),
                '\x08' => Some(r"\b"),
                '\x0c' => Some(r"\f"),
                '\n' => Some(r"\n"),
                '\r' => Some(r"\r"),
                '\t' => Some(r"\t"),
                '\0'..='\x1f' => None,
                _ if self.options.ensure_ascii && !ch.is_ascii() => None,
                _ => continue,
            };
            self.output.write(&text[start..i]);
            if let Some(escape) = escape {
                self.output.write(escape);
            } else {
                for &unit in ch.encode_utf16(&mut [0; 2]).iter() {
                    const HEX: &str = "0123456789abcdef";
                    self.output.write(r"\u");
                    for shift in [12, 8, 4, 0] {
                        let digit = usize::from((unit >> shift) & 15);
                        self.output.write(&HEX[digit..=digit]);
                    }
                }
            }
            start = i + ch.len_utf8();
        }
        self.output.write(&text[start..]);
    }
}

impl<'a> Visitor<'a> for Printer<'a, '_> {
    // Indentation alone can turn a small input of nested arrays into gigabytes.
    const MAX_DEPTH: usize = 127;
    type Object = usize;

    fn active(&self) -> bool {
        !matches!(self.output, Output::Different)
    }

    fn begin_array(&mut self) {
        self.open("[");
    }

    fn end_array(&mut self) {
        self.close("]");
    }

    fn comma(&mut self) {
        if self.active() {
            self.output.write(",");
            self.newline();
        }
    }

    fn literal(&mut self, raw: &str) {
        self.output.write(raw);
    }

    fn string(&mut self, value: Cow<'a, str>) {
        self.quoted(&value, matches!(value, Cow::Owned(_)));
    }

    fn begin_object(&mut self) -> usize {
        self.open("{");
        self.members.len()
    }

    fn key(&mut self, first: usize, key: &Cow<'a, str>) {
        let start = match self.output {
            // Include the leading indentation when moving a whole member.
            Output::Write(ref text) => text.len() - self.indent.len(),
            _ => 0,
        };
        self.quoted(key, matches!(key, Cow::Owned(_)));
        self.output.write(": ");

        if !self.active() || (!self.options.sort_keys && self.options.top_keys.is_empty()) {
            return;
        }

        let rank = self
            .options
            .top_keys
            .iter()
            .position(|k| k == key)
            .unwrap_or(usize::MAX);
        // A stable sort preserves the input order of equal ranks when only
        // the priority keys should move.
        let order = if self.options.sort_keys {
            (rank, key.clone())
        } else {
            (rank, Cow::Borrowed(""))
        };

        // Checking only needs the previous key of each open object.
        if let Output::Compare(_) = self.output
            && let Some(last) = self.members.get_mut(first)
        {
            if last.order > order {
                self.output = Output::Different;
            }
            last.order = order;
            return;
        }
        self.members.push(Member {
            order,
            span: start..start,
        });
    }

    fn end_member(&mut self, first: usize) {
        if let Output::Write(text) = &self.output
            && let Some(last) = self.members[first..].last_mut()
        {
            last.span.end = text.len();
        }
    }

    fn end_object(&mut self, first: usize) {
        if let Output::Write(text) = &mut self.output {
            sort_members(&mut self.members[first..], text, &mut self.scratch);
        }
        self.members.truncate(first);
        self.close("}");
    }

    fn exponent(&mut self, base: &str, exponent: &str) {
        // Keep the digits verbatim, including -0 and trailing zeros.
        self.output.write(base);
        self.output.write("e");
        if !exponent.starts_with(['+', '-']) {
            self.output.write("+");
        }
        self.output.write(exponent);
    }
}

// Nested objects are already in order. Move each member with its complete
// value, reusing the buffer for other objects in the same document.
fn sort_members(members: &mut [Member<'_>], text: &mut String, scratch: &mut String) {
    if members.is_sorted_by(|a, b| a.order <= b.order) {
        return;
    }

    let start = members[0].span.start;
    members.sort_by(|a, b| a.order.cmp(&b.order));
    scratch.clear();
    scratch.reserve(text.len() - start);
    for (i, member) in members.iter().enumerate() {
        if i > 0 {
            scratch.push_str(",\n");
        }
        scratch.push_str(&text[member.span.clone()]);
    }
    text.truncate(start);
    text.push_str(scratch);
}
