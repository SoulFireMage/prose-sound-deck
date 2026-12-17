//! Prose Sound Deck mixing: provider clients and the one-shot run (spec §8.5).
//!
//! All deterministic work (transforms, planning, prompts, parsing, the score gate) is in
//! `deck_core::mix`. This crate only adds the network calls, the reply cache and run control.

pub mod provider;

use deck_core::mix::{self, CallLog, IslandFate, MixReport, Plan, Rewrite};
use deck_core::preset::Preset;
use deck_core::{Config, Lexicon};
use provider::{Billed, Provider};
use serde::Serialize;
use std::collections::BTreeMap;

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
            match reservation {
                None => return Some("max_cost is set but the cost of a call cannot be worked out".into()),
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
        let max_tokens = max_tokens_for(plan, prompt.est_out_tokens);
        // Worst case: the input estimate with a margin, and every output token allowed.
        // Input: the estimate with a margin, and never less than one token per three bytes
        // (tokenisers rarely do worse than that on prose).
        let reserve_in = ((prompt.est_in_tokens as f64 * 1.3) as usize + 64).max((prompt.system.len() + prompt.user.len()) / 3 + 64);
        let reservation = plan.price_exact(reserve_in, max_tokens);
        if stopped.is_none() {
            *stopped = budget.check(reservation);
        }
        if let Some(why) = stopped.clone() {
            for &i in &b.islands {
                fates.push(fate(plan, i, "not_sent", why.clone()));
            }
            continue;
        }
        let key = if round_no == 1 { b.id.to_string() } else { format!("repair:{}", b.id) };
        match provider.complete(&key, &prompt.system, &prompt.user, max_tokens) {
            Err(e) => {
                let (cost, in_t, out_t) = match e.billed {
                    Billed::No => (None, 0, 0),
                    Billed::Unknown => (reservation, 0, 0),
                    Billed::Usage { in_tokens, out_tokens } => (plan.price_exact(in_tokens, out_tokens), in_tokens, out_tokens),
                };
                if e.billed != Billed::No {
                    budget.calls += 1;
                    budget.spent += cost.unwrap_or(0.0);
                }
                calls.push(CallLog {
                    batch: b.id,
                    round: round_no,
                    ok: false,
                    cached: false,
                    in_tokens: in_t,
                    out_tokens: out_t,
                    cost,
                    error: Some(e.message.clone()),
                    reply_problems: BTreeMap::new(),
                });
                for &i in &b.islands {
                    fates.push(fate(plan, i, "not_sent", format!("call failed: {}", e.message)));
                }
                if e.fatal {
                    *stopped = Some(format!("stopped after a fatal error: {}", e.message));
                }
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
                let (found, problems) = mix::parse_reply(&c.text, &prompt.ids);
                calls.push(CallLog {
                    batch: b.id,
                    round: round_no,
                    ok: true,
                    cached: c.cached,
                    in_tokens: c.in_tokens,
                    out_tokens: c.out_tokens,
                    cost,
                    error: None,
                    reply_problems: problems.clone(),
                });
                // A problem that cannot be tied to one paragraph spoils the whole batch.
                let batch_problem = problems.get(&mix::BATCH_PROBLEM).cloned();
                if batch_problem.is_none() {
                    for (id, t) in &found {
                        rewritten.insert(*id, t.clone());
                    }
                }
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
                    let rw: Rewrite = ids.iter().map(|id| (id - 1, found[id].clone())).collect();
                    candidates.insert(i, rw);
                }
            }
        }
    }
    (candidates, fates)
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
    let preset = &preset.clone().with_defaults();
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
            owned = provider::make(&preset.provider)?;
            owned.as_mut()
        }
    };
    let mut budget = Budget { max_calls: preset.mix.max_calls, max_cost: preset.mix.max_cost, calls: 0, spent: 0.0 };
    let mut calls = Vec::new();
    let mut stopped = None;
    let no_reasons = BTreeMap::new();
    let (cands, mut early) = round(&plan, provider, &plan.batches, &no_reasons, 1, &mut budget, &mut calls, &mut stopped);
    let (mut accepted, mut fates) = plan.gate(lex, &BTreeMap::new(), &cands);
    fates.append(&mut early);

    if preset.mix.repair == 1 && stopped.is_none() {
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
            accepted = acc2;
            for f2 in fates2.into_iter().chain(early2) {
                if let Some(f) = fates.iter_mut().find(|f| f.island == f2.island) {
                    if f2.fate == "kept" {
                        f.fate = "repaired".into();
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
    let (text, _) = plan.assemble(&accepted);
    let mut report = plan.report(lex, &accepted, fates, calls, false);
    if let Some(s) = stopped {
        report.warnings.push(s);
    }
    Ok(MixOutput { text, report })
}

#[cfg(test)]
mod tests;
