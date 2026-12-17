//! Train the POS tagger on Universal Dependencies treebanks and write the model.
//!
//!     cargo run --release -p deck-train -- [assets-dir] [iterations] [--with gum,lines] [--out NAME.bin]
//!
//! Always trains on UD English-EWT (<assets>/ud-ewt/en_ewt-ud-*.conllu, CC BY-SA 4.0). `--with`
//! adds the training splits of UD English-GUM (<assets>/ud-gum, which includes fiction) and
//! UD English-LinES (<assets>/ud-lines, mostly literature); both are CC BY-NC-SA 4.0, so a model
//! trained with them is for non-commercial use as well as staying local. Fetch them with
//! scripts/fetch-assets.ps1 -Treebank [-Fiction]. Dev and test scores are printed for every
//! treebank present, trained on or not. The model is written to <assets>/<out>: by default
//! pos.bin, which `deck` loads, or pos-fiction.bin when non-commercial data went in, so an
//! experiment never replaces the default model unless `--out pos.bin` says so. What went into the
//! model is written inside it and shown in every analysis report. Never commit or redistribute it.

use std::path::{Path, PathBuf};
use std::time::Instant;

use deck_core::pos::{evaluate, examples_from_conllu, train, Example, Tagger, TAGS};

/// A treebank: its folder and file prefix under the assets folder, its licence, and the fewest
/// training sentences a complete copy has.
struct Bank {
    key: &'static str,
    name: &'static str,
    dir: &'static str,
    prefix: &'static str,
    licence: &'static str,
    min_train: usize,
}

const EWT: Bank = Bank { key: "ewt", name: "UD English-EWT", dir: "ud-ewt", prefix: "en_ewt", licence: "CC BY-SA 4.0", min_train: 10_000 };
const EXTRAS: &[Bank] = &[
    Bank { key: "gum", name: "UD English-GUM", dir: "ud-gum", prefix: "en_gum", licence: "CC BY-NC-SA 4.0", min_train: 8_000 },
    Bank { key: "lines", name: "UD English-LinES", dir: "ud-lines", prefix: "en_lines", licence: "CC BY-NC-SA 4.0", min_train: 2_500 },
];

fn load(dir: &Path, bank: &Bank, split: &str) -> Result<Vec<Example>, String> {
    let p = split_path(dir, bank, split);
    let s = std::fs::read_to_string(&p).map_err(|e| format!("reading {}: {e}", p.display()))?;
    Ok(examples_from_conllu(&s))
}

fn split_path(dir: &Path, bank: &Bank, split: &str) -> PathBuf {
    dir.join(bank.dir).join(format!("{}-ud-{split}.conllu", bank.prefix))
}

/// A model file name: plain ASCII letters, digits, '.', '_' and '-', ending .bin, so it can only
/// land in the assets folder (no separators, drive prefixes, streams or device names).
fn valid_out(name: &str) -> bool {
    let stem = name.strip_suffix(".bin").unwrap_or("");
    let base = stem.split('.').next().unwrap_or("").to_ascii_lowercase();
    let device = matches!(base.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || ((base.starts_with("com") || base.starts_with("lpt")) && base.len() == 4 && base.as_bytes()[3].is_ascii_digit());
    !stem.is_empty()
        && !stem.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !device
}

/// What went into the model, with licences; written into the model file and shown by `deck`.
fn source_note(with: &[&Bank]) -> String {
    let mut note = format!("{} ({})", EWT.name, EWT.licence);
    if !with.is_empty() {
        let names: Vec<&str> = with.iter().map(|b| b.name).collect();
        note.push_str(&format!(" + {} (CC BY-NC-SA 4.0: non-commercial use only)", names.join(", ")));
    }
    note
}

fn report(name: &str, tagger: &Tagger, ex: &[Example]) {
    let (acc, per) = evaluate(tagger, ex);
    let words: usize = ex.iter().map(|e| e.tags.len()).sum();
    let mut line = format!("{name:<11} {:.2}% of {words} words;", acc * 100.0);
    for t in ["ADJ", "ADV", "NOUN", "VERB"] {
        let i = TAGS.iter().position(|x| *x == t).unwrap();
        let (r, n) = per[i];
        if n > 0 {
            line.push_str(&format!(" {t} {:.1}%", r as f64 / n as f64 * 100.0));
        }
    }
    println!("{line}");
}

struct Opts {
    dir: PathBuf,
    iterations: usize,
    with: Vec<&'static Bank>,
    out: String,
}

const USAGE: &str = "usage: deck-train-pos [assets-dir] [iterations] [--with gum,lines] [--out NAME.bin]";

fn parse() -> Result<Opts, String> {
    let mut positional = Vec::new();
    let mut with = Vec::new();
    let mut out: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--with" => {
                let list = args.next().ok_or("--with needs a list, e.g. gum,lines")?;
                for key in list.split(',').map(str::trim) {
                    if key.is_empty() {
                        return Err(format!("--with {list}: empty treebank name"));
                    }
                    let bank = EXTRAS.iter().find(|b| b.key == key).ok_or_else(|| format!("unknown treebank '{key}' (known: gum, lines)"))?;
                    if !with.iter().any(|b: &&Bank| b.key == key) {
                        with.push(bank);
                    }
                }
            }
            "--out" => {
                if out.is_some() {
                    return Err("--out given twice".into());
                }
                let name = args.next().ok_or("--out needs a file name")?;
                if !valid_out(&name) {
                    return Err(format!("--out {name}: use a plain file name ending .bin (letters, digits, . _ -); it is written to the assets folder"));
                }
                out = Some(name);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ if a.starts_with('-') => return Err(format!("unknown option {a}\n{USAGE}")),
            _ => positional.push(a),
        }
    }
    if positional.len() > 2 {
        return Err(USAGE.into());
    }
    // The same treebanks in any order give the same model.
    with.sort_by_key(|b: &&Bank| EXTRAS.iter().position(|x| x.key == b.key));
    let mut positional = positional.into_iter();
    let dir = PathBuf::from(positional.next().unwrap_or_else(|| "assets".into()));
    let iterations: usize = positional.next().map(|s| s.parse().map_err(|_| "iterations must be a number")).transpose()?.unwrap_or(10);
    if iterations == 0 {
        return Err("iterations must be at least 1".into());
    }
    let out = out.unwrap_or_else(|| if with.is_empty() { "pos.bin" } else { "pos-fiction.bin" }.into());
    Ok(Opts { dir, iterations, with, out })
}

fn main() {
    if let Err(e) = run() {
        eprintln!("deck-train-pos: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let o = parse()?;
    let t0 = Instant::now();
    let mut trainset = Vec::new();
    for bank in std::iter::once(&EWT).chain(o.with.iter().copied()) {
        let part = load(&o.dir, bank, "train")?;
        if part.len() < bank.min_train {
            return Err(format!("{} looks incomplete ({} training sentences); refetch it", bank.dir, part.len()));
        }
        println!("training on {}: {} sentences ({})", bank.dir, part.len(), bank.licence);
        trainset.extend(part);
    }
    let dev = load(&o.dir, &EWT, "dev")?;
    if dev.len() < 1_000 {
        return Err(format!("ud-ewt dev looks incomplete ({} sentences); refetch it", dev.len()));
    }
    let source = source_note(&o.with);
    let tagger = train(&trainset, o.iterations, |it, acc| println!("iteration {it}: training accuracy {:.2}%", acc * 100.0)).with_source(&source);
    // Held-out scores for every treebank split that is present, trained on or not.
    for bank in std::iter::once(&EWT).chain(EXTRAS.iter()) {
        for split in ["dev", "test"] {
            if split_path(&o.dir, bank, split).is_file() {
                report(&format!("{} {split}", bank.key), &tagger, &load(&o.dir, bank, split)?);
            }
        }
    }
    let bytes = tagger.to_bytes();
    // Check the model reads back and works before it replaces a working one.
    let back = Tagger::from_bytes(&bytes)?;
    if back.len() < 50_000 {
        return Err(format!("the new model learned only {} features; the existing model is kept", back.len()));
    }
    let (acc, _) = evaluate(&back, &dev);
    if acc < 0.85 {
        return Err(format!("the new model scores only {:.1}% on EWT dev; the existing model is kept", acc * 100.0));
    }
    let out = o.dir.join(&o.out);
    write_replace(&out, &bytes)?;
    println!("wrote {} ({:.1} MB, {} features) in {:.1} s", out.display(), bytes.len() as f64 / 1e6, tagger.len(), t0.elapsed().as_secs_f64());
    println!("trained on {source}");
    if !o.with.is_empty() {
        println!("this model includes CC BY-NC-SA 4.0 data: keep it local and use it only for non-commercial work");
        // deck loads pos.bin by default, or pos-ewt.bin when there is no pos.bin (names compared
        // without case, as Windows does).
        if o.out.eq_ignore_ascii_case("pos.bin") {
            println!("deck now loads it by default, for every chapter");
        } else if o.out.eq_ignore_ascii_case("pos-ewt.bin") {
            println!("deck loads it by default whenever there is no pos.bin");
        } else {
            println!("deck uses it only when asked: deck --pos-model {} ...", out.display());
        }
    }
    Ok(())
}

/// Write to a fresh temporary file of this process's own (never an existing one, so never
/// through a link), then rename it over the target; the temporary file is removed on failure.
fn write_replace(out: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let tmp = out.with_extension(format!("bin.{}.tmp", std::process::id()));
    // Created here or not at all: a file already at that name is someone else's and is left alone.
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("creating {}: {e}", tmp.display()))?;
    let result = f
        .write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|e| format!("writing {}: {e}", tmp.display()))
        .and_then(|_| {
            drop(f);
            std::fs::rename(&tmp, out).map_err(|e| format!("replacing {}: {e}", out.display()))
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_names_stay_in_the_assets_folder() {
        for ok in ["pos.bin", "pos-fiction.bin", "exp_1.v2.bin"] {
            assert!(valid_out(ok), "{ok}");
        }
        for bad in ["C:pos.bin", "../pos.bin", "a/b.bin", "a\\b.bin", "pos.bin:stream.bin", ".bin", ".hidden.bin", "pos", "CON.bin", "nul.x.bin", "COM9.bin", "lpt0.bin", "p os.bin"] {
            assert!(!valid_out(bad), "{bad}");
        }
    }

    #[test]
    fn the_note_names_non_commercial_data() {
        assert_eq!(source_note(&[]), "UD English-EWT (CC BY-SA 4.0)");
        let n = source_note(&[&EXTRAS[0], &EXTRAS[1]]);
        assert!(n.contains("UD English-GUM, UD English-LinES") && n.contains("non-commercial"), "{n}");
    }
}
