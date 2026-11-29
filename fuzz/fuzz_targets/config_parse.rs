//! Fuzz target: the INI reader must never panic on arbitrary input.
#![no_main]

use codespell_core::config::parse_ini_str;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    if let Ok(Some(section)) = parse_ini_str(&text, "fuzz") {
        // Every option name is lowercased, and no empty names survive.
        for (k, _) in section.iter() {
            assert_eq!(*k, k.to_lowercase());
            assert!(!k.is_empty());
        }
    }
});
