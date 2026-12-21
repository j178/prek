use std::borrow::Cow;

use super::{Error, ErrorKind, Parser, Syntax};

impl<'a, S: Syntax> Parser<'a, S> {
    // Validation can skip decoding string values. Keys and formatted strings
    // borrow the original text when no escape needs to be expanded.
    #[inline]
    pub(super) fn string(&mut self, decode: bool) -> Result<Cow<'a, str>, Error> {
        let quote = if S::JSON5 {
            self.input.as_bytes()[self.pos]
        } else {
            b'"'
        };
        self.pos += 1;
        let start = self.pos;
        let special = self.scan_to_special(quote)?;
        if special == quote {
            let text = &self.input[start..self.pos];
            self.pos += 1;
            return Ok(Cow::Borrowed(text));
        }
        self.string_tail(start, quote, decode, special)
    }

    #[inline]
    fn scan_to_special(&mut self, quote: u8) -> Result<u8, Error> {
        let bytes = &self.input.as_bytes()[self.pos..];
        let Some(len) = next_special(bytes, quote) else {
            return Err(self.error(ErrorKind::UnterminatedString, self.input.len()));
        };
        self.pos += len;
        Ok(bytes[len])
    }

    // Keep the escape loop out of the common scan for keys that miss the prefix.
    #[inline(never)]
    fn string_tail(
        &mut self,
        start: usize,
        quote: u8,
        decode: bool,
        mut special: u8,
    ) -> Result<Cow<'a, str>, Error> {
        let mut part = start;
        let mut decoded = String::new();
        loop {
            match special {
                b if b == quote => {
                    let last = &self.input[part..self.pos];
                    self.pos += 1;
                    if part == start {
                        return Ok(Cow::Borrowed(last));
                    }
                    decoded.push_str(last);
                    return Ok(Cow::Owned(decoded));
                }
                b'\\' => {
                    let end = self.pos;
                    let ch = self.escape()?;
                    if decode {
                        decoded.push_str(&self.input[part..end]);
                        if let Some(ch) = ch {
                            decoded.push(ch);
                        }
                        part = self.pos;
                    }
                }
                b if S::JSON5 && !matches!(b, b'\r' | b'\n') => self.pos += 1,
                _ => return Err(self.error(ErrorKind::ControlCharacter, self.pos)),
            }
            // Consecutive escapes have no plain text for the word scanner to skip.
            special = match self.peek() {
                Some(b) if b == b'\\' || b == quote => b,
                _ => self.scan_to_special(quote)?,
            };
        }
    }

    #[inline]
    fn escape(&mut self) -> Result<Option<char>, Error> {
        let start = self.pos;
        self.pos += 1;
        let ch = match self.peek() {
            Some(byte @ (b'"' | b'\\' | b'/')) => char::from(byte),
            Some(b'b') => '\x08',
            Some(b'f') => '\x0c',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => {
                self.pos += 1;
                return self.unicode_escape(start).map(Some);
            }
            Some(_) if S::JSON5 => return self.json5_escape(start),
            _ => return Err(self.error(ErrorKind::InvalidEscape, start)),
        };
        self.pos += 1;
        Ok(Some(ch))
    }

    // A line continuation contributes no character, including to a quoted key.
    fn json5_escape(&mut self, start: usize) -> Result<Option<char>, Error> {
        let Some(ch) = self.input[self.pos..].chars().next() else {
            return Err(self.error(ErrorKind::InvalidEscape, start));
        };
        self.pos += ch.len_utf8();
        match ch {
            '\r' => {
                self.eat(b'\n');
                Ok(None)
            }
            '\n' | '\u{2028}' | '\u{2029}' => Ok(None),
            'v' => Ok(Some('\x0b')),
            'x' => Ok(char::from_u32(self.hex_digits::<2>()?)),
            '0' if !matches!(self.peek(), Some(b'0'..=b'9')) => Ok(Some('\0')),
            '0'..='9' => Err(self.error(ErrorKind::InvalidEscape, start)),
            _ => Ok(Some(ch)),
        }
    }

    #[inline]
    pub(super) fn unicode_escape(&mut self, start: usize) -> Result<char, Error> {
        let mut code = self.hex_digits::<4>()?;
        if (0xd800..=0xdbff).contains(&code) {
            if !self.eat(b'\\') || !self.eat(b'u') {
                return Err(self.error(ErrorKind::InvalidUnicode, start));
            }
            let low = self.hex_digits::<4>()?;
            if !(0xdc00..=0xdfff).contains(&low) {
                return Err(self.error(ErrorKind::InvalidUnicode, start));
            }
            code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
        }
        char::from_u32(code).ok_or_else(|| self.error(ErrorKind::InvalidUnicode, start))
    }

    #[inline]
    fn hex_digits<const N: usize>(&mut self) -> Result<u32, Error> {
        const HEX: [u32; 256] = {
            let mut table = [u32::MAX; 256];
            let mut byte = b'0';
            while byte <= b'f' {
                if let Some(digit) = (byte as char).to_digit(16) {
                    table[byte as usize] = digit;
                }
                byte += 1;
            }
            table
        };

        let bytes = &self.input.as_bytes()[self.pos..];
        if let Some(chunk) = bytes.first_chunk::<N>() {
            let digits = chunk.map(|b| HEX[usize::from(b)]);
            if !digits.contains(&u32::MAX) {
                self.pos += N;
                return Ok(digits.into_iter().fold(0, |n, digit| (n << 4) | digit));
            }
        }
        Err(self.invalid_hex())
    }

    // Only malformed or truncated escapes need the exact position of the first bad digit.
    #[cold]
    fn invalid_hex(&self) -> Error {
        let rest = &self.input.as_bytes()[self.pos..];
        let valid = rest.iter().take_while(|b| b.is_ascii_hexdigit()).count();
        self.error(ErrorKind::InvalidUnicode, self.pos + valid)
    }
}

// Stop at the closing quote, an escape, or an unescaped control character.
fn next_special(bytes: &[u8], delimiter: u8) -> Option<usize> {
    const BLOCK: usize = 64;

    // Most keys and values end in the first few words. A fixed-size prefix
    // lets the compiler unroll the word scan and still stop at the first hit.
    let Some((first, mut rest)) = bytes.split_first_chunk::<BLOCK>() else {
        return scan_words(bytes, delimiter);
    };
    if let Some(index) = scan_words(first, delimiter) {
        return Some(index);
    }

    // For longer strings, skip whole blocks of plain text. Accumulate all
    // three comparisons without short-circuiting so LLVM can vectorize them.
    while let Some((block, after)) = rest.split_first_chunk::<BLOCK>() {
        let mut found = false;
        for &b in block {
            found |= b == delimiter;
            found |= b == b'\\';
            found |= b < 32;
        }
        if found {
            break;
        }
        rest = after;
    }
    scan_words(rest, delimiter).map(|index| bytes.len() - rest.len() + index)
}

#[inline]
fn scan_words(bytes: &[u8], delimiter: u8) -> Option<usize> {
    const fn repeat(byte: u8) -> u64 {
        u64::from_le_bytes([byte; 8])
    }

    let (words, tail) = bytes.as_chunks::<8>();
    for (i, word) in words.iter().enumerate() {
        let word = u64::from_le_bytes(*word);
        // Subtracting one sets the high bit of a zero byte. XOR turns
        // matches into zeros. Subtracting 32 also catches bytes below 32.
        // Borrows can only affect bytes after the first match in LE order.
        let quote = (word ^ repeat(delimiter)).wrapping_sub(repeat(1));
        let escape = (word ^ repeat(b'\\')).wrapping_sub(repeat(1));
        let control = word.wrapping_sub(repeat(32));
        let mask = (quote | escape | control) & !word & repeat(0x80);
        if mask != 0 {
            return Some(i * 8 + mask.trailing_zeros() as usize / 8);
        }
    }
    tail.iter()
        .position(|&b| b == delimiter || matches!(b, b'\\' | 0..=31))
        .map(|i| words.len() * 8 + i)
}

#[cfg(test)]
mod tests {
    use super::next_special;

    // A borrow from one byte may set extra bits in the next byte. Check
    // the first match against a scalar scan at every alignment and tail.
    #[test]
    fn first_special_byte_matches_scalar_scan() {
        for padding in 0..16 {
            for byte in 0..=255 {
                let mut bytes = vec![b' '; padding];
                bytes.extend([byte, 0xff, 0x80, b'!', b'#', b']', b' ', b'"']);
                for end in padding..=bytes.len() {
                    let slice = &bytes[..end];
                    let expected = slice
                        .iter()
                        .position(|&b| b < 32 || b == b'"' || b == b'\\');
                    assert_eq!(next_special(slice, b'"'), expected, "{slice:?}");
                }
            }
        }
    }

    // A block may contain multiple matches or a quote belonging to the other
    // JSON5 string style. Only the first special byte for this delimiter counts.
    #[test]
    fn long_strings_stop_at_the_first_special_byte() {
        for &delimiter in b"\"'" {
            let mut bytes = [b'x'; 256];
            for i in (0..bytes.len()).rev() {
                for b in [b'"', b'\'', b'\\', 0, 31, b' ', 0x80, 0xff] {
                    bytes[i] = b;
                    let expected = bytes
                        .iter()
                        .position(|&b| b == delimiter || b == b'\\' || b < 32);
                    assert_eq!(next_special(&bytes, delimiter), expected, "{i} {b}");
                }
                bytes[i] = delimiter;
            }
        }
    }
}
