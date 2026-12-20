use std::borrow::Cow;

use rustc_hash::FxHashSet;

/// Keys in small objects share a stack. A nested object can only append to
/// its parent's keys, so closing it restores the parent's set in place.
#[derive(Default)]
pub(super) struct KeyBuffer<'a> {
    names: Vec<Cow<'a, str>>,
    spare: Option<Box<Table<'a>>>,
}

pub(super) enum Keys<'a> {
    Small { start: usize },
    Large(Box<Table<'a>>),
}

impl<'a> KeyBuffer<'a> {
    pub(super) fn open(&self) -> Keys<'a> {
        Keys::Small {
            start: self.names.len(),
        }
    }

    /// Returns the duplicate name, if any.
    pub(super) fn insert(
        &mut self,
        keys: &mut Keys<'a>,
        key: Cow<'a, str>,
    ) -> Option<Cow<'a, str>> {
        match keys {
            Keys::Small { start } => {
                let names = &self.names[*start..];
                if names.len() < 8 {
                    if names.contains(&key) {
                        return Some(key);
                    }
                    self.names.push(key);
                    return None;
                }

                // Bound the linear search even for very wide objects.
                let mut table = self.spare.take().unwrap_or_default();
                for name in self.names.drain(*start..) {
                    table.insert(name);
                }
                let duplicate = table.insert(key);
                *keys = Keys::Large(table);
                duplicate
            }
            Keys::Large(table) => table.insert(key),
        }
    }

    pub(super) fn close(&mut self, keys: Keys<'a>) {
        match keys {
            Keys::Small { start } => self.names.truncate(start),
            Keys::Large(mut table) => {
                // Repeatedly clearing a wide table for much smaller siblings
                // can take quadratic time. Only reuse a well-sized table.
                let capacity = table.plain.capacity() + table.escaped.capacity();
                let len = table.plain.len() + table.escaped.len();
                if capacity <= 4 * (len + 1) {
                    table.plain.clear();
                    table.escaped.clear();
                    self.spare = Some(table);
                }
            }
        }
    }
}

// Most keys are borrowed slices. Keep the occasional decoded string in
// a separate table so the common entry only stores a pointer and length.
#[derive(Default)]
pub(super) struct Table<'a> {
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
