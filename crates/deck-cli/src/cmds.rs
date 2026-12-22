//! P1 commands: transform, profile, compare, suggest, mix, cache, and the --stdio server.

use crate::{read, read_input, LexArgs};
use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand, ValueEnum};
use deck_core::preset::{Preset, ProviderKind, Scope};
use deck_core::profile::{self, Profile};
use deck_core::transform::{self, Safety, TransformConfig, TransformOutput};
use deck_core::{Config, Lexicon};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------------------------

/// The analysis configuration: --config, else ./deck.toml if present, else defaults.
/// The configuration file that will be read: the one named, else ./deck.toml if it exists.
pub fn config_path(path: Option<&Path>) -> Option<PathBuf> {
    path.map(Path::to_path_buf).or_else(|| Some(PathBuf::from("deck.toml")).filter(|p| p.is_file()))
}

pub fn load_config(path: Option<&Path>) -> Result<Config> {
    let file = config_path(path);
    let cfg = match file {
        Some(f) => toml::from_str(&read(&f)?).with_context(|| format!("parsing {}", f.display()))?,
        None => Config::default(),
    };
    cfg.validate().map_err(anyhow::Error::msg)?;
    Ok(cfg)
}

/// A preset from a TOML or JSON file (by extension; JSON if the text starts with '{').
pub fn load_preset(path: &Path) -> Result<Preset> {
    let text = read(path)?;
    let p = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) || text.trim_start().starts_with('{') {
        Preset::from_json(&text)
    } else {
        Preset::from_toml(&text)
    };
    p.map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

/// The same file, whether or not it exists yet: an existing parent folder is resolved, so a
/// relative and an absolute name for one new file are the same.
fn same_file(a: &Path, b: &Path) -> bool {
    let resolve = |p: &Path| -> PathBuf {
        if let Ok(c) = std::fs::canonicalize(p) {
            return c;
        }
        let parent = match p.parent() {
            Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
            _ => PathBuf::from("."),
        };
        match (std::fs::canonicalize(&parent), p.file_name()) {
            (Ok(d), Some(n)) => d.join(n),
            _ => p.to_path_buf(),
        }
    };
    let (x, y) = (resolve(a), resolve(b));
    // Windows file names are case-insensitive.
    if cfg!(windows) {
        x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase()
    } else {
        x == y
    }
}

/// Refuse, before any work or spending, outputs that would land on an input or on each other.
/// `may_replace_input`: the main output may replace the input (one-shot's in-place mode).
pub(crate) fn check_paths(inputs: &[&Path], out: Option<&Path>, report: Option<&Path>, may_replace_input: bool) -> Result<()> {
    if let (Some(o), Some(r)) = (out, report) {
        if same_file(o, r) {
            bail!("--out and --report must be different files");
        }
    }
    for i in inputs {
        if report.is_some_and(|r| same_file(r, i)) {
            bail!("--report must not be {} (an input)", i.display());
        }
        if !may_replace_input && out.is_some_and(|o| same_file(o, i)) {
            bail!("--out must not be {} (an input)", i.display());
        }
    }
    Ok(())
}

pub(crate) fn write_out(path: Option<&Path>, text: &str) -> Result<()> {
    match path {
        Some(p) => {
            // Write beside the target and rename, so an interrupted run never leaves a
            // half-written file (the output may be the input file itself).
            // The temporary name is fresh (never an existing file), and created exclusively.
            let base = p.file_name().and_then(|n| n.to_str()).unwrap_or("out");
            let mut n = 0u32;
            let (tmp, mut f) = loop {
                let tmp = p.with_file_name(format!(".{base}.{}.{n}.deck-tmp", std::process::id()));
                match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
                    Ok(f) => break (tmp, f),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
                    Err(e) => return Err(e).with_context(|| format!("creating a temporary file beside {}", p.display())),
                }
            };
            let written = f.write_all(text.as_bytes()).and_then(|_| f.sync_all());
            drop(f);
            if let Err(e) = written {
                let _ = std::fs::remove_file(&tmp);
                return Err(e).with_context(|| format!("writing {}", tmp.display()));
            }
            // Replacing the name (never writing through it): a hard or symbolic link to another
            // file is replaced, and that file is left alone.
            std::fs::rename(&tmp, p).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                anyhow::Error::new(e).context(format!("replacing {}", p.display()))
            })
        }
        None => {
            let mut out = std::io::stdout().lock();
            out.write_all(text.as_bytes())?;
            if !text.ends_with('\n') {
                out.write_all(b"\n")?;
            }
            Ok(())
        }
    }
}

fn pretty<T: serde::Serialize>(v: &T) -> Result<String> {
    Ok(serde_json::to_string_pretty(v)?)
}

fn home() -> Result<PathBuf> {
    deck_mix::provider::home_dir().context("cannot find a home folder for ~/.prosedeck (set PROSEDECK_HOME)")
}

fn profiles_dir() -> Result<PathBuf> {
    Ok(home()?.join("profiles"))
}

/// A profile by stored name, or by path to a .json file.
/// Where a profile named in a preset is read from: a path, or a stored name.
fn profile_path(name: &str) -> Result<PathBuf> {
    let p = Path::new(name);
    Ok(if p.extension().is_some_and(|e| e == "json") || p.components().count() > 1 { p.to_path_buf() } else { profiles_dir()?.join(format!("{name}.json")) })
}

fn load_profile(name: &str) -> Result<Profile> {
    let path = profile_path(name)?;
    let text = read(&path).with_context(|| format!("profile '{name}' not found (deck profile list shows stored profiles)"))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

/// A stored profile by name only (no paths): for `--stdio`, whose requests may come from
/// another program and must not open files outside the profile folder.
fn stored_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !name.to_ascii_lowercase().ends_with(".json")
}

fn load_stored_profile(name: &str) -> Result<Profile> {
    if !stored_name_ok(name) {
        bail!("profile '{name}': over --stdio a profile is named by its stored name only (letters, digits, '_', '-', '.'), not a path");
    }
    let path = profiles_dir()?.join(format!("{name}.json"));
    let text = read(&path).with_context(|| format!("profile '{name}' not found (deck profile list shows stored profiles)"))?;
    serde_json::from_str(&text).with_context(|| format!("parsing profile '{name}'"))
}

/// The profiles a preset's profile targets name, after checking the preset. `stored_only`:
/// names only, never paths (for `--stdio`).
fn load_profiles(preset: &Preset, stored_only: bool) -> Result<std::collections::BTreeMap<String, Profile>> {
    preset.validate(true).map_err(anyhow::Error::msg)?;
    preset
        .profiles()
        .into_iter()
        .map(|n| Ok((n.clone(), if stored_only { load_stored_profile(&n)? } else { load_profile(&n)? })))
        .collect()
}

fn transform_summary(t: &TransformOutput) -> String {
    let mut s = String::new();
    for r in &t.rules {
        s.push_str(&format!("  {:<24} {:>4} applied {:>4} skipped\n", r.rule, r.applied, r.skipped.len()));
    }
    s
}

// ---------------------------------------------------------------------------------------------
// transform
// ---------------------------------------------------------------------------------------------

#[derive(Args)]
pub struct TransformArgs {
    /// Input file, or - for standard input.
    #[arg(required_unless_present = "list")]
    input: Option<String>,
    /// Preset file (TOML or JSON); its [transforms] table is used.
    #[arg(long)]
    preset: Option<PathBuf>,
    /// Run exactly these rules (comma-separated).
    #[arg(long, value_delimiter = ',')]
    only: Option<Vec<String>>,
    /// Switch on these opinionated rules too (comma-separated).
    #[arg(long, value_delimiter = ',')]
    enable: Vec<String>,
    /// Switch off these rules (comma-separated).
    #[arg(long, value_delimiter = ',')]
    disable: Vec<String>,
    /// Write the transformed text here instead of standard output.
    #[arg(long, short)]
    out: Option<PathBuf>,
    /// Write the edit log (JSON) here.
    #[arg(long)]
    report: Option<PathBuf>,
    /// List the rules and exit.
    #[arg(long)]
    list: bool,
    #[arg(long)]
    config: Option<PathBuf>,
}

pub fn transform_cmd(a: TransformArgs, lexargs: &LexArgs) -> Result<()> {
    if a.list {
        for r in transform::RULES {
            let safety = match r.safety {
                Safety::Safe => "safe",
                Safety::Opinionated => "opinionated",
                Safety::User => "user table",
            };
            let phase = if transform::needs_pos(r) { " (needs the POS model)".to_string() } else { String::new() };
            println!("{:<24} {:<12} {}{phase}", r.id, safety, r.description);
        }
        return Ok(());
    }
    {
        let cfg_file = config_path(a.config.as_deref());
        let others: Vec<&Path> = a.preset.iter().chain(cfg_file.iter()).map(|p| p.as_path()).collect();
        check_paths(&others, a.out.as_deref(), a.report.as_deref(), false)?;
        if let Some(i) = a.input.as_deref().filter(|i| *i != "-") {
            check_paths(&[Path::new(i)], a.out.as_deref(), a.report.as_deref(), true)?;
        }
    }
    let cfg = load_config(a.config.as_deref())?;
    let mut tc = match &a.preset {
        Some(p) => load_preset(p)?.transforms,
        None => TransformConfig::default(),
    };
    if a.only.is_some() {
        tc.only = a.only.clone();
    }
    tc.enable.extend(a.enable.iter().cloned());
    tc.disable.extend(a.disable.iter().cloned());
    let lex = lexargs.load()?;
    let src = read_input(a.input.as_deref().unwrap_or("-"))?;
    let out = transform::run(&src, &lex, &tc, cfg.quote_style).map_err(anyhow::Error::msg)?;
    write_out(a.out.as_deref(), &out.text)?;
    if let Some(r) = &a.report {
        write_out(Some(r), &pretty(&out)?)?;
    }
    eprint!("deck: {} edits\n{}", out.edits(), transform_summary(&out));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// profile, compare
// ---------------------------------------------------------------------------------------------

#[derive(Subcommand)]
pub enum ProfileCmd {
    /// Build a profile from reference chapters and store it under ~/.prosedeck/profiles.
    Build {
        /// Profile name.
        #[arg(long)]
        name: String,
        /// Reference chapters.
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Write the profile here instead of the profile store.
        #[arg(long, short)]
        out: Option<PathBuf>,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// List stored profiles.
    List,
    /// Show a stored profile (JSON).
    Show { name: String },
}

fn analysis_cfg(cfg: &Config) -> Config {
    let mut c = cfg.clone();
    c.include_samples = true;
    c
}

pub fn profile_cmd(c: ProfileCmd, lexargs: &LexArgs) -> Result<()> {
    match c {
        ProfileCmd::Build { name, files, out, config } => {
            if !stored_name_ok(&name) {
                bail!("profile names use letters, digits, '_', '-' and '.' (not first, and not ending in .json), up to 64");
            }
            let cfg = analysis_cfg(&load_config(config.as_deref())?);
            let lex = lexargs.load()?;
            let mut reports = Vec::new();
            for f in &files {
                let src = read(f)?;
                let r = deck_core::analyze(&src, &lex, &cfg).map_err(anyhow::Error::msg).with_context(|| format!("analysing {}", f.display()))?;
                let label = f.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                reports.push((label, r));
            }
            let refs: Vec<(String, &deck_core::analysis::Report)> = reports.iter().map(|(n, r)| (n.clone(), r)).collect();
            let p = profile::build(&name, &refs).map_err(anyhow::Error::msg)?;
            let path = match out {
                Some(o) => o,
                None => {
                    let dir = profiles_dir()?;
                    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
                    dir.join(format!("{name}.json"))
                }
            };
            write_out(Some(&path), &pretty(&p)?)?;
            let words: usize = p.chapters.iter().map(|c| c.words).sum();
            eprintln!("deck: profile '{name}' from {} chapters ({words} words) written to {}", p.chapters.len(), path.display());
            Ok(())
        }
        ProfileCmd::List => {
            let dir = profiles_dir()?;
            let Ok(entries) = std::fs::read_dir(&dir) else {
                eprintln!("deck: no profiles yet ({})", dir.display());
                return Ok(());
            };
            let mut names: Vec<String> = entries
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_string))
                .collect();
            names.sort();
            for n in names {
                match load_stored_profile(&n) {
                    Ok(p) => println!("{n:<24} {} chapters, config {}", p.chapters.len(), p.config_hash),
                    Err(_) => println!("{n:<24} (unreadable)"),
                }
            }
            Ok(())
        }
        ProfileCmd::Show { name } => {
            println!("{}", pretty(&load_profile(&name)?)?);
            Ok(())
        }
    }
}

#[derive(Args)]
pub struct CorrelateArgs {
    /// Profile name (from deck profile list) or path to a profile .json.
    #[arg(long)]
    profile: String,
    /// Stream: all, narration or dialogue.
    #[arg(long, default_value = "all")]
    stream: String,
    /// Show pairs with |r| at least this.
    #[arg(long, default_value_t = 0.5)]
    min: f64,
    #[arg(long, value_enum, default_value = "table")]
    format: OutFormat,
}

/// The advisory correlation report stored in a profile (spec §7). Nothing is pruned.
pub fn correlate_cmd(a: CorrelateArgs) -> Result<()> {
    let p = load_profile(&a.profile)?;
    if p.correlations.is_empty() {
        bail!("profile '{}' has no correlation table; rebuild it with deck profile build", p.name);
    }
    let Some(list) = p.correlations.get(&a.stream) else {
        bail!("no stream '{}' in profile '{}' (it has: {})", a.stream, p.name, p.correlations.keys().cloned().collect::<Vec<_>>().join(", "));
    };
    let shown: Vec<_> = list.iter().filter(|c| c.r.abs() >= a.min).collect();
    if a.format == OutFormat::Json {
        println!("{}", pretty(&shown)?);
        return Ok(());
    }
    println!("profile '{}', {} chapters, stream {}: Spearman r over aligned sentences, |r| ≥ {}", p.name, p.chapters.len(), a.stream, a.min);
    if p.chapters.len() < 3 {
        println!("(intervals need at least 3 chapters)");
    }
    println!("{:<26} {:<26} {:>7}  {:<17} {:>6}", "signal", "signal", "r", "95% interval", "n");
    for c in &shown {
        let ci = match (c.lo, c.hi) {
            (Some(lo), Some(hi)) => format!("[{lo:+.2}, {hi:+.2}]"),
            _ => "-".into(),
        };
        let flag = if c.r.abs() >= 0.75 { "  largely overlapping" } else { "" };
        println!("{:<26} {:<26} {:>+7.2}  {:<17} {:>6}{flag}", c.a, c.b, c.r, ci, c.n);
    }
    eprintln!("deck: {} of {} pairs shown. Advisory only: overlapping signals are kept; choose which to steer.", shown.len(), list.len());
    Ok(())
}

#[derive(Clone, Copy, ValueEnum, PartialEq)]
pub enum OutFormat {
    Json,
    Table,
}

#[derive(Args)]
pub struct CompareArgs {
    /// Input file, or - for standard input.
    input: String,
    /// Profile name (from deck profile list) or path to a profile .json.
    #[arg(long)]
    profile: String,
    /// Below this many samples, z-scores are left empty.
    #[arg(long, default_value_t = 10)]
    min_samples: usize,
    #[arg(long, value_enum, default_value = "table")]
    format: OutFormat,
    #[arg(long, short)]
    out: Option<PathBuf>,
    #[arg(long)]
    config: Option<PathBuf>,
}

fn compare_table(c: &profile::Comparison) -> String {
    let f = |v: Option<f64>| v.map(|x| format!("{x:.3}")).unwrap_or_else(|| "-".into());
    let mut s = format!("against profile '{}'\n", c.profile);
    if let Some(why) = &c.skipped_reason {
        s.push_str(&format!("not compared: {} ({why})\n", c.skipped.join(", ")));
    }
    s.push_str(&format!("\n{:<28} {:<10} {:>7} {:>9} {:>9} {:>7} {:>7}  {:<7} runs\n", "signal", "stream", "samples", "median", "profile", "z", "z(ch)", "band"));
    for (id, streams) in &c.signals {
        for (stream, x) in streams {
            if x.samples == 0 {
                continue;
            }
            let runs: Vec<String> = x.runs.iter().map(|r| format!("¶{}–{} {}", r.paragraphs[0] + 1, r.paragraphs[1] + 1, r.side)).collect();
            let row = format!(
                "{id:<28} {stream:<10} {:>7} {:>9} {:>9} {:>7} {:>7}  {:<7} {}",
                x.samples,
                f(x.median),
                f(x.profile_median),
                x.z.map(|z| format!("{z:+.2}")).unwrap_or_else(|| "-".into()),
                x.z_chapter.map(|z| format!("{z:+.2}")).unwrap_or_else(|| "-".into()),
                x.position,
                runs.join(", ")
            );
            s.push_str(row.trim_end());
            s.push('\n');
        }
    }
    s
}

pub fn compare_cmd(a: CompareArgs, lexargs: &LexArgs) -> Result<()> {
    let cfg = analysis_cfg(&load_config(a.config.as_deref())?);
    let prof = load_profile(&a.profile)?;
    let lex = lexargs.load()?;
    let src = read_input(&a.input)?;
    let r = deck_core::analyze(&src, &lex, &cfg).map_err(anyhow::Error::msg)?;
    let c = profile::compare(&r, &prof, a.min_samples).map_err(anyhow::Error::msg)?;
    let text = match a.format {
        OutFormat::Json => pretty(&c)?,
        OutFormat::Table => compare_table(&c),
    };
    write_out(a.out.as_deref(), &text)
}

// ---------------------------------------------------------------------------------------------
// suggest
// ---------------------------------------------------------------------------------------------

#[derive(Args)]
pub struct SuggestArgs {
    /// Input file, or - for standard input.
    input: String,
    /// Also list the passages that sit outside this profile's usual range.
    #[arg(long)]
    profile: Option<String>,
    #[arg(long, default_value_t = 10)]
    min_samples: usize,
    #[arg(long, value_enum, default_value = "table")]
    format: OutFormat,
    #[arg(long, short)]
    out: Option<PathBuf>,
    #[arg(long)]
    config: Option<PathBuf>,
}

/// What the opinionated rules would change, and (with a profile) which passages stand out.
pub fn suggest_cmd(a: SuggestArgs, lexargs: &LexArgs) -> Result<()> {
    let cfg = analysis_cfg(&load_config(a.config.as_deref())?);
    let lex = lexargs.load()?;
    let src = read_input(&a.input)?;
    // Each opinionated rule on its own, so one rule's edits do not hide another's. Quote-style
    // conversion and contractions are a direction the author chooses, not a suggestion, so they are left out.
    let mut edits = Vec::new();
    if lex.tagger().is_none() {
        let skipped: Vec<&str> = transform::RULES.iter().filter(|r| r.safety == Safety::Opinionated && transform::needs_pos(r)).map(|r| r.id).collect();
        eprintln!("deck: the POS model is not installed, so {} were not checked (see the README)", skipped.join(" and "));
    }
    for r in transform::RULES.iter().filter(|r| r.safety == Safety::Opinionated && r.phase <= transform::IMPLEMENTED_PHASE && (!transform::needs_pos(r) || lex.tagger().is_some()) && !["typo.quote_style", "lex.contractions"].contains(&r.id)) {
        let tc = TransformConfig { only: Some(vec![r.id.to_string()]), ..TransformConfig::default() };
        let out = transform::run(&src, &lex, &tc, cfg.quote_style).map_err(anyhow::Error::msg)?;
        // Repair edits are positioned in the already-edited text; they are follow-ons, not
        // suggestions, and their offsets do not fit the source.
        for log in out.rules {
            edits.extend(log.edits.into_iter().filter(|e| e.rule != "repair"));
        }
    }
    edits.sort_by_key(|e| e.span[0]);
    let comparison = match &a.profile {
        Some(p) => {
            let prof = load_profile(p)?;
            let r = deck_core::analyze(&src, &lex, &cfg).map_err(anyhow::Error::msg)?;
            Some(profile::compare(&r, &prof, a.min_samples).map_err(anyhow::Error::msg)?)
        }
        None => None,
    };
    let text = match a.format {
        OutFormat::Json => pretty(&json!({"schema": "prosedeck.suggest/0.1", "edits": edits, "comparison": comparison}))?,
        OutFormat::Table => {
            let mut s = format!("{} possible edits from the opinionated rules (deck transform --enable <rule> applies them):\n\n", edits.len());
            // Byte offsets snapped back to a character boundary, so slicing can never panic.
            let snap = |mut i: usize| {
                i = i.min(src.len());
                while !src.is_char_boundary(i) {
                    i -= 1;
                }
                i
            };
            for e in &edits {
                let line = src[..snap(e.span[0])].matches('\n').count() + 1;
                if e.before.trim().is_empty() {
                    // A split or join: show the words either side instead of the whitespace.
                    let (a0, b0) = (snap(e.span[0]), snap(e.span[1]));
                    let left: String = src[..a0].chars().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
                    let right: String = src[b0..].chars().take(30).collect();
                    let what = if e.after.contains("\n\n") { "new paragraph" } else { "join" };
                    s.push_str(&format!("  line {line:<5} {:<22} {what}: …{} ‖ {}…\n", e.rule, left.replace('\n', " "), right.replace('\n', " ")));
                } else {
                    s.push_str(&format!("  line {line:<5} {:<22} {:?} → {:?}\n", e.rule, e.before, e.after));
                }
            }
            if let Some(c) = &comparison {
                s.push_str("\nPassages outside the profile's usual range:\n");
                let mut any = false;
                for (id, streams) in &c.signals {
                    for (stream, x) in streams {
                        for r in &x.runs {
                            any = true;
                            s.push_str(&format!("  ¶{}–{}  {id} ({stream}) {}\n", r.paragraphs[0] + 1, r.paragraphs[1] + 1, r.side));
                        }
                    }
                }
                if !any {
                    s.push_str("  none\n");
                }
                if let Some(why) = &c.skipped_reason {
                    s.push_str(&format!("  not compared: {} ({why})\n", c.skipped.join(", ")));
                }
            }
            s
        }
    };
    write_out(a.out.as_deref(), &text)
}

// ---------------------------------------------------------------------------------------------
// mix
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, ValueEnum)]
pub enum ScopeArg {
    Flagged,
    Full,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ProviderArg {
    Openrouter,
    Anthropic,
    Openai,
    Replay,
}

#[derive(Args)]
pub struct MixArgs {
    /// Input file, or - for standard input.
    input: String,
    /// Preset file (TOML or JSON): targets, transforms, mix options and provider.
    #[arg(long)]
    preset: Option<PathBuf>,
    /// A relative target, e.g. sentence.contrast=+1 or echo.near@narration=-0.5 (repeatable).
    #[arg(long = "relative", short = 'r')]
    relative: Vec<String>,
    /// A profile target: match a stored profile, e.g. sentence.length=profile:mine (repeatable).
    #[arg(long = "target", short = 't')]
    target: Vec<String>,
    /// A file of curve targets ([[target]] tables with kind = "curve" and points), added to the
    /// preset's targets (repeatable).
    #[arg(long)]
    curve: Vec<PathBuf>,
    #[arg(long, value_enum)]
    scope: Option<ScopeArg>,
    /// Repair rounds for islands the gate reverted: 0 or 1 (overrides the preset).
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=1))]
    repair: Option<u8>,
    /// Send at most this many islands, the worst first (0 = no limit; overrides the preset).
    #[arg(long)]
    max_islands: Option<usize>,
    /// Run mode: oneshot writes the mixed text; review writes a patch set (JSON) of candidate
    /// rewrites to accept one by one with `deck apply` (overrides the preset; default oneshot).
    #[arg(long, value_enum)]
    mode: Option<MixMode>,
    /// Review mode: candidate rewrites per island, 1 to 6 (overrides the preset).
    #[arg(long, value_parser = clap::value_parser!(usize))]
    candidates: Option<usize>,
    /// Have the meaning judge read the rewrites (default: on in review mode, off in one-shot).
    #[arg(long, overrides_with = "no_judge")]
    judge: bool,
    /// Do not run the meaning judge.
    #[arg(long, overrides_with = "judge")]
    no_judge: bool,
    /// Plan and estimate the cost only: no model calls.
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    max_calls: Option<usize>,
    /// Stop before spending more than this: each call first reserves its whole output allowance and a
    /// generous estimate of its input (needs
    /// prices in the preset or --price-in/--price-out). Firm in practice; a run that ends over says so.
    #[arg(long)]
    max_cost: Option<f64>,
    #[arg(long, value_enum)]
    provider: Option<ProviderArg>,
    #[arg(long)]
    model: Option<String>,
    /// OpenAI-compatible endpoint base URL (e.g. a local server).
    #[arg(long)]
    base_url: Option<String>,
    /// Replay provider: JSON file of recorded replies.
    #[arg(long)]
    replay: Option<PathBuf>,
    /// Price per million input tokens.
    #[arg(long)]
    price_in: Option<f64>,
    /// Price per million output tokens.
    #[arg(long)]
    price_out: Option<f64>,
    /// Reasoning effort for thinking models: low, medium, high (Anthropic and OpenRouter).
    #[arg(long, value_parser = ["low", "medium", "high", "xhigh", "max"])]
    effort: Option<String>,
    /// Do not read or write the reply cache.
    #[arg(long)]
    no_cache: bool,
    /// Write the mixed text (review mode: the patch set) here instead of standard output.
    #[arg(long, short)]
    out: Option<PathBuf>,
    /// Write the mix report (JSON) here.
    #[arg(long)]
    report: Option<PathBuf>,
    #[arg(long)]
    config: Option<PathBuf>,
}

#[derive(Args)]
pub struct ApplyArgs {
    /// The chapter the patches were made from, or - for standard input.
    input: String,
    /// The patch set from `deck mix --mode review`.
    #[arg(long)]
    patches: PathBuf,
    /// Patches to apply, comma-separated: 3.1 (island 3's first candidate), T:typo.quotes (a
    /// transform), T:* (every transform), * (every island's best candidate).
    #[arg(long, value_delimiter = ',')]
    accept: Vec<String>,
    /// Write the text here instead of standard output.
    #[arg(long, short)]
    out: Option<PathBuf>,
    /// Write the apply report (JSON) here.
    #[arg(long)]
    report: Option<PathBuf>,
    #[arg(long)]
    config: Option<PathBuf>,
}

pub fn apply_cmd(a: ApplyArgs, lexargs: &LexArgs) -> Result<()> {
    {
        // Before anything else. The text may replace the chapter (it is the chapter, changed);
        // never the patch set or the configuration.
        let cfg_file = config_path(a.config.as_deref());
        let others: Vec<&Path> = std::iter::once(a.patches.as_path()).chain(cfg_file.as_deref()).collect();
        check_paths(&others, a.out.as_deref(), a.report.as_deref(), false)?;
        if a.input != "-" {
            check_paths(&[Path::new(&a.input)], a.out.as_deref(), a.report.as_deref(), true)?;
        }
    }
    let cfg = load_config(a.config.as_deref())?;
    let lex = lexargs.load()?;
    let src = read_input(&a.input)?;
    let raw = std::fs::read_to_string(&a.patches).with_context(|| format!("reading {}", a.patches.display()))?;
    let set: deck_core::mix::review::PatchSet = serde_json::from_str(&raw).with_context(|| format!("{} is not a patch set", a.patches.display()))?;
    let (src, form) = reviewed_form(src, &set.original_hash);
    let mut out = deck_core::mix::review::apply(&src, &lex, &cfg, &set, &a.accept).map_err(anyhow::Error::msg)?;
    if form.crlf {
        out.text = out.text.replace('\n', "\r\n");
    }
    if form.bom {
        out.text.insert(0, '\u{feff}');
    }
    write_out(a.out.as_deref(), &out.text)?;
    if let Some(r) = &a.report {
        write_out(Some(r), &pretty(&out.report)?)?;
    }
    let r = &out.report;
    eprintln!("deck: applied {} patch(es) and {} transform(s); objective {:.3} → {:.3}", r.applied.len(), r.transforms.len(), r.objective_before, r.objective_after);
    for (id, why) in &r.skipped {
        eprintln!("  skipped {id}: {why}");
    }
    for t in &r.targets {
        let f = |v: Option<f64>| v.map(|x| format!("{x:.3}")).unwrap_or_else(|| "-".into());
        eprintln!("  {} ({}): {} → {} {}", t.signal, t.stream, f(t.before), f(t.after), if t.met { "met" } else { "not met" });
    }
    for w in &r.warnings {
        eprintln!("  warning: {w}");
    }
    Ok(())
}

fn review_summary(r: &deck_mix::ReviewOutput) -> String {
    let set = &r.patches;
    let mut s = String::new();
    let cost = |c: Option<f64>| c.map(|x| format!(", cost {x:.4}")).unwrap_or_default();
    s.push_str(&format!("  transforms: {}\n", if set.transforms.is_empty() { "none".into() } else { set.transforms.iter().map(|t| format!("{} ({})", t.id, t.edits)).collect::<Vec<_>>().join(", ") }));
    let mut islands: Vec<usize> = set.patches.iter().map(|p| p.island).collect();
    islands.dedup();
    for i in islands {
        let ps: Vec<String> = set
            .patches
            .iter()
            .filter(|p| p.island == i)
            .map(|p| {
                let j = match &p.judge {
                    Some(v) if v.keeps_meaning => ", judge ok".to_string(),
                    Some(v) if v.issues.is_empty() => ", judge: meaning changed".to_string(),
                    Some(v) => format!(", judge: {}", v.issues.iter().map(|x| x.kind.clone()).collect::<Vec<_>>().join("/")),
                    None => String::new(),
                };
                format!("{} {} {:+.3}{j}", p.id, p.approach, p.objective_delta)
            })
            .collect();
        s.push_str(&format!("  island {i}: {}\n", ps.join("; ")));
    }
    s.push_str(&format!("  rejected candidates: {}\n", set.rejected.len()));
    s.push_str(&format!("  estimate: {} calls, ~{} in / ~{} out tokens{}\n", r.estimate.calls, r.estimate.in_tokens, r.estimate.out_tokens, cost(r.estimate.cost)));
    if !r.dry_run {
        s.push_str(&format!("  actual: {} calls ({} cached), {} in / {} out tokens{}\n", r.actual.calls, r.actual.cached, r.actual.in_tokens, r.actual.out_tokens, cost(r.actual.cost)));
    }
    for w in &set.warnings {
        s.push_str(&format!("  warning: {w}\n"));
    }
    s
}

fn build_preset(a: &MixArgs) -> Result<Preset> {
    let mut p = match &a.preset {
        Some(f) => load_preset(f)?,
        None => Preset::default(),
    };
    // Targets from the command line replace the preset's for the same signal and stream; two
    // command-line targets for the same signal and stream are an error, not a silent choice.
    let mut cli: Vec<deck_core::preset::Target> = Vec::new();
    for f in &a.curve {
        let text = read(f)?;
        let json = f.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) || text.trim_start().starts_with('{');
        cli.extend(Preset::curve_file(&text, json).map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?);
    }
    for spec in &a.relative {
        cli.push(Preset::parse_relative(spec).map_err(anyhow::Error::msg)?);
    }
    for spec in &a.target {
        cli.push(Preset::parse_profile_target(spec).map_err(anyhow::Error::msg)?);
    }
    let mut seen = std::collections::BTreeSet::new();
    for t in &cli {
        if !seen.insert((t.signal.clone(), t.stream)) {
            bail!("two targets for {} ({}) on the command line; give one", t.signal, t.stream.as_str());
        }
    }
    p.targets.retain(|x| !seen.contains(&(x.signal.clone(), x.stream)));
    p.targets.extend(cli);
    if let Some(s) = a.scope {
        p.mix.scope = match s {
            ScopeArg::Flagged => Scope::Flagged,
            ScopeArg::Full => Scope::Full,
        };
    }
    if let Some(r) = a.repair {
        p.mix.repair = r;
    }
    if let Some(m) = a.mode {
        p.mix.mode = match m {
            MixMode::Oneshot => deck_core::preset::Mode::Oneshot,
            MixMode::Review => deck_core::preset::Mode::Review,
        };
    }
    if let Some(n) = a.candidates {
        p.mix.candidates = n;
    }
    if a.judge {
        p.mix.judge = Some(true);
    } else if a.no_judge {
        p.mix.judge = Some(false);
    }
    if let Some(n) = a.max_islands {
        p.mix.max_islands = n;
    }
    if let Some(n) = a.max_calls {
        p.mix.max_calls = n;
    }
    if a.max_cost.is_some() {
        p.mix.max_cost = a.max_cost;
    }
    if let Some(pr) = a.provider {
        p.provider.name = match pr {
            ProviderArg::Openrouter => ProviderKind::Openrouter,
            ProviderArg::Anthropic => ProviderKind::Anthropic,
            ProviderArg::Openai => ProviderKind::Openai,
            ProviderArg::Replay => ProviderKind::Replay,
        };
    }
    if let Some(m) = &a.model {
        p.provider.model = m.clone();
    }
    if a.base_url.is_some() {
        p.provider.base_url = a.base_url.clone();
    }
    if let Some(r) = &a.replay {
        p.provider.name = ProviderKind::Replay;
        p.provider.replay_file = Some(r.to_string_lossy().to_string());
    }
    // List prices for the provider and model now chosen first; then any price given here
    // replaces its own one (the other keeps the new model's list price).
    let mut p = p.with_defaults();
    if a.price_in.is_some() {
        p.provider.price_in_per_mtok = a.price_in;
        p.provider.price_in_inferred = false;
    }
    if a.price_out.is_some() {
        p.provider.price_out_per_mtok = a.price_out;
        p.provider.price_out_inferred = false;
    }
    if a.no_cache {
        p.provider.cache = false;
    }
    if a.effort.is_some() {
        p.provider.effort = a.effort.clone();
    }
    Ok(p.with_defaults())
}

fn mix_summary(r: &deck_core::mix::MixReport) -> String {
    let mut s = String::new();
    let f = |v: Option<f64>| v.map(|x| format!("{x:.3}")).unwrap_or_else(|| "-".into());
    for t in &r.targets {
        let how = match (&t.profile, t.kind) {
            (Some(p), _) => format!("profile {p}"),
            (None, deck_core::preset::TargetKind::Curve) => "curve".into(),
            _ => format!("{:+}", t.delta),
        };
        let env = t.envelope.map(|[a, b]| format!(", envelope {a:.2} → {b:.2}")).unwrap_or_default();
        s.push_str(&format!(
            "  {} ({}) {how}: {} → {} → {}  band [{:.3}, {:.3}] {}{env}\n",
            t.signal,
            t.stream.as_str(),
            f(t.original),
            f(t.post_transform),
            f(t.final_),
            t.band[0],
            t.band[1],
            if t.met { "met" } else { "not met" }
        ));
    }
    let mut counts = std::collections::BTreeMap::new();
    for i in &r.islands {
        *counts.entry(i.fate.as_str()).or_insert(0) += 1;
    }
    let fates: Vec<String> = counts.iter().map(|(k, v)| format!("{v} {k}")).collect();
    let cost = |c: Option<f64>| c.map(|x| format!(", cost {x:.4}")).unwrap_or_default();
    s.push_str(&format!(
        "  islands: {}\n  estimate: {} calls, ~{} in / ~{} out tokens{}\n",
        if fates.is_empty() { "none".into() } else { fates.join(", ") },
        r.estimate.calls,
        r.estimate.in_tokens,
        r.estimate.out_tokens,
        cost(r.estimate.cost)
    ));
    if !r.dry_run {
        s.push_str(&format!(
            "  actual: {} calls ({} cached), {} in / {} out tokens{}\n",
            r.actual.calls,
            r.actual.cached,
            r.actual.in_tokens,
            r.actual.out_tokens,
            cost(r.actual.cost)
        ));
    }
    for w in &r.warnings {
        s.push_str(&format!("  warning: {w}\n"));
    }
    s
}

pub fn mix_cmd(a: MixArgs, lexargs: &LexArgs) -> Result<()> {
    {
        // Before anything else: no output over the preset, configuration, curve or replay files,
        // and none over each other. The chapter is checked once the mode is known.
        let cfg_file = config_path(a.config.as_deref());
        let others: Vec<&Path> = a.preset.iter().chain(cfg_file.iter()).chain(a.curve.iter()).chain(a.replay.iter()).map(|p| p.as_path()).collect();
        check_paths(&others, a.out.as_deref(), a.report.as_deref(), false)?;
    }
    let cfg = load_config(a.config.as_deref())?;
    let preset = build_preset(&a)?;
    let lex = lexargs.load()?;
    let src = read_input(&a.input)?;
    let profiles = load_profiles(&preset, false)?;
    let review = preset.mix.mode == deck_core::preset::Mode::Review;
    {
        // Review's output is a patch set, not text: never over the chapter. The report never
        // goes over the chapter, and the two outputs never over each other.
        let inputs: Vec<&Path> = if a.input == "-" { Vec::new() } else { vec![Path::new(&a.input)] };
        check_paths(&inputs, a.out.as_deref(), a.report.as_deref(), !review)?;
        // The files the preset itself names: its replay file and its profiles.
        let mut named: Vec<PathBuf> = preset.provider.replay_file.iter().map(PathBuf::from).collect();
        for n in preset.profiles() {
            named.push(profile_path(&n)?);
        }
        let named: Vec<&Path> = named.iter().map(|p| p.as_path()).collect();
        check_paths(&named, a.out.as_deref(), a.report.as_deref(), false)?;
    }
    if review {
        let out = deck_mix::review(&src, &lex, &cfg, &preset, &deck_mix::RunOptions { dry_run: a.dry_run, profiles }).map_err(anyhow::Error::msg)?;
        if !a.dry_run {
            write_out(a.out.as_deref(), &pretty(&out.patches)?)?;
        }
        if let Some(r) = &a.report {
            write_out(Some(r), &pretty(&out)?)?;
        }
        eprint!("deck: {}\n{}", if a.dry_run { "review dry run (no calls made)" } else { "review finished; accept patches with deck apply" }, review_summary(&out));
        return Ok(());
    }
    let out = deck_mix::oneshot(&src, &lex, &cfg, &preset, &deck_mix::RunOptions { dry_run: a.dry_run, profiles }).map_err(anyhow::Error::msg)?;
    if !a.dry_run {
        write_out(a.out.as_deref(), &out.text)?;
    }
    if let Some(r) = &a.report {
        write_out(Some(r), &pretty(&out.report)?)?;
    }
    eprint!("deck: {}\n{}", if a.dry_run { "dry run (no calls made)" } else { "mix finished" }, mix_summary(&out.report));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cache
// ---------------------------------------------------------------------------------------------

#[derive(Subcommand)]
pub enum CacheCmd {
    /// Delete every cached model reply.
    Clear,
    /// Show where the cache is and how many replies it holds.
    Info,
}

pub fn cache_cmd(c: CacheCmd) -> Result<()> {
    let dir = deck_mix::provider::cache_dir().context("no cache folder")?;
    // Only our own reply files (64 hex digits + .json): never anything else in a folder the user
    // may have pointed elsewhere, and never a recursive delete.
    let ours = |p: &Path| {
        let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        p.is_file() && p.extension().is_some_and(|x| x == "json") && name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit())
    };
    let files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
        Ok(d) => d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| ours(p)).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    match c {
        CacheCmd::Info => println!("{} ({} replies)", dir.display(), files.len()),
        CacheCmd::Clear => {
            let mut removed = 0;
            for p in &files {
                std::fs::remove_file(p).with_context(|| format!("removing {}", p.display()))?;
                removed += 1;
            }
            eprintln!("deck: removed {removed} cached replies from {}", dir.display());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// keys
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, ValueEnum)]
pub enum MixMode {
    Oneshot,
    Review,
}

#[derive(Subcommand)]
pub enum KeysCmd {
    /// Create ~/.prosedeck/keys.toml as a commented template to paste keys into (never overwrites).
    Init,
    /// Show which providers have a key and where it comes from (never the key itself).
    Status,
}

pub fn keys_cmd(c: KeysCmd) -> Result<()> {
    let path = home()?.join("keys.toml");
    match c {
        KeysCmd::Init => {
            if path.exists() {
                eprintln!("deck: {} already exists; left unchanged", path.display());
            } else {
                std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
                std::fs::write(&path, deck_mix::provider::KEYS_TEMPLATE).with_context(|| format!("writing {}", path.display()))?;
                eprintln!("deck: created {}. Open it, paste a key between the quotes and save.", path.display());
            }
        }
        KeysCmd::Status => {
            println!("keys file: {}{}", path.display(), if path.exists() { "" } else { " (not created: run deck keys init)" });
            for (name, kind) in [("anthropic", ProviderKind::Anthropic), ("openrouter", ProviderKind::Openrouter), ("openai", ProviderKind::Openai)] {
                println!("  {name:<11} {}", deck_mix::provider::key_source(kind).map(|s| format!("set ({s})")).unwrap_or_else(|| "not set".into()));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// models
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, ValueEnum)]
pub enum ListProvider {
    Openrouter,
    Anthropic,
    Openai,
}

#[derive(Args)]
pub struct ModelsArgs {
    /// Whose list. OpenRouter covers every company and needs no key; the others use yours.
    #[arg(long, value_enum, default_value = "openrouter")]
    provider: ListProvider,
    /// Only companies whose name contains this (OpenAI, Anthropic, Z.ai…).
    #[arg(long)]
    company: Option<String>,
    /// Fetch the list again even if the saved one is under a day old.
    #[arg(long)]
    refresh: bool,
    #[arg(long)]
    json: bool,
}

pub fn models_cmd(a: ModelsArgs) -> Result<()> {
    let kind = match a.provider {
        ListProvider::Openrouter => ProviderKind::Openrouter,
        ListProvider::Anthropic => ProviderKind::Anthropic,
        ListProvider::Openai => ProviderKind::Openai,
    };
    let mut list = deck_mix::models::list(kind, a.refresh).map_err(anyhow::Error::msg)?;
    if let Some(c) = &a.company {
        let c = c.to_lowercase();
        list.models.retain(|m| m.company.to_lowercase().contains(&c));
    }
    if a.json {
        println!("{}", serde_json::to_string(&list)?);
        return Ok(());
    }
    if let Some(n) = &list.note {
        eprintln!("deck: {n}");
    }
    // At least cents, and as many places as the price has.
    let price = |p: f64| {
        let s = format!("{p:.6}");
        let keep = s.trim_end_matches('0').len().max(s.len() - 4);
        s[..keep].to_string()
    };
    println!("{:<18} {:<34} {:>8} {:>8} {:>5}  id", "company", "model", "$/M in", "$/M out", "score");
    for m in &list.models {
        let score = m.score.map(|s| format!("{s:.0}")).unwrap_or_default();
        println!("{:<18} {:<34} {:>8} {:>8} {:>5}  {}", m.company, m.name, price(m.price_in), price(m.price_out), score, m.id);
    }
    if list.models.iter().any(|m| m.score.is_some()) {
        println!("\nScores: Artificial Analysis Intelligence Index (https://artificialanalysis.ai). They test reasoning, not prose.");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// --stdio: one JSON request per line, one JSON response per line.
// ---------------------------------------------------------------------------------------------

fn stdio_request(v: &Value, lex: &Lexicon, base_cfg: &Config) -> Result<Value, String> {
    let op = v["op"].as_str().ok_or("missing \"op\"")?;
    let text = || v["text"].as_str().ok_or_else(|| "missing \"text\"".to_string());
    let cfg = match v.get("config") {
        Some(c) if !c.is_null() => {
            let c: Config = serde_json::from_value(c.clone()).map_err(|e| format!("config: {e}"))?;
            c.validate()?;
            c
        }
        _ => base_cfg.clone(),
    };
    match op {
        "ping" => Ok(json!({"engine": env!("CARGO_PKG_VERSION")})),
        "analyze" => {
            let r = deck_core::analyze(text()?, lex, &cfg)?;
            serde_json::to_value(r).map_err(|e| e.to_string())
        }
        "transform" => {
            let tc: TransformConfig = match v.get("transforms") {
                Some(t) if !t.is_null() => serde_json::from_value(t.clone()).map_err(|e| format!("transforms: {e}"))?,
                _ => match v.get("preset") {
                    Some(p) if !p.is_null() => Preset::from_json(&p.to_string())?.transforms,
                    _ => TransformConfig::default(),
                },
            };
            let out = transform::run(text()?, lex, &tc, cfg.quote_style)?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        "mix" => {
            // Wrong types are errors, never silent defaults: a mistyped "dry_run" must not spend money.
            let mut preset = Preset::from_json(&v.get("preset").cloned().unwrap_or(json!({})).to_string())?;
            // "mode" overrides the preset's; absent, the preset decides (default oneshot).
            match v.get("mode") {
                None | Some(Value::Null) => {}
                Some(Value::String(m)) if m == "oneshot" => preset.mix.mode = deck_core::preset::Mode::Oneshot,
                Some(Value::String(m)) if m == "review" => preset.mix.mode = deck_core::preset::Mode::Review,
                Some(Value::String(m)) => return Err(format!("unknown mode '{m}' (oneshot or review)")),
                Some(_) => return Err("\"mode\" must be a string".into()),
            }
            let dry_run = match v.get("dry_run") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err("\"dry_run\" must be true or false".into()),
            };
            // The replay provider reads a file named in the request: not for another program to
            // choose. It stays available on the command line.
            if preset.provider.name == deck_core::preset::ProviderKind::Replay {
                return Err("the replay provider is not available over --stdio".into());
            }
            // A server address chosen by another program could receive the stored key for
            // compatible servers: only the providers' official addresses over --stdio.
            if preset.provider.base_url.is_some() {
                return Err("base_url is not available over --stdio; set a custom server on the command line".into());
            }
            let profiles = load_profiles(&preset, true).map_err(|e| e.to_string())?;
            if preset.mix.mode == deck_core::preset::Mode::Review {
                let out = deck_mix::review(text()?, lex, &cfg, &preset, &deck_mix::RunOptions { dry_run, profiles })?;
                return serde_json::to_value(out).map_err(|e| e.to_string());
            }
            let out = deck_mix::oneshot(text()?, lex, &cfg, &preset, &deck_mix::RunOptions { dry_run, profiles })?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        // Splice accepted review patches into the chapter: {"text", "patches": <patch set>,
        // "accept": ["3.1", "T:*"]}. No model calls.
        "apply" => {
            let set: deck_core::mix::review::PatchSet =
                serde_json::from_value(v.get("patches").cloned().ok_or("missing \"patches\"")?).map_err(|e| format!("\"patches\" is not a patch set: {e}"))?;
            let accept: Vec<String> = match v.get("accept") {
                Some(Value::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).ok_or("\"accept\" must be a list of strings")).collect::<Result<_, _>>()?,
                _ => return Err("\"accept\" must be a list of patch ids".into()),
            };
            let out = deck_core::mix::review::apply(text()?, lex, &cfg, &set, &accept)?;
            serde_json::to_value(out).map_err(|e| e.to_string())
        }
        // For front ends: what can be shown and set, without parsing CLI output.
        "signals" => serde_json::to_value(deck_core::catalogue::CATALOGUE).map_err(|e| e.to_string()),
        "rules" => Ok(Value::Array(
            transform::RULES
                .iter()
                .map(|r| json!({"id": r.id, "safety": r.safety, "phase": r.phase, "lexical": r.lexical, "description": r.description, "available": r.phase <= transform::IMPLEMENTED_PHASE && (!transform::needs_pos(r) || lex.tagger().is_some())}))
                .collect(),
        )),
        "profiles" => {
            let dir = profiles_dir().map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            // No folder yet means no profiles; any other failure is reported, not hidden.
            let entries = match std::fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Array(out)),
                Err(e) => return Err(format!("cannot read the profiles folder: {e}")),
            };
            let mut names = Vec::new();
            for e in entries {
                let e = e.map_err(|e| format!("cannot read the profiles folder: {e}"))?;
                if let Some(n) = e.file_name().to_str().and_then(|n| n.strip_suffix(".json")) {
                    names.push(n.to_string());
                }
            }
            names.sort();
            for n in names {
                match load_stored_profile(&n) {
                    Ok(p) => out.push(json!({"name": n, "chapters": p.chapters.len()})),
                    Err(e) => out.push(json!({"name": n, "chapters": null, "error": e.to_string()})),
                }
            }
            Ok(Value::Array(out))
        }
        "compare" => {
            let name = v["profile"].as_str().ok_or("missing \"profile\"")?;
            let min_samples = match v.get("min_samples") {
                None | Some(Value::Null) => 10,
                Some(x) => x.as_u64().ok_or("\"min_samples\" must be a whole number")? as usize,
            };
            let prof = load_stored_profile(name).map_err(|e| e.to_string())?;
            let r = deck_core::analyze(text()?, lex, &analysis_cfg(&cfg))?;
            let c = profile::compare(&r, &prof, min_samples)?;
            serde_json::to_value(c).map_err(|e| e.to_string())
        }
        "keys" => {
            let mut m = serde_json::Map::new();
            for (name, kind) in [("anthropic", ProviderKind::Anthropic), ("openrouter", ProviderKind::Openrouter), ("openai", ProviderKind::Openai)] {
                m.insert(name.into(), json!(deck_mix::provider::key_source(kind)));
            }
            Ok(Value::Object(m))
        }
        other => Err(format!("unknown op '{other}' (ping, analyze, transform, mix, apply, signals, rules, profiles, compare, keys)")),
    }
}

/// Serve requests on standard input until it closes. Assets load once.
pub fn stdio(lex: &LexArgs, config: Option<&Path>) -> Result<()> {
    let lex = lex.load()?;
    let cfg = load_config(config)?;
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout().lock();
    let mut buf = Vec::new();
    loop {
        // Raw bytes, so one line of bad UTF-8 gets an error reply instead of ending the server.
        buf.clear();
        if input.read_until(b'\n', &mut buf).context("reading standard input")? == 0 {
            break;
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            writeln!(out, "{}", json!({"id": null, "ok": false, "error": "request is not valid UTF-8"}))?;
            out.flush()?;
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(line) {
            Err(e) => json!({"id": null, "ok": false, "error": format!("bad JSON: {e}")}),
            Ok(v) => {
                let id = v.get("id").cloned().unwrap_or(Value::Null);
                // A bug in one request must not take the server down with it.
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stdio_request(&v, &lex, &cfg)));
                match r {
                    Ok(Ok(result)) => json!({"id": id, "ok": true, "result": result}),
                    Ok(Err(e)) => json!({"id": id, "ok": false, "error": e}),
                    Err(_) => json!({"id": id, "ok": false, "error": "internal error while handling this request (please report it)"}),
                }
            }
        };
        writeln!(out, "{resp}")?;
        out.flush()?;
    }
    Ok(())
}

/// How a chapter file differs from the text its patches were made from.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FileForm {
    /// Line endings "\r\n" in the file, "\n" in the review.
    pub crlf: bool,
    /// A byte-order mark in the file, none in the review.
    pub bom: bool,
}

/// The desktop app reviews a chapter as .NET reads it: no byte-order mark, line endings "\n". A
/// file that differs from that only in those ways is the same chapter. Returns the text as
/// reviewed, and what to restore in the output.
pub(crate) fn reviewed_form(src: String, original_hash: &str) -> (String, FileForm) {
    use deck_core::lexicon::short_hash;
    if short_hash(&src) == original_hash {
        return (src, FileForm::default());
    }
    let bom = src.starts_with('\u{feff}');
    let body = if bom { &src['\u{feff}'.len_utf8()..] } else { &src[..] };
    // Only line endings that are all "\r\n" can be restored exactly; mixed ones are not touched
    // (apply then refuses the chapter as changed).
    let all_crlf = body.contains("\r\n") && body.matches("\r\n").count() == body.matches('\n').count();
    for crlf in [false, true] {
        if crlf && !all_crlf {
            continue;
        }
        let t = if crlf { body.replace("\r\n", "\n") } else { body.to_string() };
        if (bom || crlf) && short_hash(&t) == original_hash {
            return (t, FileForm { crlf, bom });
        }
    }
    (src, FileForm::default())
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_windows_copy_of_a_reviewed_chapter_is_the_same_chapter() {
        use deck_core::lexicon::short_hash;
        let lf = "One.\n\nTwo.\n";
        let h = short_hash(lf);
        let plain = FileForm::default();
        assert_eq!(reviewed_form("One.\r\n\r\nTwo.\r\n".into(), &h), (lf.to_string(), FileForm { crlf: true, bom: false }));
        assert_eq!(reviewed_form("\u{feff}One.\n\nTwo.\n".into(), &h), (lf.to_string(), FileForm { crlf: false, bom: true }));
        assert_eq!(reviewed_form("\u{feff}One.\r\n\r\nTwo.\r\n".into(), &h), (lf.to_string(), FileForm { crlf: true, bom: true }));
        assert_eq!(reviewed_form(lf.into(), &h), (lf.to_string(), FileForm::default()));
        // Another chapter stays as it is (apply then refuses it as changed).
        assert_eq!(reviewed_form("Three.\r\n".into(), &h), ("Three.\r\n".to_string(), FileForm::default()));
        // Mixed line endings could not be restored exactly: left as they are.
        let mixed = "One.\r\n\nTwo.\n";
        assert_eq!(reviewed_form(mixed.into(), &h), (mixed.to_string(), FileForm::default()));
        // A chapter reviewed with its "\r\n" endings is used as it is.
        let crlf = "One.\r\nTwo.\r\n";
        assert_eq!(reviewed_form(crlf.into(), &short_hash(crlf)), (crlf.to_string(), plain));
    }

    #[test]
    fn outputs_never_land_on_inputs_or_each_other() {
        let dir = std::env::temp_dir().join(format!("deck-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let chapter = dir.join("chapter.md");
        std::fs::write(&chapter, "text").unwrap();
        // A new file named two ways (relative to an existing folder, and absolute) is one file.
        let new_abs = dir.join("out.json");
        assert!(same_file(&new_abs, &dir.join(".").join("out.json")));
        // Windows names differ only in case: the same file there.
        assert_eq!(same_file(&new_abs, &dir.join("OUT.json")), cfg!(windows));
        // The report never over the chapter, even in one-shot mode; the two outputs never together.
        assert!(check_paths(&[&chapter], None, Some(&chapter), true).is_err());
        assert!(check_paths(&[&chapter], Some(&new_abs), Some(&dir.join(".").join("out.json")), true).is_err());
        // One-shot may replace the chapter; review may not.
        assert!(check_paths(&[&chapter], Some(&chapter), None, true).is_ok());
        assert!(check_paths(&[&chapter], Some(&chapter), None, false).is_err());
        assert!(check_paths(&[&chapter], Some(&new_abs), Some(&dir.join("r.json")), false).is_ok());
        // A report written to a hard link of the chapter replaces the link, never the chapter.
        let link = dir.join("link.json");
        if std::fs::hard_link(&chapter, &link).is_ok() {
            write_out(Some(&link), "{}").unwrap();
            assert_eq!(std::fs::read_to_string(&chapter).unwrap(), "text");
        }
        // A relative name and an absolute one for the same new file.
        let here = std::env::current_dir().unwrap();
        let rel = Path::new("deck-new-out.json");
        assert!(same_file(rel, &here.join("deck-new-out.json")));
        // Writing leaves no temporary file behind.
        write_out(Some(&new_abs), "{}").unwrap();
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().ends_with(".deck-tmp")).collect();
        assert!(left.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    use super::*;

    #[test]
    fn stdio_profiles_are_named_never_pathed() {
        for bad in ["../x", "..\\x", "C:\\Users\\x", "\\\\host\\share\\p", "x.json", ".hidden", "", "a/b", "a b"] {
            let e = load_stored_profile(bad).unwrap_err().to_string();
            assert!(e.contains("stored name only"), "{bad}: {e}");
        }
    }
}
