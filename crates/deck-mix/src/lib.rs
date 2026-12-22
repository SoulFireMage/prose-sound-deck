//! Prose Sound Deck mixing: provider clients and the one-shot run (spec §8.5).
//!
//! All deterministic work (transforms, planning, prompts, parsing, the score gate) is in
//! `deck_core::mix`. This crate only adds the network calls, the reply cache and run control.

pub mod models;
pub mod provider;

use deck_core::mix::{self, review, CallLog, IslandFate, MixReport, Plan, Rewrite};
use deck_core::preset::Preset;
use deck_core::{Config, Lexicon};
use provider::{Billed, Provider};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Plan and estimate only: no calls.
    pub dry_run: bool,
    /// The profiles the preset's profile targets name, by name (loaded by the caller).
    pub profiles: BTreeMap<String, deck_core::profile::Profile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MixOutput {
    pub text: String,
    pub report: MixReport,
}

fn fate(plan: &Plan, island: usize, fate: &str, reason: String) -> IslandFate {
    let isl = &plan.islands[island];
    IslandFate {
        island,
        paras: isl.paras,
        words: isl.words,
        fate: fate.into(),
        reasons: vec![reason],
        warnings: Vec::new(),
        moves: BTreeMap::new(),
        words_after: None,
        span: None,
    }
}

/// Spending guard for one run. Every network call is checked against a worst-case reservation
/// before it is sent, and charged afterwards with what it actually cost (or the reservation, when
/// that is unknown).
struct Budget {
    max_calls: usize,
    max_cost: Option<f64>,
    calls: usize,
    spent: f64,
}

impl Budget {
    /// None if the call may go ahead, or the reason it may not.
    fn check(&self, reservation: Option<f64>) -> Option<String> {
        if self.max_calls > 0 && self.calls >= self.max_calls {
            return Some(format!("max_calls ({}) reached", self.max_calls));
        }
        if let Some(cap) = self.max_cost {
            // A cap of nothing means no calls at all, whatever the prices say (a zero price may
            // be wrong); replies already in the cache are still served.
            if cap <= 0.0 {
                return Some("max_cost is 0: only replies already in the cache are used".into());
            }
            match reservation {
                None => return Some("max_cost is set but the cost of a call cannot be worked out".into()),
                // Prices of 0 make every call look free: the cap could not stop anything.
                Some(r) if r <= 0.0 => return Some("max_cost is set but the prices are 0, so the cap cannot limit anything: set the real prices, or no cap".into()),
                Some(r) if self.spent + r > cap => {
                    return Some(format!("max_cost ({cap}) could be exceeded: {:.4} spent, this call could cost up to {r:.4}", self.spent))
                }
                _ => {}
            }
        }
        None
    }
}

/// The output-token limit sent with a call: the preset's, or the estimate with headroom (plus
/// room for thinking on Anthropic models, where thinking counts as output).
fn max_tokens_for(plan: &Plan, est_out: usize) -> usize {
    let p = &plan.preset.provider;
    if p.max_tokens > 0 {
        return p.max_tokens;
    }
    // Room for reasoning: thinking models (Anthropic's, and many on OpenRouter) spend output
    // tokens before the reply, and a reply cut off at the limit is billed but unusable.
    let extra = if p.name == deck_core::preset::ProviderKind::Replay { 512 } else { 6144 };
    est_out * 2 + extra
}

/// One call, checked against the budget first and charged after. Ok with the reply text, or
/// Err with why nothing usable came back (not sent, or failed).
#[allow(clippy::too_many_arguments)]
fn call(
    plan: &Plan,
    provider: &mut dyn Provider,
    key: &str,
    system: &str,
    user: &str,
    est_in: usize,
    est_out: usize,
    batch: usize,
    round_no: u8,
    budget: &mut Budget,
    calls: &mut Vec<CallLog>,
    stopped: &mut Option<String>,
) -> Result<(String, usize), (bool, String)> {
    let max_tokens = max_tokens_for(plan, est_out);
    // A reply already in the cache is free: served whatever the budget says.
    if let Some(c) = provider.peek(key, system, user, max_tokens) {
        calls.push(CallLog { batch, round: round_no, ok: true, cached: true, billed: false, in_tokens: c.in_tokens, out_tokens: c.out_tokens, cost: None, error: None, reply_problems: BTreeMap::new() });
        return Ok((c.text, calls.len() - 1));
    }
    // Worst case: the input estimate with a margin (never less than one token per two bytes,
    // more than tokenisers use even on dense punctuation or non-English text), and every
    // output token allowed.
    let reserve_in = ((est_in as f64 * 1.3) as usize + 64).max((system.len() + user.len()) / 2 + 64);
    let reservation = plan.price_exact(reserve_in, max_tokens);
    if stopped.is_none() {
        *stopped = budget.check(reservation);
    }
    if let Some(why) = stopped.clone() {
        return Err((false, why));
    }
    match provider.complete(key, system, user, max_tokens) {
        Err(e) => {
            let (cost, in_t, out_t) = match e.billed {
                Billed::No => (None, 0, 0),
                Billed::Unknown => (reservation, 0, 0),
                Billed::Usage { in_tokens, out_tokens, cost } => (cost.or_else(|| plan.price_exact(in_tokens, out_tokens)), in_tokens, out_tokens),
            };
            if e.billed != Billed::No {
                budget.calls += 1;
                budget.spent += cost.unwrap_or(0.0);
            }
            calls.push(CallLog {
                batch,
                round: round_no,
                ok: false,
                cached: false,
                billed: e.billed != Billed::No,
                in_tokens: in_t,
                out_tokens: out_t,
                cost,
                error: Some(e.message.clone()),
                reply_problems: BTreeMap::new(),
            });
            if e.fatal {
                *stopped = Some(format!("stopped after a fatal error: {}", e.message));
            }
            Err((true, format!("call failed: {}", e.message)))
        }
        Ok(c) => {
            let cost = if c.cached {
                None
            } else {
                budget.calls += 1;
                let cost = c.cost.or_else(|| if c.usage_known { plan.price_exact(c.in_tokens, c.out_tokens) } else { reservation });
                budget.spent += cost.unwrap_or(0.0);
                cost
            };
            calls.push(CallLog {
                batch,
                round: round_no,
                ok: true,
                cached: c.cached,
                billed: !c.cached,
                in_tokens: c.in_tokens,
                out_tokens: c.out_tokens,
                cost,
                error: None,
                reply_problems: BTreeMap::new(),
            });
            Ok((c.text, calls.len() - 1))
        }
    }
}

/// Split one batch reply into rewrites by island. Islands whose paragraphs came back malformed
/// get a fate instead; the problems are recorded on the call.
fn split_reply(plan: &Plan, b: &mix::Batch, prompt: &mix::Prompt, reply: &str, log: &mut CallLog) -> (BTreeMap<usize, Rewrite>, Vec<IslandFate>, BTreeMap<usize, String>) {
    let (found, problems) = mix::parse_reply(reply, &prompt.ids);
    log.reply_problems = problems.clone();
    let mut out = BTreeMap::new();
    let mut fates = Vec::new();
    // A problem that cannot be tied to one paragraph spoils the whole batch.
    let batch_problem = problems.get(&mix::BATCH_PROBLEM).cloned();
    for &i in &b.islands {
        if let Some(bp) = &batch_problem {
            fates.push(fate(plan, i, "reverted", format!("malformed reply ({bp})")));
            continue;
        }
        let isl = &plan.islands[i];
        let ids: Vec<usize> = (isl.paras[0]..=isl.paras[1]).map(|p| p + 1).collect();
        let bad: Vec<String> = ids.iter().filter_map(|id| problems.get(id).map(|p| format!("¶{id}: {p}"))).collect();
        if !bad.is_empty() {
            fates.push(fate(plan, i, "reverted", format!("malformed reply ({})", bad.join("; "))));
            continue;
        }
        out.insert(i, ids.iter().map(|id| (id - 1, found[id].clone())).collect());
    }
    let good = if batch_problem.is_none() { found } else { BTreeMap::new() };
    (out, fates, good)
}

/// One round of calls. Returns candidate rewrites by island, plus fates for islands that could
/// not be sent or whose reply was malformed.
#[allow(clippy::too_many_arguments)]
fn round(
    plan: &Plan,
    provider: &mut dyn Provider,
    batches: &[mix::Batch],
    reasons: &BTreeMap<usize, Vec<String>>,
    round_no: u8,
    budget: &mut Budget,
    calls: &mut Vec<CallLog>,
    stopped: &mut Option<String>,
) -> (BTreeMap<usize, Rewrite>, Vec<IslandFate>) {
    let mut candidates = BTreeMap::new();
    let mut fates = Vec::new();
    // Rewritten paragraph text by 1-based id, for full-scope context chaining.
    let mut rewritten: BTreeMap<usize, String> = BTreeMap::new();
    for b in batches {
        let prompt = plan.render_batch(b, &rewritten, reasons);
        let key = if round_no == 1 { b.id.to_string() } else { format!("repair:{}", b.id) };
        match call(plan, provider, &key, &prompt.system, &prompt.user, prompt.est_in_tokens, prompt.est_out_tokens, b.id, round_no, budget, calls, stopped) {
            Err((attempted, why)) => {
                for &i in &b.islands {
                    fates.push(fate(plan, i, if attempted { "failed" } else { "not_sent" }, why.clone()));
                }
            }
            Ok((reply, li)) => {
                let (found, mut f, good) = split_reply(plan, b, &prompt, &reply, &mut calls[li]);
                rewritten.extend(good);
                candidates.extend(found);
                fates.append(&mut f);
            }
        }
    }
    (candidates, fates)
}

/// Ask the judge about one passage. None when the call could not be made or its reply was not a
/// verdict (the reason is pushed to `warnings`).
#[allow(clippy::too_many_arguments)]
fn judge_one(
    plan: &Plan,
    provider: &mut dyn Provider,
    patch: &review::Patch,
    budget: &mut Budget,
    calls: &mut Vec<CallLog>,
    stopped: &mut Option<String>,
    warnings: &mut Vec<String>,
) -> Option<review::Verdict> {
    let (system, user) = review::judge_prompt(patch);
    let est_in = mix::est_tokens(&system) + mix::est_tokens(&user);
    // Once the run has stopped, only cached verdicts come back; the stop is reported once.
    // A verdict is short; room for a few issues.
    match call(plan, provider, &format!("judge:{}", patch.id), &system, &user, est_in, 200, patch.island, 3, budget, calls, stopped) {
        Err((attempted, why)) => {
            // A call never sent means the run has stopped: that is reported once, at the end.
            if attempted {
                warnings.push(format!("judge for {}: {why}", patch.id));
            }
            None
        }
        Ok((reply, _)) => match review::parse_verdict(&reply) {
            Ok(v) => Some(v),
            Err(e) => {
                warnings.push(format!("judge for {}: {e}", patch.id));
                None
            }
        },
    }
}

/// Run one-shot mode: transforms, then about one call per chunk, the score gate, an optional
/// repair round, and the report. The output never scores worse on the objective than the
/// transformed text.
pub fn oneshot(src: &str, lex: &Lexicon, cfg: &Config, preset: &Preset, opts: &RunOptions) -> Result<MixOutput, String> {
    oneshot_with(src, lex, cfg, preset, opts, None)
}

/// As [`oneshot`], with an explicit provider (tests and embedding hosts).
pub fn oneshot_with(
    src: &str,
    lex: &Lexicon,
    cfg: &Config,
    preset: &Preset,
    opts: &RunOptions,
    provider: Option<&mut dyn Provider>,
) -> Result<MixOutput, String> {
    let mut preset = preset.clone().with_defaults();
    preset.mix.mode = deck_core::preset::Mode::Oneshot;
    let preset = &preset;
    let plan = mix::plan_with(src, lex, cfg, preset, &opts.profiles)?;
    if opts.dry_run || plan.batches.is_empty() {
        // A dry run lists every island it would send.
        let planned = if opts.dry_run {
            plan.batches.iter().flat_map(|b| b.islands.iter()).map(|&i| fate(&plan, i, "planned", plan.islands[i].notes.join("; "))).collect()
        } else {
            Vec::new()
        };
        let mut report = plan.report(lex, &BTreeMap::new(), planned, Vec::new(), opts.dry_run);
        if opts.dry_run && preset.provider.name != deck_core::preset::ProviderKind::Replay {
            report.warnings.push("the estimate leaves out reasoning (thinking) tokens, which are billed as output; the run reserves room for them against max_cost".into());
        }
        return Ok(MixOutput { text: plan.post.clone(), report });
    }
    let mut owned;
    let provider: &mut dyn Provider = match provider {
        Some(p) => p,
        None => {
            owned = provider::make(&preset.provider, preset.mix.max_cost.is_some())?;
            owned.as_mut()
        }
    };
    let mut budget = Budget { max_calls: preset.mix.max_calls, max_cost: preset.mix.max_cost, calls: 0, spent: 0.0 };
    let mut calls = Vec::new();
    let mut stopped = None;
    let no_reasons = BTreeMap::new();
    let (cands, mut early) = round(&plan, provider, &plan.batches, &no_reasons, 1, &mut budget, &mut calls, &mut stopped);
    // Every usable candidate so far, for the judge's re-check.
    let mut pool = cands.clone();
    // Islands whose pool entry is a repair that passed.
    let mut repaired: BTreeSet<usize> = BTreeSet::new();
    let (mut accepted, mut fates) = plan.gate(lex, &BTreeMap::new(), &cands);
    fates.append(&mut early);

    // Even after a stop: repairs already in the cache are free (call() sends nothing new).
    if preset.mix.repair == 1 {
        // Only islands with a target the kept rewrites have not met yet. (The repair prompt reuses
        // the plan's brief, with the reasons the first attempt was rejected.)
        let met_now = plan.targets_met_with(lex, &accepted);
        let reverted: Vec<usize> =
            fates.iter().filter(|f| f.fate == "reverted" && plan.islands[f.island].targets.iter().any(|&t| !met_now[t])).map(|f| f.island).collect();
        if !reverted.is_empty() {
            let reasons: BTreeMap<usize, Vec<String>> = fates.iter().filter(|f| f.fate == "reverted").map(|f| (f.island, f.reasons.clone())).collect();
            let batches = plan.repair_batches(&reverted);
            let (cands2, early2) = round(&plan, provider, &batches, &reasons, 2, &mut budget, &mut calls, &mut stopped);
            let (acc2, fates2) = plan.gate(lex, &accepted, &cands2);
            // A repair replaces the first attempt in the pool only if it passes on its own (kept,
            // or reverted only alongside the others, so a later judge refusal can free it).
            for (ii, rw) in &cands2 {
                let alone = fates2.iter().any(|f| f.island == *ii && f.fate == "kept") || plan.gate(lex, &BTreeMap::new(), &[(*ii, rw.clone())].into()).0.contains_key(ii);
                if alone {
                    pool.insert(*ii, rw.clone());
                    repaired.insert(*ii);
                }
            }
            accepted = acc2;
            for f2 in fates2.into_iter().chain(early2) {
                if let Some(f) = fates.iter_mut().find(|f| f.island == f2.island) {
                    if f2.fate == "kept" {
                        f.fate = "repaired".into();
                        // The first attempt's reasons no longer apply.
                        f.reasons = Vec::new();
                        f.moves = f2.moves;
                        f.words_after = f2.words_after;
                        f.warnings = f2.warnings;
                    } else {
                        f.reasons.extend(f2.reasons.into_iter().map(|r| format!("repair: {r}")));
                    }
                }
            }
            // A repaired island may have pushed earlier keeps out in the combined check.
            for f in fates.iter_mut() {
                if (f.fate == "kept" || f.fate == "repaired") && !accepted.contains_key(&f.island) {
                    f.fate = "reverted".into();
                    f.reasons.push("reverted in the combined check after repair".into());
                }
            }
        }
    }
    // Optional judge: each kept island is read for changes of meaning. Those it refuses are
    // dropped and the remaining candidates gated again (an island reverted only alongside a
    // refused one may now pass, and is judged in turn).
    let mut judge_warnings = Vec::new();
    let mut judge_note = None;
    if preset.mix.judge_on() {
        let mut judged: BTreeMap<usize, Option<String>> = BTreeMap::new(); // island -> refusal
        let mut unread: BTreeSet<usize> = BTreeSet::new();
        loop {
            let mut refused_now = false;
            for (&ii, rw) in &accepted {
                if judged.contains_key(&ii) {
                    continue;
                }
                let patch = plan.island_patch(ii, rw);
                let refusal = match judge_one(&plan, provider, &patch, &mut budget, &mut calls, &mut stopped, &mut judge_warnings) {
                    Some(v) if !v.keeps_meaning => {
                        let why: Vec<String> = v.issues.iter().map(|i| format!("{}: {}", i.kind, i.note)).collect();
                        Some(if why.is_empty() { "the judge found a change of meaning".into() } else { format!("judge: {}", why.join("; ")) })
                    }
                    Some(_) => None,
                    // No verdict (the call failed or was refused by the caps): kept, with a warning;
                    // the hard checks and the gate still apply.
                    None => {
                        unread.insert(ii);
                        None
                    }
                };
                refused_now |= refusal.is_some();
                judged.insert(ii, refusal);
            }
            if !refused_now {
                let kept_read = accepted.keys().filter(|i| !unread.contains(i)).count();
                let refused = judged.values().filter(|r| r.is_some()).count();
                let not_read = accepted.keys().filter(|i| unread.contains(i)).count();
                judge_note = Some(format!(
                    "on: {kept_read} kept island(s) read and passed, {refused} refused{}",
                    if not_read > 0 { format!(", {not_read} kept without a verdict (the judge call failed, was not sent, or its reply was unreadable)") } else { String::new() }
                ));
                break;
            }
            let remaining: BTreeMap<usize, Rewrite> = pool.iter().filter(|(ii, _)| !matches!(judged.get(ii), Some(Some(_)))).map(|(k, v)| (*k, v.clone())).collect();
            let (acc, refates) = plan.gate(lex, &BTreeMap::new(), &remaining);
            accepted = acc;
            for f in fates.iter_mut() {
                if let Some(Some(why)) = judged.get(&f.island) {
                    if f.fate != "reverted" || !f.reasons.contains(why) {
                        f.fate = "reverted".into();
                        f.reasons.push(why.clone());
                    }
                } else if let Some(r) = refates.iter().find(|r| r.island == f.island) {
                    f.fate = if r.fate == "kept" && repaired.contains(&f.island) { "repaired".into() } else { r.fate.clone() };
                    f.reasons = r.reasons.clone();
                    f.moves = r.moves.clone();
                    f.warnings = r.warnings.clone();
                    f.words_after = r.words_after;
                }
            }
        }
    }
    let (text, _) = plan.assemble(&accepted);
    let mut report = plan.report(lex, &accepted, fates, calls, false);
    if let Some(n) = judge_note {
        report.judge = n;
    }
    report.warnings.extend(judge_warnings);
    if let Some(cap) = preset.mix.max_cost {
        if budget.spent > cap {
            report.warnings.push(format!("the run cost {:.6}, over max_cost {cap}: a call cost more than was reserved for it", budget.spent));
        }
    }
    if let Some(s) = stopped {
        report.warnings.push(s);
    }
    Ok(MixOutput { text, report })
}

/// What a review run returns: the patch set to choose from, and what the calls cost.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewOutput {
    pub patches: review::PatchSet,
    pub calls: Vec<CallLog>,
    pub estimate: mix::Usage,
    pub actual: mix::Usage,
    pub dry_run: bool,
}

/// Run review mode: for every batch, `candidates` calls, each asking for a different approach;
/// every candidate scored alone; the best `judge_top` per island read by the judge (if on).
/// Nothing is applied: the patch set goes to a person (or `deck apply`).
pub fn review(src: &str, lex: &Lexicon, cfg: &Config, preset: &Preset, opts: &RunOptions) -> Result<ReviewOutput, String> {
    review_with(src, lex, cfg, preset, opts, None)
}

/// As [`review`], with an explicit provider.
pub fn review_with(
    src: &str,
    lex: &Lexicon,
    cfg: &Config,
    preset: &Preset,
    opts: &RunOptions,
    provider: Option<&mut dyn Provider>,
) -> Result<ReviewOutput, String> {
    let mut preset = preset.clone().with_defaults();
    preset.mix.mode = deck_core::preset::Mode::Review;
    let preset = &preset;
    let plan = mix::plan_with(src, lex, cfg, preset, &opts.profiles)?;
    let estimate = plan.estimate();
    if opts.dry_run || plan.batches.is_empty() {
        let mut warnings = Vec::new();
        if opts.dry_run && preset.provider.name != deck_core::preset::ProviderKind::Replay {
            warnings.push("the estimate leaves out reasoning (thinking) tokens, which are billed as output; the run reserves room for them against max_cost".to_string());
        }
        return Ok(ReviewOutput { patches: plan.patch_set(&opts.profiles, Vec::new(), Vec::new(), warnings), calls: Vec::new(), estimate, actual: plan.actual_usage(&[]), dry_run: opts.dry_run });
    }
    let mut owned;
    let provider: &mut dyn Provider = match provider {
        Some(p) => p,
        None => {
            owned = provider::make(&preset.provider, preset.mix.max_cost.is_some())?;
            owned.as_mut()
        }
    };
    let m = &preset.mix;
    let mut budget = Budget { max_calls: m.max_calls, max_cost: m.max_cost, calls: 0, spent: 0.0 };
    let mut calls = Vec::new();
    let mut stopped = None;
    let mut warnings = Vec::new();
    // Candidates by island: (approach index, rewrite).
    let mut cands: BTreeMap<usize, Vec<(usize, Rewrite)>> = BTreeMap::new();
    // Candidates that never reached the gate: not sent, failed or malformed.
    let mut early_rejects: Vec<review::Rejected> = Vec::new();
    for b in &plan.batches {
        for k in 0..m.candidates {
            let prompt = plan.render_candidate(b, k);
            let approach = review::APPROACHES[k].0.to_string();
            match call(&plan, provider, &format!("review:{}:{k}", b.id), &prompt.system, &prompt.user, prompt.est_in_tokens, prompt.est_out_tokens, b.id, 1, &mut budget, &mut calls, &mut stopped) {
                Err((attempted, why)) => {
                    for &ii in &b.islands {
                        let what = if attempted { "failed" } else { "not sent" };
                        early_rejects.push(review::Rejected { island: ii + 1, approach: approach.clone(), reasons: vec![format!("{what}: {why}")] });
                    }
                }
                Ok((reply, li)) => {
                    let (found, fates, _) = split_reply(&plan, b, &prompt, &reply, &mut calls[li]);
                    for f in fates {
                        early_rejects.push(review::Rejected { island: f.island + 1, approach: approach.clone(), reasons: f.reasons });
                    }
                    for (ii, rw) in found {
                        cands.entry(ii).or_default().push((k, rw));
                    }
                }
            }
        }
    }
    let mut patches = Vec::new();
    let mut rejected = early_rejects;
    for (ii, cs) in &cands {
        let (mut ps, mut rj) = plan.patches_for(lex, *ii, cs);
        if m.judge_on() {
            for p in ps.iter_mut().take(m.judge_top) {
                p.judge = judge_one(&plan, provider, p, &mut budget, &mut calls, &mut stopped, &mut warnings);
            }
        }
        patches.append(&mut ps);
        rejected.append(&mut rj);
    }
    for ii in plan.batches.iter().flat_map(|b| b.islands.iter()) {
        if !patches.iter().any(|p: &review::Patch| p.island == ii + 1) {
            let why = if cands.contains_key(ii) { "no candidate passed the checks" } else { "no candidate came back (see rejected)" };
            warnings.push(format!("island {}: {why}", ii + 1));
        }
    }
    if let Some(cap) = m.max_cost {
        if budget.spent > cap {
            warnings.push(format!("the run cost {:.6}, over max_cost {cap}: a call cost more than was reserved for it", budget.spent));
        }
    }
    if let Some(s) = stopped {
        warnings.push(s);
    }
    let actual = plan.actual_usage(&calls);
    Ok(ReviewOutput { patches: plan.patch_set(&opts.profiles, patches, rejected, warnings), calls, estimate, actual, dry_run: false })
}

#[cfg(test)]
mod tests;
