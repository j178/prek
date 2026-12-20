use std::borrow::Cow;

use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};

use super::{Error, ErrorKind, Parser, Syntax};

pub(super) fn is_whitespace(ch: char) -> bool {
    matches!(ch, '\u{b}' | '\u{c}' | '\u{2028}' | '\u{2029}' | '\u{feff}')
        || CodePointMapData::<GeneralCategory>::new().get(ch) == GeneralCategory::SpaceSeparator
}

// JSON5 uses ECMAScript 5.1 IdentifierName, which includes reserved words.
// Its category rules differ from the Unicode XID properties used by Rust.
fn is_identifier_char(ch: char, first: bool) -> bool {
    if ch.is_ascii() {
        return ch.is_ascii_alphabetic()
            || matches!(ch, '$' | '_')
            || (!first && ch.is_ascii_digit());
    }

    let category = CodePointMapData::<GeneralCategory>::new().get(ch);
    GeneralCategoryGroup::Letter.contains(category)
        || category == GeneralCategory::LetterNumber
        || (!first
            && (matches!(ch, '\u{200c}' | '\u{200d}')
                || matches!(
                    category,
                    GeneralCategory::NonspacingMark
                        | GeneralCategory::SpacingMark
                        | GeneralCategory::DecimalNumber
                        | GeneralCategory::ConnectorPunctuation
                )))
}

impl<'a, S: Syntax> Parser<'a, S> {
    pub(super) fn identifier(&mut self) -> Result<Cow<'a, str>, Error> {
        let start = self.pos;
        let mut part = start;
        let mut decoded = String::new();
        while let Some(ch) = self.input[self.pos..].chars().next() {
            if ch == '\\' {
                let escape = self.pos;
                self.pos += 1;
                if !self.eat(b'u') {
                    return Err(self.error(ErrorKind::InvalidEscape, escape));
                }
                let ch = self.unicode_escape(escape)?;
                if !is_identifier_char(ch, escape == start) {
                    return Err(self.error(ErrorKind::InvalidIdentifier, escape));
                }
                decoded.push_str(&self.input[part..escape]);
                decoded.push(ch);
                part = self.pos;
            } else if is_identifier_char(ch, self.pos == start) {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.error(ErrorKind::InvalidIdentifier, start));
        }
        let last = &self.input[part..self.pos];
        if part == start {
            return Ok(Cow::Borrowed(last));
        }
        decoded.push_str(last);
        Ok(Cow::Owned(decoded))
    }

    // JSON5 adds three alternatives to the decimal grammar after the sign.
    pub(super) fn non_decimal_number(&mut self) -> Result<bool, Error> {
        match &self.input.as_bytes()[self.pos..] {
            [b'I', ..] => {
                self.literal("Infinity")?;
            }
            [b'N', ..] => {
                self.literal("NaN")?;
            }
            [b'0', b'x' | b'X', ..] => {
                self.pos += 2;
                self.digits(u8::is_ascii_hexdigit)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
