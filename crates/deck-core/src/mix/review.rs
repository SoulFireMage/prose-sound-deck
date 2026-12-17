//! Review mode (spec §8.6): several candidate rewrites per island, each scored on its own, kept
//! as patches a person accepts one by one; a meaning judge; and `apply`, which splices the
//! accepted patches into the chapter and rescores the result.
//!
//! Everything here is deterministic. The calls themselves (candidates and judge) are made by
//! `deck-mix`.

use super::*;
use crate::lexicon::{short_hash, AssetHashes};
use serde::Deserialize;

pub const PATCHES_SCHEMA: &str = "deck-patches/1";

/// The approaches the candidates take, one per candidate, in this order.
pub const APPROACHES: [(&str, &str); 6] = [
    ("light", "Make the lightest edits that close the gap: change as few words as you can."),
    ("balanced", "Make moderate edits: rework the sentences that most need it and leave the rest."),
    ("bold", "Rework the passage more freely, sentence by sentence, while keeping every fact and event."),
    ("aloud", "Revise for how the passage sounds read aloud: rhythm, stress and flow first."),
    ("plain", "Prefer plain, concrete wording, and cut what does not earn its place."),
    ("close", "Stay as close as you can to the author's own phrasing and word choices."),
];

/// The judge's verdict on one patch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Verdict {
    pub keeps_meaning: bool,
    #[serde(default)]
    pub issues: Vec<Issue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Issue {
    /// agency, facts, chronology, implication, viewpoint or voice.
    pub kind: String,
    #[serde(default)]
    pub note: String,
}

pub const JUDGE_KINDS: [&str; 6] = ["agency", "facts", "chronology", "implication", "viewpoint", "voice"];

/// One candidate rewrite of one island, scored alone against the transformed chapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Patch {
    /// "island.rank", both from 1: "3.1" is island 3's best candidate.
    pub id: String,
    /// 1-based island number.
    pub island: usize,
    pub approach: String,
    pub rank: usize,
    /// 1-based paragraph numbers (inclusive) in the transformed text.
    pub paras: [usize; 2],
    /// Byte range of the island in the transformed text.
    pub span: [usize; 2],
    /// The transformed text in that range (what apply expects to find).
    pub expected: String,
    pub replacement: String,
    /// Length in bytes of each paragraph of the replacement (the text between paragraphs is the
    /// island's own, unchanged). Lets scoring keep each paragraph on its own span.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub para_lens: Vec<usize>,
    /// Change in the objective (negative is better).
    pub objective_delta: f64,
    /// Target movement in this island: signal → [before, after].
    pub moves: BTreeMap<String, [Option<f64>; 2]>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub judge: Option<Verdict>,
}

/// The transforms as patches: one per rule that changed something.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransformPatch {
    /// "T:rule".
    pub id: String,
    pub rule: String,
    pub edits: usize,
    /// A few examples, before → after.
    pub examples: Vec<[String; 2]>,
}

/// A candidate the gate refused.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rejected {
    pub island: usize,
    pub approach: String,
    pub reasons: Vec<String>,
}

/// Everything `apply` needs to splice accepted patches into the chapter later.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchSet {
    pub format: String,
    /// Hash of the chapter the patches were made from.
    pub original_hash: String,
    /// Hash of the chapter after every transform.
    pub post_hash: String,
    /// The analysis these scores used (apply refuses a different one).
    pub config_hash: String,
    pub assets: AssetHashes,
    pub preset: Preset,
    /// The profiles the preset's profile targets name, so apply scores the same way.
    pub profiles: BTreeMap<String, Profile>,
    pub transforms: Vec<TransformPatch>,
    pub patches: Vec<Patch>,
    pub rejected: Vec<Rejected>,
    /// Objective of the transformed chapter with no patches.
    pub baseline: f64,
    pub warnings: Vec<String>,
}

impl Plan {
    /// The prompt for candidate `k` of a batch: the one-shot prompt with an approach added to the
    /// brief.
    pub fn render_candidate(&self, b: &Batch, k: usize) -> Prompt {
        let mut p = self.render_batch(b, &BTreeMap::new(), &BTreeMap::new());
        let (_, hint) = APPROACHES[k % APPROACHES.len()];
        p.user = p.user.replacen("</brief>", &format!("Approach for this version: {hint}\n</brief>"), 1);
        p.est_in_tokens = est_tokens(&p.system) + est_tokens(&p.user);
        p
    }

    /// The island's byte range in the transformed text.
    fn island_span(&self, ii: usize) -> [usize; 2] {
        let isl = &self.islands[ii];
        [self.doc.paragraphs[isl.paras[0]].span.0, self.doc.paragraphs[isl.paras[1]].span.1]
    }

    /// Score each candidate for one island on its own (the full gate, against the transformed
    /// chapter) and rank those that pass, best first. Returns the patches and the refusals.
    pub fn patches_for(&self, lex: &Lexicon, ii: usize, candidates: &[(usize, Rewrite)]) -> (Vec<Patch>, Vec<Rejected>) {
        let base = self.baseline_objective().total;
        let span = self.island_span(ii);
        let expected = self.post[span[0]..span[1]].to_string();
        let mut kept: Vec<(f64, usize, Patch)> = Vec::new();
        let mut rejected = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for (k, rw) in candidates {
            let approach = APPROACHES[k % APPROACHES.len()].0.to_string();
            let (accepted, fates) = self.gate(lex, &BTreeMap::new(), &[(ii, rw.clone())].into());
            let fate = fates.into_iter().find(|f| f.island == ii);
            let Some(chosen) = accepted.get(&ii) else {
                rejected.push(Rejected { island: ii + 1, approach, reasons: fate.map(|f| f.reasons).unwrap_or_default() });
                continue;
            };
            let one: BTreeMap<usize, Rewrite> = [(ii, chosen.clone())].into();
            let (text, spans) = self.assemble(&one);
            let [a, b] = spans[&ii];
            let replacement = text[a..b].to_string();
            if replacement == expected || seen.contains(&replacement) {
                rejected.push(Rejected { island: ii + 1, approach, reasons: vec!["the same text as another candidate or the original".into()] });
                continue;
            }
            seen.push(replacement.clone());
            let para_lens = self.para_lens(ii, chosen);
            // Scored as apply scores it: each paragraph mapped back onto its own span, edit cost
            // by distance.
            let count = self.islands[ii].paras[1] - self.islands[ii].paras[0] + 1;
            let ranges = self.para_ranges(span, &para_lens, replacement.len(), count).expect("an island is whole paragraphs");
            let delta = self.score_spliced(lex, &text, &ranges, distance(&expected, &replacement)).0 - base;
            let fate = fate.unwrap_or_default();
            kept.push((
                delta,
                *k,
                Patch {
                    id: String::new(),
                    island: ii + 1,
                    approach,
                    rank: 0,
                    paras: [self.islands[ii].paras[0] + 1, self.islands[ii].paras[1] + 1],
                    span,
                    expected: expected.clone(),
                    replacement,
                    para_lens,
                    objective_delta: round(delta),
                    moves: fate.moves,
                    warnings: fate.warnings,
                    judge: None,
                },
            ));
        }
        // Best first; ties go to the earlier (lighter) approach.
        kept.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let patches = kept
            .into_iter()
            .enumerate()
            .map(|(r, (_, _, mut p))| {
                p.rank = r + 1;
                p.id = format!("{}.{}", ii + 1, r + 1);
                p
            })
            .collect();
        (patches, rejected)
    }

    /// The objective of a text made from the transformed one by replacing these ranges (old
    /// range, new length; sorted, not overlapping). Measurements are placed back where they sit
    /// in the transformed text: unchanged text shifts exactly, replaced ranges scale onto their
    /// old span. `edit` is the summed edit distance of the replacements.
    fn score_spliced(&self, lex: &Lexicon, text: &str, ranges: &[([usize; 2], usize)], edit: f64) -> (f64, Report) {
        let mut segs: Vec<([usize; 2], [usize; 2])> = Vec::new(); // (new, old)
        let mut shift: i64 = 0;
        for (o, n) in ranges {
            let na = (o[0] as i64 + shift) as usize;
            segs.push(([na, na + n], *o));
            shift += *n as i64 - (o[1] - o[0]) as i64;
        }
        let map = |pos: usize| -> usize {
            let i = segs.partition_point(|(n, _)| n[0] <= pos);
            if i == 0 {
                return pos;
            }
            let (n, o) = segs[i - 1];
            if pos < n[1] {
                return o[0] + ((pos - n[0]) as u128 * (o[1] - o[0]) as u128 / (n[1] - n[0]).max(1) as u128) as usize;
            }
            (o[1] + (pos - n[1])).min(self.post.len())
        };
        let mut r = self.analyze_text(text, lex);
        for sig in r.signals.values_mut() {
            for series in sig.streams.values_mut() {
                for smp in &mut series.samples {
                    smp.span = [map(smp.span[0]), map(smp.span[1])];
                }
            }
        }
        r.document.bytes = self.post.len();
        let total = self.post.chars().count().max(1) as f64;
        (objective(&r, &self.targets, edit / total, &self.preset.mix).total, r)
    }

    /// Each paragraph's length in an island's rewrite (unrewritten ones keep theirs).
    fn para_lens(&self, ii: usize, rw: &Rewrite) -> Vec<usize> {
        let isl = &self.islands[ii];
        (isl.paras[0]..=isl.paras[1])
            .map(|pi| rw.get(&pi).map(|t| t.len()).unwrap_or_else(|| {
                let (a, b) = self.doc.paragraphs[pi].span;
                b - a
            }))
            .collect()
    }

    /// The replaced ranges for a patch over `span` of this plan's text: one per paragraph (old
    /// span, new length) when `lens` gives each paragraph's new length, else the whole span.
    /// None if `span` does not run from a paragraph's start to a paragraph's end, or holds a
    /// different number of paragraphs than `lens`.
    fn para_ranges(&self, span: [usize; 2], lens: &[usize], repl_len: usize, count: usize) -> Option<Vec<([usize; 2], usize)>> {
        let paras: Vec<[usize; 2]> = self.doc.paragraphs.iter().map(|p| [p.span.0, p.span.1]).filter(|p| p[0] >= span[0] && p[1] <= span[1]).collect();
        if paras.first().map(|p| p[0]) != Some(span[0]) || paras.last().map(|p| p[1]) != Some(span[1]) || paras.len() != count {
            return None;
        }
        if lens.is_empty() {
            return Some(vec![(span, repl_len)]);
        }
        if lens.len() != paras.len() {
            return None;
        }
        Some(paras.into_iter().zip(lens.iter().copied()).collect())
    }

    /// A rewrite of one island as a patch (unscored), for the judge in one-shot mode.
    pub fn island_patch(&self, ii: usize, rw: &Rewrite) -> Patch {
        let span = self.island_span(ii);
        let one: BTreeMap<usize, Rewrite> = [(ii, rw.clone())].into();
        let (text, spans) = self.assemble(&one);
        let [a, b] = spans[&ii];
        Patch {
            id: format!("{}", ii + 1),
            island: ii + 1,
            approach: String::new(),
            rank: 1,
            paras: [self.islands[ii].paras[0] + 1, self.islands[ii].paras[1] + 1],
            span,
            expected: self.post[span[0]..span[1]].to_string(),
            replacement: text[a..b].to_string(),
            para_lens: self.para_lens(ii, rw),
            objective_delta: 0.0,
            moves: BTreeMap::new(),
            warnings: Vec::new(),
            judge: None,
        }
    }

    /// The transforms that changed something, as patches.
    pub fn transform_patches(&self) -> Vec<TransformPatch> {
        // One per real rule. The automatic a/an and spacing repairs that follow lexical edits are
        // not a choice of their own: they run with whichever lexical rules run.
        let mut out: Vec<TransformPatch> = Vec::new();
        for r in self.transforms.rules.iter().filter(|r| r.applied > 0 && r.rule != "repair") {
            match out.iter_mut().find(|t| t.rule == r.rule) {
                Some(t) => t.edits += r.applied,
                None => out.push(TransformPatch {
                    id: format!("T:{}", r.rule),
                    rule: r.rule.to_string(),
                    edits: r.applied,
                    examples: r.edits.iter().take(3).map(|e| [e.before.clone(), e.after.clone()]).collect(),
                }),
            }
        }
        out
    }

    /// Only what scoring needs from a profile: the target signals' statistics and the
    /// compatibility hashes; no chapter list, correlations or other signals.
    fn scoring_snapshot(&self, name: &str, p: &Profile) -> Profile {
        let mut q = p.clone();
        q.chapters = Vec::new();
        q.correlations = BTreeMap::new();
        let wanted: BTreeSet<(String, String)> = self
            .targets
            .iter()
            .filter(|t| t.profile.as_deref() == Some(name))
            .map(|t| (t.signal.clone(), t.stream.as_str().to_string()))
            .collect();
        q.signals = p
            .signals
            .iter()
            .filter_map(|(sig, streams)| {
                // Per-chapter medians are for comparisons, not scoring: left out.
                let kept: BTreeMap<_, _> = streams
                    .iter()
                    .filter(|(st, _)| wanted.contains(&(sig.clone(), (*st).clone())))
                    .map(|(k, v)| (k.clone(), crate::profile::Stat { chapter_medians: Vec::new(), ..v.clone() }))
                    .collect();
                (!kept.is_empty()).then(|| (sig.clone(), kept))
            })
            .collect();
        q
    }

    /// The patch set for these patches (the caller adds the judge's verdicts first).
    pub fn patch_set(&self, profiles: &BTreeMap<String, Profile>, patches: Vec<Patch>, rejected: Vec<Rejected>, warnings: Vec<String>) -> PatchSet {
        let used: BTreeSet<String> = self.preset.profiles().into_iter().collect();
        PatchSet {
            format: PATCHES_SCHEMA.into(),
            original_hash: short_hash(&self.original),
            post_hash: short_hash(&self.post),
            config_hash: self.report_post.version.config_hash.clone(),
            assets: self.report_post.version.assets.clone(),
            preset: self.preset.clone(),
            profiles: profiles.iter().filter(|(k, _)| used.contains(*k)).map(|(k, v)| (k.clone(), self.scoring_snapshot(k, v))).collect(),
            transforms: self.transform_patches(),
            patches,
            rejected,
            baseline: round(self.baseline_objective().total),
            warnings: self.warnings.iter().cloned().chain(warnings).collect(),
        }
    }
}

/// The judge's prompt for one patch: (system, user).
pub fn judge_prompt(p: &Patch) -> (String, String) {
    let system = "You check revisions of fiction for changes of meaning. You compare an original passage with a revised one and report only real changes, not changes of wording, rhythm or style. You reply only with JSON.".to_string();
    let user = format!(
        "<original>\n{}\n</original>\n\n<revision>\n{}\n</revision>\n\nDoes the revision keep the original's meaning? Look for changes of:\n\
- agency: who does, says or causes what\n- facts: names, numbers, objects, places, details added or lost\n- chronology: the order of events\n\
- implication: what is suggested, hinted or left unsaid\n- viewpoint: whose perception or knowledge the narration follows\n\
- voice: the narrator's or a character's register and manner, beyond rhythm\n\n\
Reply with JSON only: {{\"keeps_meaning\": true or false, \"issues\": [{{\"kind\": \"agency|facts|chronology|implication|viewpoint|voice\", \"note\": \"one short sentence\"}}]}}. \
List no issues when the meaning is kept.",
        p.expected, p.replacement
    );
    (system, user)
}

/// Read the judge's reply. A reply that keeps meaning but lists issues counts as not keeping it.
pub fn parse_verdict(reply: &str) -> Result<Verdict, String> {
    let (a, b) = (reply.find('{'), reply.rfind('}'));
    let (Some(a), Some(b)) = (a, b) else { return Err("no JSON object in the judge's reply".into()) };
    if b < a {
        return Err("no JSON object in the judge's reply".into());
    }
    let mut v: Verdict = serde_json::from_str(&reply[a..=b]).map_err(|e| format!("the judge's reply is not a verdict: {e}"))?;
    for i in &mut v.issues {
        i.kind = i.kind.trim().to_lowercase();
        if !JUDGE_KINDS.contains(&i.kind.as_str()) {
            i.kind = "facts".into();
        }
    }
    if !v.issues.is_empty() {
        v.keeps_meaning = false;
    }
    Ok(v)
}

/// What apply did.
#[derive(Debug, Clone, Serialize)]
pub struct ApplyReport {
    pub transforms: Vec<String>,
    pub applied: Vec<String>,
    /// Patches not applied, with why.
    pub skipped: BTreeMap<String, String>,
    /// Objective of the chapter with the accepted transforms and no patches, and with the patches.
    pub objective_before: f64,
    pub objective_after: f64,
    /// The sum of the applied patches' own deltas (what they promised alone).
    pub promised: f64,
    pub targets: Vec<AppliedTarget>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppliedTarget {
    pub signal: String,
    pub stream: String,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub met: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyOutput {
    pub text: String,
    pub report: ApplyReport,
}

/// Where a position in the transformed text came from in the original: the transforms undone
/// one rule at a time, last first. A position inside an edit goes to the edit's start, and one at
/// its end to the end of what it replaced.
fn unmap_through(pos: usize, transforms: &TransformOutput) -> usize {
    unmap_rules(pos, &transforms.rules)
}

/// As [`unmap_through`], through these rule logs only (in the order they ran).
fn unmap_rules(pos: usize, rules: &[crate::transform::RuleLog]) -> usize {
    let mut pos = pos as i64;
    for rule in rules.iter().rev() {
        let mut shift = 0i64;
        let mut hit = None;
        for e in &rule.edits {
            let (a, b) = (e.span[0] as i64, e.span[1] as i64);
            let out_a = a + shift;
            let out_b = out_a + e.after.len() as i64;
            if pos < out_a {
                break;
            }
            if pos == out_a {
                hit = Some(a);
                break;
            }
            if pos <= out_b {
                hit = Some(if pos == out_b { b } else { a });
                break;
            }
            shift += e.after.len() as i64 - (b - a);
        }
        pos = hit.unwrap_or(pos - shift).max(0);
    }
    pos as usize
}

/// How many paragraphs a patch covers (its paragraph numbers are checked against the island).
fn para_count(p: &Patch) -> usize {
    p.paras[1].saturating_sub(p.paras[0]) + 1
}

/// A rule's edits as (position in the original, before, after), to compare two runs.
fn rule_edits(t: &TransformOutput, rule: &str) -> Vec<(usize, String, String)> {
    let mut out = Vec::new();
    for (i, log) in t.rules.iter().enumerate().filter(|(_, l)| l.rule == rule) {
        for e in &log.edits {
            out.push((unmap_rules(e.span[0], &t.rules[..i]), e.before.clone(), e.after.clone()));
        }
    }
    out.sort();
    out
}

/// Check a patch set against the chapter and the review it claims to come from, rebuilt here:
/// the same transformed text, the same transforms, and every patch's expected text at its span.
/// A patch set from another program is data: nothing in it is trusted until it matches.
fn validate(set: &PatchSet, full: &Plan) -> Result<(), String> {
    if short_hash(&full.post) != set.post_hash {
        return Err("the patch set does not match its own preset (the transformed text differs); regenerate it".into());
    }
    if full.report_post.version.config_hash != set.config_hash || full.report_post.version.assets != set.assets {
        return Err("the analysis settings or dictionaries differ from those the patches were scored with; use the same deck.toml and assets, or regenerate".into());
    }
    let ours: Vec<(String, String, usize)> = full.transform_patches().into_iter().map(|t| (t.id, t.rule, t.edits)).collect();
    let theirs: Vec<(String, String, usize)> = set.transforms.iter().map(|t| (t.id.clone(), t.rule.clone(), t.edits)).collect();
    if ours != theirs {
        return Err("the patch set's transform list does not match what its preset does to this chapter; regenerate it".into());
    }
    let mut ids = BTreeSet::new();
    for p in &set.patches {
        if !ids.insert(p.id.as_str()) {
            return Err(format!("patch id {} appears twice", p.id));
        }
        if p.island == 0 || p.rank == 0 || p.id != format!("{}.{}", p.island, p.rank) {
            return Err(format!("patch {} has an inconsistent island or rank", p.id));
        }
        if !p.objective_delta.is_finite() || p.objective_delta.abs() > 1e6 {
            return Err(format!("patch {} has no usable score", p.id));
        }
        // Bound to its island: the island exists, and the patch covers exactly its paragraphs.
        let Some(isl) = full.islands.get(p.island - 1) else {
            return Err(format!("patch {}: there is no island {} in this review", p.id, p.island));
        };
        if p.paras != [isl.paras[0] + 1, isl.paras[1] + 1] || p.span != full.island_span(p.island - 1) {
            return Err(format!("patch {} does not cover island {}'s paragraphs", p.id, p.island));
        }
        if p.expected.is_empty() || full.post.get(p.span[0]..p.span[1]) != Some(p.expected.as_str()) {
            return Err(format!("patch {} does not match the text at its place; regenerate", p.id));
        }
        // A replacement never empties a paragraph.
        if p.replacement.trim().is_empty() || p.para_lens.contains(&0) {
            return Err(format!("patch {} would empty its passage", p.id));
        }
        // Paragraph lengths, if given, must add up with the island's own separators.
        if !p.para_lens.is_empty() {
            let Some(ranges) = full.para_ranges(p.span, &p.para_lens, p.replacement.len(), para_count(p)) else {
                return Err(format!("patch {} has the wrong number of paragraph lengths", p.id));
            };
            let bad = || format!("patch {}'s paragraph lengths do not fit its replacement", p.id);
            let mut at = 0usize;
            for (k, (old, n)) in ranges.iter().enumerate() {
                at = at.checked_add(*n).filter(|&x| x <= p.replacement.len()).ok_or_else(bad)?;
                if !p.replacement.is_char_boundary(at) {
                    return Err(bad());
                }
                if let Some((next, _)) = ranges.get(k + 1) {
                    let sep = &full.post[old[1]..next[0]];
                    let end = at.checked_add(sep.len()).filter(|&x| x <= p.replacement.len()).ok_or_else(bad)?;
                    if p.replacement.get(at..end) != Some(sep) {
                        return Err(bad());
                    }
                    at = end;
                }
            }
            if at != p.replacement.len() {
                return Err(bad());
            }
        }
    }
    let total: f64 = set.patches.iter().map(|p| p.objective_delta.abs()).sum();
    if !total.is_finite() || total > 1e7 {
        return Err("the patch set's scores are out of range".into());
    }
    Ok(())
}

/// Splice the accepted patches into the chapter. `accept` holds patch ids ("3.1"), transform
/// ids ("T:typo.quotes"), "T:*" for every transform, or "*" for every island's best patch.
/// Transforms not accepted are not run; each LLM patch is traced back to the original and
/// forward through the transforms that did run, and skipped as stale unless its expected text
/// is exactly there. Patches are applied from the end backwards, and the result is rescored as a
/// whole, the same way review scored each patch.
pub fn apply(src: &str, lex: &Lexicon, cfg: &Config, set: &PatchSet, accept: &[String]) -> Result<ApplyOutput, String> {
    if set.format != PATCHES_SCHEMA {
        return Err(format!("patch set format '{}' is not '{PATCHES_SCHEMA}'", set.format));
    }
    if short_hash(src) != set.original_hash {
        return Err("the chapter has changed since these patches were made; regenerate them".into());
    }
    // The review's own transformed text, rebuilt and checked against the patch set.
    let full = plan_inner(src, lex, cfg, &set.preset, &set.profiles, false)?;
    validate(set, &full)?;
    // The rebuilt transform list decides what runs (the set's own has been checked against it).
    let manifest = full.transform_patches();
    // What was accepted.
    let mut rules: BTreeSet<String> = BTreeSet::new();
    let mut ids: Vec<String> = Vec::new();
    for a in accept.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
        if a == "T:*" {
            rules.extend(manifest.iter().map(|t| t.rule.clone()));
        } else if let Some(r) = a.strip_prefix("T:") {
            if !manifest.iter().any(|t| t.rule == r) {
                return Err(format!("no transform patch '{a}'"));
            }
            rules.insert(r.to_string());
        } else if a == "*" {
            ids.extend(set.patches.iter().filter(|p| p.rank == 1).map(|p| p.id.clone()));
        } else {
            if !set.patches.iter().any(|p| p.id == a) {
                return Err(format!("no patch '{a}'"));
            }
            ids.push(a.to_string());
        }
    }
    ids.sort();
    ids.dedup();
    // Two candidates for the same island cannot both be applied.
    let mut by_island: BTreeMap<usize, &str> = BTreeMap::new();
    for id in &ids {
        let p = set.patches.iter().find(|p| &p.id == id).expect("checked above");
        if let Some(other) = by_island.insert(p.island, id) {
            return Err(format!("patches {other} and {id} are alternatives for the same passage; accept one"));
        }
    }
    let all_rules = manifest.iter().all(|t| rules.contains(&t.rule));
    let owned;
    let plan: &Plan = if all_rules {
        &full
    } else {
        // Exactly the accepted rules (an empty list runs none).
        let mut preset = set.preset.clone();
        preset.transforms.only = Some(rules.iter().cloned().collect());
        owned = plan_inner(src, lex, cfg, &preset, &set.profiles, false)?;
        &owned
    };
    let mut warnings = Vec::new();
    // A rule left out can change what another does (one edit making room for another).
    if !all_rules {
        for t in manifest.iter().filter(|t| rules.contains(&t.rule)) {
            let (was, now) = (rule_edits(&full.transforms, &t.rule), rule_edits(&plan.transforms, &t.rule));
            if was != now {
                let how = if now.len() == was.len() {
                    format!("made its {} edit(s) in other places than those reviewed", now.len())
                } else {
                    format!("made {} edit(s) here, not the {} reviewed", now.len(), was.len())
                };
                warnings.push(format!("{} {how}: it interacts with a transform left out", t.id));
            }
        }
    }
    let mut skipped = BTreeMap::new();
    let mut placed: Vec<([usize; 2], &Patch)> = Vec::new();
    for id in &ids {
        let p = set.patches.iter().find(|p| &p.id == id).expect("checked above");
        let span = if all_rules {
            p.span
        } else {
            // Back to the original, then forward through the transforms that ran.
            let o = [unmap_through(p.span[0], &full.transforms), unmap_through(p.span[1], &full.transforms)];
            [map_through(o[0], &plan.transforms), map_through(o[1], &plan.transforms)]
        };
        let whole = plan.para_ranges(span, &p.para_lens, p.replacement.len(), para_count(p)).is_some();
        if whole && plan.post.get(span[0]..span[1]) == Some(p.expected.as_str()) {
            placed.push((span, p));
        } else {
            skipped.insert(id.clone(), "stale: its passage reads differently without the transforms left out (it was written on the transformed text); accept those transforms or regenerate".into());
        }
    }
    placed.sort_by_key(|(s, _)| s[0]);
    let mut kept: Vec<([usize; 2], &Patch)> = Vec::new();
    for (s, p) in placed {
        if let Some((ls, lp)) = kept.last() {
            if s[0] < ls[1] {
                skipped.insert(p.id.clone(), format!("overlaps patch {}", lp.id));
                continue;
            }
        }
        kept.push((s, p));
    }
    let mut text = plan.post.clone();
    for (s, p) in kept.iter().rev() {
        text.replace_range(s[0]..s[1], &p.replacement);
    }
    // Rescore the whole result, as review scored each patch.
    let ranges: Vec<([usize; 2], usize)> =
        kept.iter().flat_map(|(s, p)| plan.para_ranges(*s, &p.para_lens, p.replacement.len(), para_count(p)).expect("checked when placed")).collect();
    let edit: f64 = kept.iter().map(|(_, p)| distance(&p.expected, &p.replacement)).sum();
    let before = plan.baseline_objective().total;
    // The result framed as review framed each patch: the objective and every target's status
    // from the same report.
    let (after, report) = if kept.is_empty() { (before, plan.report_post.clone()) } else { plan.score_spliced(lex, &text, &ranges, edit) };
    let promised: f64 = kept.iter().map(|(_, p)| p.objective_delta).sum();
    if !kept.is_empty() && after > before + 1e-9 {
        warnings.push("the accepted patches together score worse than the text without them: they work against each other here; try fewer".into());
    } else if kept.len() >= 2 && promised < 0.0 && after - before > 0.5 * promised {
        warnings.push(format!("the accepted patches together gain less than half what they gained alone ({:.3} against {:.3}): they interact", after - before, promised));
    }
    for (_, p) in &kept {
        if p.judge.as_ref().is_some_and(|v| !v.keeps_meaning) {
            warnings.push(format!("patch {} was applied although the judge found a change of meaning", p.id));
        }
    }
    let targets = plan
        .targets
        .iter()
        .map(|t| AppliedTarget {
            signal: t.signal.clone(),
            stream: t.stream.as_str().to_string(),
            before: location(&plan.report_post, &t.signal, t.stream).map(round),
            after: location(&report, &t.signal, t.stream).map(round),
            met: target_met(&report, t),
        })
        .collect();
    Ok(ApplyOutput {
        text,
        report: ApplyReport {
            transforms: rules.into_iter().collect(),
            applied: kept.iter().map(|(_, p)| p.id.clone()).collect(),
            skipped,
            objective_before: round(before),
            objective_after: round(after),
            promised: round(promised),
            targets,
            warnings,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts_are_read_strictly() {
        let v = parse_verdict("Here you go: {\"keeps_meaning\": true, \"issues\": []}").unwrap();
        assert!(v.keeps_meaning);
        // Issues listed means the meaning changed, whatever the flag says.
        let v = parse_verdict("{\"keeps_meaning\": true, \"issues\": [{\"kind\": \"Agency\", \"note\": \"she now opens the door\"}]}").unwrap();
        assert!(!v.keeps_meaning && v.issues[0].kind == "agency");
        assert!(parse_verdict("yes").is_err());
        assert!(parse_verdict("{\"keeps\": 1}").is_err());
    }
}
