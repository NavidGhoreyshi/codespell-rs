//! Dictionaries: the eight builtin lists baked into the binary at build time,
//! plus `-D` custom dictionary files, with codespell's exact override order.

use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::dict_hash;
use crate::dict_parse;

/// A baked-in dictionary entry. Produced by `build.rs`.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub key: &'static str,
    pub data: &'static str,
    pub fix: bool,
    pub reason: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/builtin_dicts.rs"));

/// The builtin dictionaries, in `_builtin_dictionaries` order, with the
/// build-time-generated lookup index for each table.
const BUILTINS: &[(&str, &[Entry], &[u32])] = &[
    ("clear", BUILTIN_CLEAR, BUILTIN_CLEAR_INDEX),
    ("rare", BUILTIN_RARE, BUILTIN_RARE_INDEX),
    ("informal", BUILTIN_INFORMAL, BUILTIN_INFORMAL_INDEX),
    ("usage", BUILTIN_USAGE, BUILTIN_USAGE_INDEX),
    ("code", BUILTIN_CODE, BUILTIN_CODE_INDEX),
    ("names", BUILTIN_NAMES, BUILTIN_NAMES_INDEX),
    (
        "en-GB_to_en-US",
        BUILTIN_EN_GB_TO_EN_US,
        BUILTIN_EN_GB_TO_EN_US_INDEX,
    ),
    (
        "en_to_en-OX",
        BUILTIN_EN_TO_EN_OX,
        BUILTIN_EN_TO_EN_OX_INDEX,
    ),
];

/// The default `--builtin` value.
pub const DEFAULT_BUILTIN: &str = "clear,rare";

/// Human descriptions, used by `--help`.
pub const BUILTIN_DESCRIPTIONS: &[(&str, &str)] = &[
    ("clear", "for unambiguous errors"),
    ("rare", "for rare (but valid) words that are likely to be errors"),
    ("informal", "for making informal words more formal"),
    ("usage", "for replacing phrasing with recommended terms"),
    (
        "code",
        "for words from code and/or mathematics that are likely to be typos in other contexts (such as uint)",
    ),
    ("names", "for valid proper names that might be typos"),
    ("en-GB_to_en-US", "for corrections from en-GB to en-US"),
    ("en_to_en-OX", "for corrections from en to en-OX"),
];

/// Runtime misspelling record, mirroring `_spellchecker.Misspelling`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Misspelling {
    pub data: String,
    pub fix: bool,
    pub reason: String,
}

/// A borrow of either a static or a runtime entry.
#[derive(Clone, Copy, Debug)]
pub struct Found<'a> {
    pub data: &'a str,
    pub fix: bool,
    pub reason: &'a str,
}

/// A builtin table together with its generated lookup index.
pub type BuiltinTable = (&'static [Entry], &'static [u32]);

/// Resolve a `--builtin` name to its table and generated lookup index.
#[must_use]
pub fn builtin(name: &str) -> Option<BuiltinTable> {
    BUILTINS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, t, i)| (*t, *i))
}

/// `_select_builtin_dictionary`: expand a comma separated list (including
/// `all`) into the ordered list of tables.
///
/// The oracle collects the names into a `set`, sorts them, and *then* maps them
/// to dictionaries, so the resulting order is alphabetical by name rather than
/// the order the user typed them. Later dictionaries override earlier ones, so
/// that ordering is observable. `Err(name)` is the unknown builtin.
/// # Errors
/// Returns the unknown dictionary name so the caller can print the oracle's
/// `ERROR: Unknown builtin dictionary: <name>`.
pub fn select_builtin(option: &str) -> Result<Vec<BuiltinTable>, String> {
    let mut use_names: Vec<&str> = option.split(',').collect();
    use_names.sort_unstable();
    use_names.dedup();
    if use_names.contains(&"all") {
        use_names.retain(|n| *n != "all");
        for (n, _, _) in BUILTINS {
            use_names.push(n);
        }
        use_names.sort_unstable();
        use_names.dedup();
    }
    let mut out = Vec::with_capacity(use_names.len());
    for name in use_names {
        match builtin(name) {
            Some(t) => out.push(t),
            None => return Err(name.to_string()),
        }
    }
    Ok(out)
}

enum Source {
    /// Sorted entries plus the build-time open-addressed lookup index.
    Static(&'static [Entry], &'static [u32]),
    Owned(FxHashMap<String, Misspelling>),
}

/// The loaded dictionary set.
///
/// Lookups walk the sources newest-first, which reproduces "later dictionaries
/// override earlier ones" without copying 65k entries into a fresh map at
/// startup.
pub struct Dict {
    sources: Vec<Source>,
    /// Lowercase words removed from the dictionary at load time (`-L`, `-I`).
    pub ignore_lower: FxHashSet<String>,
}

impl Default for Dict {
    fn default() -> Self {
        Self::new()
    }
}

impl Dict {
    #[must_use]
    pub fn new() -> Self {
        Self {
            sources: Vec::new(),
            ignore_lower: FxHashSet::default(),
        }
    }

    pub fn push_static(&mut self, table: &'static [Entry], index: &'static [u32]) {
        self.sources.push(Source::Static(table, index));
    }

    /// Load a `-D` dictionary file. Returns the I/O or parse error as text; the
    /// oracle lets these escape as a Python traceback, which the CLI reports.
    ///
    /// # Errors
    /// The file cannot be read, is not valid UTF-8, or a line does not contain
    /// exactly one `->`.
    pub fn load_file(&mut self, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let text = String::from_utf8(bytes)
            .map_err(|e| format!("{}: not valid UTF-8: {e}", path.display()))?;
        let mut map: FxHashMap<String, Misspelling> = FxHashMap::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            match dict_parse::parse_line(line) {
                Ok(None) => {}
                Ok(Some((e, alt))) => {
                    insert(&mut map, e);
                    if let Some(a) = alt {
                        insert(&mut map, a);
                    }
                }
                Err(err) => return Err(format!("{}:{}: {err}", path.display(), n + 1)),
            }
        }
        self.sources.push(Source::Owned(map));
        Ok(())
    }

    /// `misspellings[lword]`, honouring load-time ignore filtering.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Found<'_>> {
        if self.ignore_lower.contains(key) {
            return None;
        }
        for src in self.sources.iter().rev() {
            match src {
                Source::Static(table, index) => {
                    // Same key equality as the old `binary_search_by`, but one
                    // hash and at most a few probes instead of ~16 string
                    // comparisons per token. The index is static: no map is
                    // built at startup and nothing is shared mutably.
                    debug_assert!(index.len().is_power_of_two());
                    let mask = index.len() - 1;
                    let mut p = dict_hash::slot(key, index.len());
                    loop {
                        let slot = index[p];
                        if slot == u32::MAX {
                            break;
                        }
                        let e = &table[(slot - 1) as usize];
                        if e.key == key {
                            return Some(Found {
                                data: e.data,
                                fix: e.fix,
                                reason: e.reason,
                            });
                        }
                        p = (p + 1) & mask;
                    }
                }
                Source::Owned(map) => {
                    if let Some(m) = map.get(key) {
                        return Some(Found {
                            data: &m.data,
                            fix: m.fix,
                            reason: &m.reason,
                        });
                    }
                }
            }
        }
        None
    }

    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Total number of entries, for diagnostics and tests.
    #[must_use]
    pub fn len(&self) -> usize {
        self.sources
            .iter()
            .map(|s| match s {
                Source::Static(t, _) => t.len(),
                Source::Owned(m) => m.len(),
            })
            .sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn insert(map: &mut FxHashMap<String, Misspelling>, e: dict_parse::EntryOwned) {
    map.insert(
        e.key,
        Misspelling {
            data: e.data,
            fix: e.fix,
            reason: e.reason,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_builtin(d: &mut Dict, name: &str) {
        let (table, index) = builtin(name).expect("known builtin");
        d.push_static(table, index);
    }

    #[test]
    fn default_builtins_are_loaded_and_sorted() {
        let tables = select_builtin(DEFAULT_BUILTIN).unwrap();
        // "clear" < "rare" alphabetically, and clear is applied first so rare wins.
        assert_eq!(tables.len(), 2);
        assert_eq!(tables[0].0.len(), BUILTIN_CLEAR.len());
    }

    #[test]
    fn all_expands_to_eight_dictionaries() {
        let tables = select_builtin("all").unwrap();
        assert_eq!(tables.len(), 8);
    }

    #[test]
    fn unknown_builtin_is_reported_by_name() {
        assert_eq!(select_builtin("clear,nope").unwrap_err(), "nope");
    }

    #[test]
    #[cfg_attr(
        feature = "reduced-dict",
        ignore = "the reduced tables only carry 64 entries, so `teh` may be absent"
    )]
    fn a_dictionary_catches_a_known_typo() {
        let mut d = Dict::new();
        push_builtin(&mut d, "clear");
        let f = d.get("teh").expect("teh is a clear typo");
        assert_eq!(f.data, "the");
        assert!(f.fix);
    }

    #[test]
    fn later_dictionaries_override_earlier_ones() {
        // "--builtin=rare,clear" is sorted to clear,rare, so rare wins.
        let mut d = Dict::new();
        for (t, i) in select_builtin("rare,clear").unwrap() {
            d.push_static(t, i);
        }
        // A word in both lists resolves to the rare entry.
        let both = BUILTIN_CLEAR
            .iter()
            .find(|e| BUILTIN_RARE.binary_search_by(|r| r.key.cmp(e.key)).is_ok());
        if let Some(e) = both {
            let f = d.get(e.key).unwrap();
            let rare = &BUILTIN_RARE[BUILTIN_RARE.binary_search_by(|r| r.key.cmp(e.key)).unwrap()];
            assert_eq!(f.data, rare.data);
        }
    }

    #[test]
    #[cfg_attr(
        feature = "reduced-dict",
        ignore = "the reduced tables only carry 64 entries, so `teh` may be absent"
    )]
    fn ignored_words_are_invisible() {
        let mut d = Dict::new();
        push_builtin(&mut d, "clear");
        assert!(d.contains("teh"));
        d.ignore_lower.insert("teh".to_string());
        assert!(!d.contains("teh"));
    }

    #[test]
    fn builtin_tables_are_sorted_for_binary_search() {
        for (name, table, _) in BUILTINS {
            for w in table.windows(2) {
                assert!(
                    w[0].key < w[1].key,
                    "{name} is unsorted at {:?} / {:?}",
                    w[0].key,
                    w[1].key
                );
            }
        }
    }

    #[test]
    fn static_hash_index_finds_every_key_and_nothing_else() {
        let mut d = Dict::new();
        for (_, table, index) in BUILTINS {
            d.push_static(table, index);
        }
        for (_, table, index) in BUILTINS {
            let mut one = Dict::new();
            one.push_static(table, index);
            for e in *table {
                let found = one.get(e.key).expect("every builtin key must be found");
                assert_eq!(found.data, e.data, "index returned the wrong entry");
            }
        }
        assert!(d.get("zzzznotawordinthe dictionary").is_none());
        assert!(d.get("").is_none());
    }
}
