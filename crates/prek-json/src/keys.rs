use std::borrow::Cow;

use rustc_hash::FxHashSet;

const LINEAR_LIMIT: usize = 8;
const PREFIX_LIMIT: usize = 32;

/// Object keys share a stack. Above the live keys we can keep a previously
/// validated sequence of distinct, unescaped keys for the next object.
#[derive(Default)]
pub(super) struct KeyBuffer<'a> {
    names: Vec<Cow<'a, str>>,
    prefix: Option<Prefix>,
    wide_streak: u8,
    spare: Option<Box<Table<'a>>>,
}

// names[..next] is live. Only an object opened at start may consume
// names[next..]. A child starts at next and cannot reuse its parent's suffix.
struct Prefix {
    start: usize,
    next: usize,
}

pub(super) enum Keys<'a> {
    Stack { start: usize },
    Hashed(Box<Table<'a>>),
}

impl<'a> KeyBuffer<'a> {
    pub(super) fn open(&self) -> Keys<'a> {
        Keys::Stack {
            start: self.prefix.as_ref().map_or(self.names.len(), |p| p.next),
        }
    }

    // A matching prefix is already known to be unique. Keep those names
    // live so a later mismatch can still be checked against every earlier key.
    #[inline]
    pub(super) fn reuse(&mut self, keys: &Keys<'a>, input: &[u8]) -> Option<&'a str> {
        let prefix = self.prefix.as_mut()?;
        let Keys::Stack { start } = keys else {
            return None;
        };
        if *start != prefix.start {
            return None;
        }
        let Cow::Borrowed(name) = self.names.get(prefix.next)? else {
            return None;
        };
        let rest = input.strip_prefix(b"\"")?;
        if rest.get(name.len()) != Some(&b'"') || !rest.starts_with(name.as_bytes()) {
            return None;
        }
        prefix.next += 1;
        Some(name)
    }

    fn discard_unmatched(&mut self) -> Option<usize> {
        let prefix = self.prefix.take()?;
        self.names.truncate(prefix.next);
        Some(prefix.start)
    }

    /// Returns the duplicate name, if any.
    #[inline]
    pub(super) fn insert(
        &mut self,
        keys: &mut Keys<'a>,
        key: Cow<'a, str>,
    ) -> Option<Cow<'a, str>> {
        match keys {
            Keys::Stack { start } => {
                let matched = self.discard_unmatched() == Some(*start);
                let names = &self.names[*start..];
                // After two wide objects, hashing a mismatch early avoids doing
                // both a linear search and a table build on each shuffled row.
                // Keep the first key so a new sequence can still be learned.
                if names.is_empty() || (self.wide_streak < 2 && names.len() < LINEAR_LIMIT) {
                    if names.contains(&key) {
                        return Some(key);
                    }
                    self.names.push(key);
                    return None;
                }

                let mut table = self.spare.take().unwrap_or_default();
                self.promote(&mut table, *start, matched);
                let duplicate = self.insert_hashed(&mut table, key);
                *keys = Keys::Hashed(table);
                duplicate
            }
            Keys::Hashed(table) => self.insert_hashed(table, key),
        }
    }

    fn promote(&mut self, table: &mut Table<'a>, start: usize, matched: bool) {
        let names = &self.names[start..];
        table.start = start;
        // Only spend space on a longer sequence once a prefix has repeated.
        table.extend_prefix = matched;
        table.plain.reserve(names.len() + 1);

        // Keep the leading borrowed names on the stack. Decoded names
        // must move into the table and end the reusable sequence.
        let mut end = start;
        for name in names {
            let Cow::Borrowed(name) = name else {
                break;
            };
            table.plain.insert(name);
            end += 1;
        }
        for name in self.names.drain(end..) {
            table.insert(name);
        }
    }

    #[inline]
    fn insert_hashed(&mut self, table: &mut Table<'a>, key: Cow<'a, str>) -> Option<Cow<'a, str>> {
        if table.extend_prefix {
            self.discard_unmatched();
            if self.names.len() - table.start < PREFIX_LIMIT
                && let Cow::Borrowed(name) = key
            {
                self.names.push(Cow::Borrowed(name));
            } else {
                table.extend_prefix = false;
            }
        }
        table.insert(key)
    }

    pub(super) fn close(&mut self, keys: Keys<'a>) {
        let previous_start = self.discard_unmatched();
        let start = match keys {
            Keys::Stack { start } => {
                if previous_start != Some(start)
                    && let Some(i) = self.names[start..]
                        .iter()
                        .position(|name| matches!(name, Cow::Owned(_)))
                {
                    self.names.truncate(start + i);
                }
                self.wide_streak = 0;
                start
            }
            Keys::Hashed(mut table) => {
                let start = table.start;
                let len = table.plain.len() + table.escaped.len();
                self.wide_streak = if len > LINEAR_LIMIT {
                    self.wide_streak.saturating_add(1)
                } else {
                    0
                };

                // Repeatedly clearing a wide table for much smaller siblings
                // can take quadratic time. Only reuse a well-sized table.
                let capacity = table.plain.capacity() + table.escaped.capacity();
                if capacity <= 4 * (len + 1) {
                    table.plain.clear();
                    table.escaped.clear();
                    self.spare = Some(table);
                }
                start
            }
        };
        if start < self.names.len() {
            self.prefix = Some(Prefix { start, next: start });
        }
    }
}

// Most keys are borrowed slices. Keep the occasional decoded string in
// a separate table so the common entry only stores a pointer and length.
#[derive(Default)]
pub(super) struct Table<'a> {
    start: usize,
    extend_prefix: bool,
    plain: FxHashSet<&'a str>,
    escaped: FxHashSet<String>,
}

impl<'a> Table<'a> {
    fn insert(&mut self, name: Cow<'a, str>) -> Option<Cow<'a, str>> {
        match name {
            Cow::Borrowed(s) => {
                if self.escaped.contains(s) || !self.plain.insert(s) {
                    return Some(Cow::Borrowed(s));
                }
                None
            }
            Cow::Owned(s) => {
                if self.plain.contains(s.as_str()) {
                    return Some(Cow::Owned(s));
                }
                self.escaped.replace(s).map(Cow::Owned)
            }
        }
    }
}
