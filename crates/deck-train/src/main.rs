//! Train the POS tagger on UD English-EWT and write the model.
//!
//!     cargo run --release -p deck-train -- [assets-dir] [iterations]
//!
//! Reads <assets>/ud-ewt/en_ewt-ud-{train,dev,test}.conllu (fetch with scripts/fetch-assets.ps1
//! -Treebank) and writes <assets>/pos-ewt.bin. The model derives from CC BY-SA 4.0 data: keep it
//! local, do not commit or redistribute it.

use std::path::PathBuf;
use std::time::Instant;

use deck_core::pos::{evaluate, examples_from_conllu, train, Example, Tagger, TAGS};

fn load(dir: &std::path::Path, split: &str) -> Result<Vec<Example>, String> {
    let p = dir.join("ud-ewt").join(format!("en_ewt-ud-{split}.conllu"));
    let s = std::fs::read_to_string(&p).map_err(|e| format!("reading {}: {e}", p.display()))?;
    Ok(examples_from_conllu(&s))
}

fn report(name: &str, tagger: &Tagger, ex: &[Example]) {
    let (acc, per) = evaluate(tagger, ex);
    let words: usize = ex.iter().map(|e| e.tags.len()).sum();
    println!("{name}: {:.2}% of {words} words", acc * 100.0);
    for t in ["ADJ", "ADV", "NOUN", "VERB", "AUX", "PROPN"] {
        let i = TAGS.iter().position(|x| *x == t).unwrap();
        let (r, n) = per[i];
        if n > 0 {
            println!("  {t:<6} {:.2}% ({n})", r as f64 / n as f64 * 100.0);
        }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("deck-train-pos: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().unwrap_or_else(|| "assets".into()));
    let iterations: usize = args.next().map(|s| s.parse().map_err(|_| "iterations must be a number")).transpose()?.unwrap_or(10);
    if iterations == 0 {
        return Err("iterations must be at least 1".into());
    }
    let t0 = Instant::now();
    let trainset = load(&dir, "train")?;
    let dev = load(&dir, "dev")?;
    let test = load(&dir, "test")?;
    println!("train {} sentences, dev {}, test {} ({} ms)", trainset.len(), dev.len(), test.len(), t0.elapsed().as_millis());
    // EWT has about 12,500 training sentences and 2,000 each for dev and test.
    if trainset.len() < 10_000 || dev.len() < 1_000 || test.len() < 1_000 {
        return Err(format!("the treebank looks incomplete ({} training sentences); refetch it", trainset.len()));
    }
    let tagger = train(&trainset, iterations, |it, acc| println!("iteration {it}: training accuracy {:.2}%", acc * 100.0));
    report("dev", &tagger, &dev);
    report("test", &tagger, &test);
    let bytes = tagger.to_bytes();
    // Check the model reads back and works before it replaces a working one.
    let back = Tagger::from_bytes(&bytes)?;
    if back.len() < 50_000 {
        return Err(format!("the new model learned only {} features; the existing model is kept", back.len()));
    }
    let (acc, _) = evaluate(&back, &dev);
    if acc < 0.85 {
        return Err(format!("the new model scores only {:.1}% on dev; the existing model is kept", acc * 100.0));
    }
    let out = dir.join("pos-ewt.bin");
    let tmp = dir.join("pos-ewt.bin.tmp");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &out).map_err(|e| format!("replacing {}: {e}", out.display()))?;
    println!("wrote {} ({:.1} MB, {} features) in {:.1} s", out.display(), bytes.len() as f64 / 1e6, tagger.len(), t0.elapsed().as_secs_f64());
    Ok(())
}
