//! `deck`: the Prose Sound Deck command-line tool.

mod cmds;
mod deps;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use deck_core::analysis::Report;
use deck_core::config::BreakAt;
use deck_core::{catalogue, Config, Lexicon, QuoteStyle, Stream};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Parser)]
#[command(name = "deck", version, about = "Prose Sound Deck: measure the sound and shape of prose, and mix it.")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Serve JSON requests on standard input, one per line (ops: ping, analyze, transform, mix, apply, signals, rules, profiles, compare, keys).
    #[arg(long)]
    stdio: bool,
    /// --stdio: configuration file (TOML).
    #[arg(long, requires = "stdio")]
    config: Option<PathBuf>,
    #[command(flatten)]
    lex: LexArgs,
}

/// Where the pronunciation dictionary and the optional word lists come from.
#[derive(Args, Clone)]
pub struct LexArgs {
    /// Asset folder containing cmudict.dict (and optionally concreteness.txt).
    #[arg(long, env = "PROSEDECK_ASSETS", global = true)]
    assets: Option<PathBuf>,
    /// Concreteness lexicon (Brysbaert format). Defaults to <assets>/concreteness.txt if present.
    #[arg(long, global = true)]
    concreteness: Option<PathBuf>,
    /// Project pronunciation overrides (TOML).
    #[arg(long, global = true)]
    pronounce: Option<PathBuf>,
    /// Project names list (one per line).
    #[arg(long, global = true)]
    names: Option<PathBuf>,
    /// POS model built by deck-train. Defaults to <assets>/pos.bin, or the older
    /// <assets>/pos-ewt.bin, if present.
    #[arg(long, global = true)]
    pos_model: Option<PathBuf>,
}

impl LexArgs {
    pub fn load(&self) -> Result<Lexicon> {
        let assets = find_assets(self.assets.clone())?;
        // Lossy decoding: the classic cmudict-0.7b file is Latin-1, the cmusphinx .dict is UTF-8.
        let dict_path = assets.join("cmudict.dict");
        let dict_bytes = std::fs::read(&dict_path).with_context(|| format!("reading {}", dict_path.display()))?;
        let mut lex = Lexicon::from_cmudict(&String::from_utf8_lossy(&dict_bytes)).map_err(anyhow::Error::msg)?;
        match &self.concreteness {
            Some(p) => lex.load_concreteness(&read(p)?).map_err(anyhow::Error::msg)?,
            None => {
                let p = assets.join("concreteness.txt");
                if p.is_file() {
                    lex.load_concreteness(&read(&p)?).map_err(anyhow::Error::msg)?;
                }
            }
        }
        // The POS model is built locally by deck-train (it derives from share-alike treebanks and
        // is not distributed). Without it, the POS signals and transforms report unavailable.
        // An explicit --pos-model must load. Otherwise pos.bin, then the older pos-ewt.bin; only a
        // file that is genuinely absent is skipped, so an unreadable pos.bin is an error rather
        // than a silent switch to another model.
        let pos = match &self.pos_model {
            Some(p) => Some(p.clone()),
            None => {
                let mut found = None;
                for name in ["pos.bin", "pos-ewt.bin"] {
                    let p = assets.join(name);
                    // symlink_metadata: a link at pos.bin, even a broken one, is not "absent".
                    match std::fs::symlink_metadata(&p) {
                        Ok(_) => {
                            found = Some(p);
                            break;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(anyhow::anyhow!("reading POS model {}: {e}", p.display())),
                    }
                }
                found
            }
        };
        if let Some(pos) = pos {
            let bytes = std::fs::read(&pos).with_context(|| format!("reading POS model {}", pos.display()))?;
            lex.load_tagger(&bytes).map_err(|e| anyhow::anyhow!("POS model {}: {e}", pos.display()))?;
            // A model found by default must say what it was trained on: an older one may hold
            // non-commercial data. Naming it with --pos-model is the explicit choice to use it.
            if self.pos_model.is_none() && !lex.tagger().is_some_and(|t| t.has_note()) {
                anyhow::bail!(
                    "POS model {} does not record what it was trained on (it predates training notes); retrain it (scripts/fetch-assets.ps1 -Treebank), or use it anyway with --pos-model",
                    pos.display()
                );
            }
        }
        if let Some(p) = &self.pronounce {
            lex.load_overrides(&read(p)?).map_err(anyhow::Error::msg)?;
        }
        if let Some(p) = &self.names {
            lex.load_names(&read(p)?);
        }
        Ok(lex)
    }
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // parsed once per run
enum Cmd {
    /// Analyse a chapter and output signal waveforms.
    Analyze(AnalyzeArgs),
    /// List every signal with its meaning, unit and grain.
    Signals {
        /// Output JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Print the default configuration as TOML (a starting point for deck.toml).
    Config,
    /// Show how a text is split into sentences and tagged (narration or dialogue), for checking.
    Segments {
        /// Input file, or - for standard input.
        input: String,
        #[arg(long, value_enum)]
        quote_style: Option<QuoteArg>,
        /// Mark each word inside quotes with ⟨ ⟩ to show the dialogue stream.
        #[arg(long)]
        words: bool,
    },
    /// Show each word with its part-of-speech tag, one sentence per line (needs the POS model).
    Tags {
        /// Input file, or - for standard input.
        input: String,
        #[arg(long, value_enum)]
        quote_style: Option<QuoteArg>,
        /// One JSON object per sentence (its index, paragraph, scene and byte span) with its words:
        /// text, byte span, tag, and dialogue and number flags.
        #[arg(long)]
        json: bool,
    },
    /// Show each unit's dependency parse (experimental; needs a Python with spaCy). A unit is a
    /// sentence's narration or dialogue part, of at least 3 words.
    Parse {
        /// Input file, or - for standard input.
        input: String,
        /// A Python with spaCy and en_core_web_sm.
        #[arg(long)]
        deps_python: PathBuf,
        /// The dependency script (scripts/deps_spacy.py).
        #[arg(long)]
        deps_script: PathBuf,
        /// Accept a spaCy or model version other than the pinned one.
        #[arg(long)]
        deps_any_version: bool,
        /// One JSON object per unit: sentence, scene, dialogue flag, byte span, words, heads,
        /// labels, POS, and the depth, clause counts and root position the signals read.
        #[arg(long)]
        json: bool,
    },
    /// Apply the deterministic transforms (no model calls).
    Transform(cmds::TransformArgs),
    /// Build, list or show reference profiles.
    #[command(subcommand)]
    Profile(cmds::ProfileCmd),
    /// Compare a chapter against a profile.
    Compare(cmds::CompareArgs),
    /// Which signals move together in a profile's chapters (advisory).
    Correlate(cmds::CorrelateArgs),
    /// List what the opinionated transforms would change, and passages outside a profile's range.
    Suggest(cmds::SuggestArgs),
    /// Mix a chapter: transforms, then a one-shot model rewrite of the passages that need it.
    Mix(cmds::MixArgs),
    /// Apply accepted patches from a review-mode patch set to the chapter.
    Apply(cmds::ApplyArgs),
    /// Manage the model-reply cache.
    #[command(subcommand)]
    Cache(cmds::CacheCmd),
    /// Set up or check provider API keys.
    #[command(subcommand)]
    Keys(cmds::KeysCmd),
    /// List the models a provider offers, by company, with prices (dollars per million tokens).
    Models(cmds::ModelsArgs),
}

#[derive(Clone, Copy, ValueEnum, PartialEq)]
enum Format {
    Json,
    Csv,
    Table,
}

#[derive(Clone, Copy, ValueEnum)]
enum QuoteArg {
    Double,
    Single,
    Auto,
}

#[derive(Clone, Copy, ValueEnum)]
enum StreamArg {
    All,
    Narration,
    Dialogue,
}

#[derive(Clone, Copy, ValueEnum)]
enum BreakArg {
    Scene,
    Paragraph,
}

#[derive(Args)]
struct AnalyzeArgs {
    /// Input file (UTF-8 text or Markdown), or - for standard input.
    input: String,
    /// Configuration file (TOML). ./deck.toml is used automatically if present.
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long, value_enum)]
    quote_style: Option<QuoteArg>,
    /// Streams to compute (comma-separated).
    #[arg(long, value_enum, value_delimiter = ',')]
    stream: Option<Vec<StreamArg>>,
    /// Signal id prefixes to output (comma-separated), e.g. sound.,sentence.length
    #[arg(long, value_delimiter = ',')]
    signals: Option<Vec<String>>,
    #[arg(long)]
    window_words: Option<usize>,
    #[arg(long)]
    window_stride: Option<usize>,
    #[arg(long, value_enum)]
    window_break_at: Option<BreakArg>,
    #[arg(long)]
    passage_words: Option<usize>,
    #[arg(long)]
    page_window_words: Option<usize>,
    #[arg(long)]
    smooth: Option<usize>,
    #[arg(long)]
    contrast_window: Option<usize>,
    /// Syllables per window for the stress-rhythm signals (default 30).
    #[arg(long)]
    stress_window_syllables: Option<usize>,
    /// Experimental syntax signals (families 7 and 8): a Python with spaCy and en_core_web_sm.
    /// Runs --deps-script on the chapter's sentences; nothing is installed or downloaded.
    #[arg(long, requires = "deps_script")]
    deps_python: Option<PathBuf>,
    /// The dependency script for --deps-python (scripts/deps_spacy.py).
    #[arg(long, requires = "deps_python")]
    deps_script: Option<PathBuf>,
    /// Accept a spaCy or model version other than the pinned one.
    #[arg(long, requires = "deps_python")]
    deps_any_version: bool,
    /// Keep proper nouns in recurrence, syllable, echo and concreteness signals.
    #[arg(long)]
    include_names: bool,
    /// Keep stopwords in the sound-recurrence signals.
    #[arg(long)]
    keep_stopwords: bool,
    /// Let filtered-stream windows bridge excluded material.
    #[arg(long)]
    stream_bridge: bool,
    /// Output summaries only, without per-sample arrays.
    #[arg(long)]
    no_samples: bool,
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
    /// Write output to this file instead of standard output.
    #[arg(long, short)]
    out: Option<PathBuf>,
    /// Compact JSON (no indentation).
    #[arg(long)]
    compact: bool,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("deck: error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    if cli.stdio {
        if cli.cmd.is_some() {
            bail!("--stdio takes no subcommand");
        }
        return cmds::stdio(&cli.lex, cli.config.as_deref());
    }
    let Some(cmd) = cli.cmd else {
        use clap::CommandFactory;
        Cli::command().print_help()?;
        return Ok(());
    };
    match cmd {
        Cmd::Analyze(a) => analyze(a, &cli.lex),
        Cmd::Transform(a) => cmds::transform_cmd(a, &cli.lex),
        Cmd::Profile(c) => cmds::profile_cmd(c, &cli.lex),
        Cmd::Compare(a) => cmds::compare_cmd(a, &cli.lex),
        Cmd::Correlate(a) => cmds::correlate_cmd(a),
        Cmd::Suggest(a) => cmds::suggest_cmd(a, &cli.lex),
        Cmd::Mix(a) => cmds::mix_cmd(a, &cli.lex),
        Cmd::Apply(a) => cmds::apply_cmd(a, &cli.lex),
        Cmd::Cache(c) => cmds::cache_cmd(c),
        Cmd::Keys(c) => cmds::keys_cmd(c),
        Cmd::Models(a) => cmds::models_cmd(a),
        Cmd::Signals { json } => {
            if json {
                println!("{}", serde_json::to_string_pretty(catalogue::CATALOGUE)?);
            } else {
                for m in catalogue::CATALOGUE {
                    println!("{:<28} {:<24} {:<10} {}", m.id, m.family, m.grain.split(' ').next().unwrap_or(""), m.description);
                }
            }
            Ok(())
        }
        Cmd::Config => {
            print!("{}", toml::to_string_pretty(&Config::default())?);
            Ok(())
        }
        Cmd::Parse { input, deps_python, deps_script, deps_any_version, json } => {
            let src = read_input(&input)?;
            let parser = deps::SpacyParser { python: deps_python, script: deps_script, any_version: deps_any_version };
            let (units, name) = deck_core::analysis::parse_units(&src, QuoteStyle::Auto, &parser).map_err(anyhow::Error::msg)?;
            eprintln!("parser: {name}");
            let mut out = std::io::stdout().lock();
            for u in &units {
                if json {
                    writeln!(out, "{}", serde_json::to_string(u)?)?;
                } else if u.depth.is_none() {
                    writeln!(out, "[{}{}] no usable parse ({} words)", u.sentence, if u.dialogue { " dialogue" } else { "" }, u.words.len())?;
                } else {
                    let words: Vec<String> = (0..u.words.len())
                        .map(|k| {
                            let h = if u.head[k] < 0 { "root".to_string() } else { (u.head[k] + 1).to_string() };
                            format!("{}:{}/{}<-{}", k + 1, u.words[k], u.dep[k], h)
                        })
                        .collect();
                    writeln!(out, "[{}{}] {}", u.sentence, if u.dialogue { " dialogue" } else { "" }, words.join(" "))?;
                }
            }
            Ok(())
        }
        Cmd::Tags { input, quote_style, json } => {
            let lex = cli.lex.load()?;
            let tagger = lex.tagger().context("no POS model: build it with `cargo run --release -p deck-train` (see the README)")?;
            let src = read_input(&input)?;
            let doc = deck_core::text::parse(&src, quote_style.map(quote_arg).unwrap_or(QuoteStyle::Auto));
            let tags = tagger.tag_doc(&doc, &src);
            // Which model tagged this (its hash and training note), on stderr so stdout stays data.
            eprintln!("POS model {}: {}", lex.hashes.pos.as_deref().unwrap_or("?"), tagger.source());
            if json {
                // Written through a locked handle so a closed pipe (`| head`) is an error, not a panic.
                let mut out = std::io::stdout().lock();
                for (si, s) in doc.sentences.iter().enumerate() {
                    let words: Vec<serde_json::Value> = (s.words.0..s.words.1)
                        .map(|i| {
                            let w = &doc.words[i];
                            serde_json::json!({"text": w.text, "span": [w.span.0, w.span.1], "tag": deck_core::pos::TAGS[tags[i] as usize], "dialogue": w.dialogue, "number": w.is_number})
                        })
                        .collect();
                    writeln!(out, "{}", serde_json::json!({"index": si, "span": [s.span.0, s.span.1], "para": s.para, "scene": s.scene, "words": words}))?;
                }
                return Ok(());
            }
            for s in &doc.sentences {
                let line: Vec<String> = (s.words.0..s.words.1).map(|i| format!("{}/{}", doc.words[i].text, deck_core::pos::TAGS[tags[i] as usize])).collect();
                println!("{}", line.join(" "));
            }
            Ok(())
        }
        Cmd::Segments { input, quote_style, words } => {
            let src = read_input(&input)?;
            let style = quote_style.map(quote_arg).unwrap_or(QuoteStyle::Auto);
            let doc = deck_core::text::parse(&src, style);
            println!("quote style: {:?}  scenes: {}  paragraphs: {}  sentences: {}", doc.quote_style, doc.scenes, doc.paragraphs.len(), doc.sentences.len());
            let mut last_para = usize::MAX;
            for (i, s) in doc.sentences.iter().enumerate() {
                if s.para != last_para {
                    println!();
                    last_para = s.para;
                }
                let tag = if s.stream() == Stream::Dialogue { "DLG " } else { "narr" };
                let text = if words {
                    doc.words[s.words.0..s.words.1]
                        .iter()
                        .map(|w| if w.dialogue { format!("⟨{}⟩", w.text) } else { w.text.clone() })
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    doc.sentence_text(&src, i).replace('\n', " ")
                };
                println!("{i:>4} s{} p{:<3} {tag} {:>3}w  {text}", s.scene, s.para, s.len());
            }
            Ok(())
        }
    }
}

fn quote_arg(q: QuoteArg) -> QuoteStyle {
    match q {
        QuoteArg::Double => QuoteStyle::Double,
        QuoteArg::Single => QuoteStyle::Single,
        QuoteArg::Auto => QuoteStyle::Auto,
    }
}

pub fn read_input(input: &str) -> Result<String> {
    if input == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).context("reading standard input")?;
        Ok(s)
    } else {
        read(Path::new(input))
    }
}

fn find_assets(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        if p.join("cmudict.dict").is_file() {
            return Ok(p);
        }
        bail!("no cmudict.dict in {}", p.display());
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("assets"));
            candidates.push(dir.join("../../assets")); // target/{debug,release} inside the repo
        }
    }
    candidates.push(PathBuf::from("assets"));
    for c in &candidates {
        if c.join("cmudict.dict").is_file() {
            return Ok(c.clone());
        }
    }
    bail!(
        "could not find assets/cmudict.dict. Run scripts/fetch-assets.ps1, or pass --assets <dir> (or set PROSEDECK_ASSETS)"
    )
}

pub fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

fn build_config(a: &AnalyzeArgs) -> Result<Config> {
    let mut cfg = Config::default();
    let file = a.config.clone().or_else(|| Some(PathBuf::from("deck.toml")).filter(|p| p.is_file()));
    if let Some(f) = file {
        cfg = toml::from_str(&read(&f)?).with_context(|| format!("parsing {}", f.display()))?;
    }
    if let Some(q) = a.quote_style {
        cfg.quote_style = quote_arg(q);
    }
    if let Some(s) = &a.stream {
        cfg.streams = s
            .iter()
            .map(|x| match x {
                StreamArg::All => Stream::All,
                StreamArg::Narration => Stream::Narration,
                StreamArg::Dialogue => Stream::Dialogue,
            })
            .collect();
    }
    if let Some(s) = &a.signals {
        cfg.signals = s.clone();
    }
    macro_rules! set {
        ($f:ident) => {
            if let Some(v) = a.$f {
                cfg.$f = v;
            }
        };
    }
    set!(window_words);
    set!(window_stride);
    set!(passage_words);
    set!(page_window_words);
    set!(smooth);
    set!(contrast_window);
    set!(stress_window_syllables);
    if let Some(b) = a.window_break_at {
        cfg.window_break_at = match b {
            BreakArg::Scene => BreakAt::Scene,
            BreakArg::Paragraph => BreakAt::Paragraph,
        };
    }
    if a.include_names {
        cfg.exclude_names = false;
    }
    if a.keep_stopwords {
        cfg.exclude_stopwords = false;
    }
    if a.stream_bridge {
        cfg.stream_bridge = true;
    }
    if a.no_samples {
        cfg.include_samples = false;
    }
    cfg.validate().map_err(anyhow::Error::msg)?;
    Ok(cfg)
}

fn analyze(a: AnalyzeArgs, lexargs: &LexArgs) -> Result<()> {
    // The analysis never goes over the chapter or the configuration.
    {
        let cfg_file = cmds::config_path(a.config.as_deref());
        let inputs: Vec<&Path> = std::iter::once(Path::new(&a.input)).filter(|p| p.as_os_str() != "-").chain(cfg_file.as_deref()).collect();
        cmds::check_paths(&inputs, a.out.as_deref(), None, false)?;
    }
    let t0 = Instant::now();
    let cfg = build_config(&a)?;
    let lex = lexargs.load()?;
    let t_load = t0.elapsed();

    let src = read_input(&a.input)?;
    let t1 = Instant::now();
    let parser = match (&a.deps_python, &a.deps_script) {
        (Some(python), Some(script)) => Some(deps::SpacyParser { python: python.clone(), script: script.clone(), any_version: a.deps_any_version }),
        _ => None,
    };
    let report = deck_core::analyze_with(&src, &lex, &cfg, parser.as_ref().map(|p| p as &dyn deck_core::analysis::DepParser))
        .map_err(anyhow::Error::msg)?;
    let t_analyse = t1.elapsed();

    let text = match a.format {
        Format::Json => {
            if a.compact {
                serde_json::to_string(&report)?
            } else {
                serde_json::to_string_pretty(&report)?
            }
        }
        Format::Csv => to_csv(&report),
        Format::Table => to_table(&report),
    };
    match &a.out {
        Some(p) => cmds::write_out(Some(p), &text)?,
        None => {
            let mut out = std::io::stdout().lock();
            out.write_all(text.as_bytes())?;
            out.write_all(b"\n")?;
        }
    }
    eprintln!(
        "deck: {} words, {} sentences; assets {} ms, analysis {} ms",
        report.document.words,
        report.document.sentences,
        t_load.as_millis(),
        t_analyse.as_millis()
    );
    Ok(())
}

fn fmt(v: Option<f64>) -> String {
    v.map(|x| format!("{x}")).unwrap_or_default()
}

fn to_csv(r: &Report) -> String {
    let mut s = String::from("signal,stream,index,start,end,sentence_from,sentence_to,paragraph_from,paragraph_to,scene,value,smoothed,n\n");
    for (id, sig) in &r.signals {
        for (stream, series) in &sig.streams {
            for (i, x) in series.samples.iter().enumerate() {
                s.push_str(&format!(
                    "{id},{stream},{i},{},{},{},{},{},{},{},{},{},{}\n",
                    x.span[0],
                    x.span[1],
                    x.sentences[0],
                    x.sentences[1],
                    x.paragraphs[0],
                    x.paragraphs[1],
                    x.scene,
                    fmt(x.value),
                    fmt(series.smoothed.get(i).copied().flatten()),
                    x.n
                ));
            }
        }
    }
    s
}

fn to_table(r: &Report) -> String {
    let d = &r.document;
    let mut s = format!(
        "words {}  sentences {}  paragraphs {}  scenes {}  quote style {:?}  dialogue share {}\n",
        d.words,
        d.sentences,
        d.paragraphs,
        d.scenes,
        d.quote_style,
        fmt(d.dialogue_word_frac)
    );
    s.push_str(&format!("pronunciation sources: {:?}\n", d.coverage));
    if !d.guessed_words.is_empty() {
        let g: Vec<String> = d.guessed_words.iter().take(15).map(|(w, n)| format!("{w}×{n}")).collect();
        s.push_str(&format!("guessed pronunciations: {}\n", g.join(", ")));
    }
    if !d.names.is_empty() {
        s.push_str(&format!("names masked: {}\n", d.names.join(", ")));
    }
    s.push_str(&format!("\n{:<28} {:<10} {:>7} {:>5} {:>9} {:>9} {:>9} {:>9}\n", "signal", "stream", "samples", "null", "median", "p10", "p90", "mean"));
    for (id, sig) in &r.signals {
        if let Some(u) = sig.unavailable {
            s.push_str(&format!("{id:<28} {u}\n"));
            continue;
        }
        for (stream, series) in &sig.streams {
            let m = &series.summary;
            let f = |v: Option<f64>| v.map(|x| format!("{x:.3}")).unwrap_or_else(|| "-".into());
            s.push_str(&format!(
                "{id:<28} {stream:<10} {:>7} {:>5} {:>9} {:>9} {:>9} {:>9}\n",
                m.samples,
                m.nulls,
                f(m.median),
                f(m.p10),
                f(m.p90),
                f(m.mean)
            ));
        }
    }
    s
}
