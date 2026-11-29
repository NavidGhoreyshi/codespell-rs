//! Fuzz target: the tokeniser must never panic, and the hand-written scanner
//! must agree with the compiled default word pattern on every input.
#![no_main]

use codespell_core::word;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        let ranges = word::scan_default(text);
        // Ranges must be ordered, non-overlapping and on char boundaries.
        let mut last_end = 0;
        for &(s, e) in &ranges {
            assert!(s < e, "empty range");
            assert!(s >= last_end, "overlapping ranges");
            assert!(text.is_char_boundary(s) && text.is_char_boundary(e));
            last_end = e;
        }
        let re = regex::Regex::new(word::WORD_REGEX_DEF).unwrap();
        let want: Vec<(usize, usize)> = re.find_iter(text).map(|m| (m.start(), m.end())).collect();
        assert_eq!(ranges, want, "scanner disagrees with the pattern on {text:?}");
    }
});
