//! Fuzz target: dictionary line parsing must never panic, and every entry it
//! accepts must round-trip through the "exactly one arrow" rule.
#![no_main]

use codespell_core::dict_parse::parse_line;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(line) = std::str::from_utf8(data) {
        if let Ok(Some((entry, alt))) = parse_line(line) {
            // A parsed key never contains the arrow separator.
            assert!(!entry.key.contains("->"));
            // A parsed key is lowercase (the loader lowercases before storing).
            assert_eq!(entry.key, entry.key.to_lowercase());
            // A trailing comma in the source always disables the automatic fix.
            if let Some((_, data)) = line.split_once("->") {
                if data.trim().ends_with(',') {
                    assert!(!entry.fix);
                }
            }
            // A reason is only produced by the comma branch, which never fixes.
            if !entry.reason.is_empty() {
                assert!(!entry.fix);
            }
            if let Some(a) = alt {
                assert!(a.key.contains('\u{2019}'));
            }
        }
    }
});
