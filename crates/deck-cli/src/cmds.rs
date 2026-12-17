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
pub fn load_config(path: Option<&Path>) -> Result<Config> {
    let file = path.map(Path::to_path_buf).or_else(|| Some(PathBuf::from("deck.toml")).filter(|p| p.is_file()));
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

fn write_out(path: Option<&Path>, text: &str) -> Result<()> {
    match path {
        Some(p) => {
            // Write beside the target and rename, so an interrupted run never leaves a
            // half-written file (the output may be the input file itself).
            let tmp = p.with_file_name(format!(".{}.deck-tmp", p.file_name().and_then(|n| n.to_str()).unwrap_or("out")));
            std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
            std::fs::rename(&tmp, p).with_context(|| format!("replacing {}", p.display()))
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
fn load_profile(name: &str) -> Result<Profile> {
    let p = Path::new(name);
    let path = if p.extension().is_some_and(|e| e == "json") || p.components().count() > 1 { p.to_path_buf() } else { profiles_dir()?.join(format!("{name}.json")) };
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
        std::fs::write(r, pretty(&out)?).with_context(|| format!("writing {}", r.display()))?;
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
            std::fs::write(&path, pretty(&p)?).with_context(|| format!("writing {}", path.display()))?;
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
    /// Run mode. P1 has oneshot; review mode arrives in P3.
    #[arg(long, value_enum, default_value = "oneshot")]
    mode: MixMode,
    /// Plan and estimate the cost only: no model calls.
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    max_calls: Option<usize>,
    /// Stop before spending more than this (needs prices in the preset or --price-in/--price-out).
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
    /// Write the mixed text here instead of standard output.
    #[arg(long, short)]
    out: Option<PathBuf>,
    /// Write the mix report (JSON) here.
    #[arg(long)]
    report: Option<PathBuf>,
    #[arg(long)]
    config: Option<PathBuf>,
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
    if a.price_in.is_some() {
        p.provider.price_in_per_mtok = a.price_in;
    }
    if a.price_out.is_some() {
        p.provider.price_out_per_mtok = a.price_out;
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
    let cfg = load_config(a.config.as_deref())?;
    let preset = build_preset(&a)?;
    let lex = lexargs.load()?;
    let src = read_input(&a.input)?;
    let profiles = load_profiles(&preset, false)?;
    let out = deck_mix::oneshot(&src, &lex, &cfg, &preset, &deck_mix::RunOptions { dry_run: a.dry_run, profiles }).map_err(anyhow::Error::msg)?;
    if !a.dry_run {
        write_out(a.out.as_deref(), &out.text)?;
    }
    if let Some(r) = &a.report {
        std::fs::write(r, pretty(&out.report)?).with_context(|| format!("writing {}", r.display()))?;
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
            let mode = match v.get("mode") {
                None | Some(Value::Null) => "oneshot",
                Some(Value::String(m)) => m.as_str(),
                Some(_) => return Err("\"mode\" must be a string".into()),
            };
            if mode != "oneshot" {
                return Err(format!("mode '{mode}' is not available yet (P1 offers oneshot)"));
            }
            let preset = Preset::from_json(&v.get("preset").cloned().unwrap_or(json!({})).to_string())?;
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
            let profiles = load_profiles(&preset, true).map_err(|e| e.to_string())?;
            let out = deck_mix::oneshot(text()?, lex, &cfg, &preset, &deck_mix::RunOptions { dry_run, profiles })?;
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
        other => Err(format!("unknown op '{other}' (ping, analyze, transform, mix, signals, rules, profiles, compare, keys)")),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_profiles_are_named_never_pathed() {
        for bad in ["../x", "..\\x", "C:\\Users\\x", "\\\\host\\share\\p", "x.json", ".hidden", "", "a/b", "a b"] {
            let e = load_stored_profile(bad).unwrap_err().to_string();
            assert!(e.contains("stored name only"), "{bad}: {e}");
        }
    }
}
