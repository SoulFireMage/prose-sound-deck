//! End-to-end regression test with the real assets.
//!
//! `fixtures/mixed.md` is analysed and compared with `fixtures/mixed.expected.json`.
//! This is a regression snapshot (it catches unintended changes); the hand-calculated
//! checks live in the unit tests. Regenerate with UPDATE_SNAPSHOT=1 after an intended change.
//! Skipped when assets/cmudict.dict has not been fetched.

use deck_core::{analyze, Config, Lexicon};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn mixed_fixture_snapshot() {
    let dict = root().join("assets/cmudict.dict");
    if !dict.is_file() {
        eprintln!("skipping: {} not found (run scripts/fetch-assets.ps1)", dict.display());
        return;
    }
    let lex = Lexicon::from_cmudict(&std::fs::read_to_string(dict).unwrap()).unwrap();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    // Normalise line endings so the byte spans do not depend on how git checked the file out.
    let src = std::fs::read_to_string(fixtures.join("mixed.md")).unwrap().replace("\r\n", "\n");
    let cfg = Config { smooth: 3, ..Config::default() };
    let report = analyze(&src, &lex, &cfg).unwrap();

    // Structural checks that hold regardless of the snapshot.
    let d = &report.document;
    assert_eq!(d.scenes, 2);
    assert_eq!(d.headings_skipped, 1);
    assert!(d.names.contains(&"kaelen".to_string()) && d.names.contains(&"mara".to_string()));
    for (id, sig) in &report.signals {
        for series in sig.streams.values() {
            for s in &series.samples {
                assert!(s.span[0] < s.span[1] && s.span[1] <= src.len(), "{id}: bad span {:?}", s.span);
                assert!(src.is_char_boundary(s.span[0]) && src.is_char_boundary(s.span[1]));
            }
        }
    }

    let mut value = serde_json::to_value(&report).unwrap();
    // The asset hash depends on the downloaded dictionary revision; leave it out of the snapshot.
    value["version"]["assets"]["cmudict"] = serde_json::Value::Null;
    let got = serde_json::to_string_pretty(&value).unwrap();
    let path = fixtures.join("mixed.expected.json");
    if std::env::var("UPDATE_SNAPSHOT").is_ok() {
        std::fs::write(&path, &got).unwrap();
        eprintln!("snapshot written to {}", path.display());
        return;
    }
    assert!(path.exists(), "{} is missing; run with UPDATE_SNAPSHOT=1 to create it", path.display());
    let want = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    assert!(got == want, "analysis output differs from {}; rerun with UPDATE_SNAPSHOT=1 if intended", path.display());
}
