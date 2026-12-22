//! The models each provider offers, with prices, for pick lists (`deck models`).
//!
//! OpenRouter's public catalogue is the source of prices. Anthropic's and OpenAI's own lists say
//! what a direct key can use; their prices come from the same catalogue (OpenRouter passes list
//! prices through) or, for Anthropic, from the built-in list. Lists are kept for a day in
//! ~/.prosedeck/cache/models and an older copy is used when a provider cannot be reached.
//!
//! Only models that can do this job at a known price are listed: text in and text out, on the
//! chat endpoint, with a reply-length limit (the spending cap relies on it). A saved list is held
//! to the same rules as a new one, and belongs to the key it was fetched with.

use crate::provider::{anthropic_list_price, undated, get_json, home_dir, key_for};
use deck_core::preset::ProviderKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const OPENROUTER_MODELS: &str = "https://openrouter.ai/api/v1/models";
const ANTHROPIC_MODELS: &str = "https://api.anthropic.com/v1/models?limit=1000";
const OPENAI_MODELS: &str = "https://api.openai.com/v1/models";
/// Artificial Analysis's index, refreshed daily by the openrouter-claude project.
const SCORES: &str = "https://raw.githubusercontent.com/SoulFireMage/openrouter-claude/main/data/aa-models.json";

/// How long a saved list is used before it is fetched again.
const FRESH_SECS: u64 = 24 * 60 * 60;
/// Raised when the saved shape or the rules for what is listed change.
const FORMAT: u32 = 2;
/// A dearer price for prompts over this many tokens or more is noted, not used: a mix sends a few
/// thousand. Below it, the dearer price is the one listed.
const LONG_PROMPT: i64 = 100_000;
/// The longest reply a mix may allow for (a full batch, with room for reasoning): a model that
/// cannot write that much would refuse the call.
const MIN_REPLY: i64 = 12_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelEntry {
    /// The id to send, exactly.
    pub id: String,
    /// The company's display name ("OpenAI").
    pub company: String,
    /// The model's name without its company ("GPT-6.3 Astra").
    pub name: String,
    /// Dollars per million tokens. Where the price depends on the time of day, the dearest.
    pub price_in: f64,
    pub price_out: f64,
    /// The price rises for prompts over this many tokens.
    pub dearer_over: Option<i64>,
    /// The price depends on the time of day (the dearest is given).
    #[serde(default)]
    pub varies_by_time: bool,
    pub context: Option<i64>,
    /// When it was released (Unix seconds).
    pub created: Option<i64>,
    /// Effort levels it accepts; None when the provider does not say.
    pub efforts: Option<Vec<String>>,
    /// The date it is withdrawn (YYYY-MM-DD), if announced.
    pub retires: Option<String>,
    /// Artificial Analysis Intelligence Index, where the names match exactly.
    pub score: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelList {
    pub provider: ProviderKind,
    /// When its prices were fetched (Unix seconds).
    pub fetched_at: u64,
    /// Why this is not a fresh, complete list, if it is not.
    #[serde(default)]
    pub note: Option<String>,
    /// Companies in alphabetical order; within one, newest first.
    pub models: Vec<ModelEntry>,
}

/// A list as saved.
#[derive(Serialize, Deserialize)]
struct Saved {
    format: u32,
    /// Which key it was fetched with (a short hash), for a provider that needs one.
    key: Option<String>,
    list: ModelList,
}

/// Names a key without revealing it: the start of its hash.
fn key_mark(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && id.bytes().all(|b| b.is_ascii_graphic())
}

/// Whether an OpenRouter id names one lasting model. "latest" ids change model without notice,
/// batch ones are not for chat, and free ones may keep what they are sent, which a manuscript
/// should not risk. OpenRouter's own entries choose a model for you, and Perplexity's search the
/// web and charge for it.
fn openrouter_id(id: &str) -> bool {
    let Some((slug, model)) = id.split_once('/') else { return false };
    let base = model.split(':').next().unwrap_or(model);
    !(slug.starts_with('~') || slug == "openrouter" || slug == "perplexity" || base.ends_with("-latest") || model.ends_with(":batch") || model.ends_with(":free"))
}

/// The effort levels the mix can ask for.
const LEVELS: [&str; 3] = ["low", "medium", "high"];

impl ModelEntry {
    fn valid(&self, provider: ProviderKind) -> bool {
        let fits = match provider {
            ProviderKind::Openrouter => openrouter_id(&self.id),
            // The mix always sends Anthropic an effort.
            ProviderKind::Anthropic => self.efforts.iter().flatten().any(|e| LEVELS.contains(&e.as_str())),
            _ => true,
        };
        let price = |p: f64| p.is_finite() && p >= 0.0;
        fits && valid_id(&self.id) && !self.name.is_empty() && !self.company.is_empty() && price(self.price_in) && price(self.price_out) && self.price_in + self.price_out > 0.0
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn cache_file(provider: ProviderKind) -> Option<PathBuf> {
    let name = match provider {
        ProviderKind::Openrouter => "openrouter.json",
        ProviderKind::Anthropic => "anthropic.json",
        ProviderKind::Openai => "openai.json",
        ProviderKind::Replay => return None,
    };
    home_dir().map(|h| h.join("cache").join("models").join(name))
}

fn load(provider: ProviderKind, key: Option<&str>) -> Option<ModelList> {
    accept(&std::fs::read_to_string(cache_file(provider)?).ok()?, provider, key)
}

/// A saved list, if it is whole, sound and this key's.
fn accept(text: &str, provider: ProviderKind, key: Option<&str>) -> Option<ModelList> {
    let s: Saved = serde_json::from_str(text).ok()?;
    let l = s.list;
    // Any time up to the year 2100 is a time this could have been saved at.
    let sound = l.provider == provider && l.note.is_none() && l.fetched_at < 4_102_444_800 && !l.models.is_empty() && l.models.iter().all(|m| m.valid(provider));
    // As in a new list: nothing holding a key is shown.
    let clean = key.is_none_or(|k| k.len() < 8 || !serde_json::to_string(&l).is_ok_and(|t| t.contains(k)));
    (s.format == FORMAT && s.key == key.map(key_mark) && sound && clean).then_some(l)
}

/// Best effort: a list that cannot be saved is simply fetched again next time. Written beside and
/// renamed, so another deck never reads half a file.
fn save(list: &ModelList, key: Option<&str>) {
    let Some(path) = cache_file(list.provider) else { return };
    let Some(dir) = path.parent() else { return };
    let tmp = dir.join(format!("{}.{}.tmp", list.provider_name(), std::process::id()));
    let Ok(text) = serde_json::to_string(&Saved { format: FORMAT, key: key.map(key_mark), list: list.clone() }) else { return };
    if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

impl ModelList {
    fn provider_name(&self) -> &'static str {
        match self.provider {
            ProviderKind::Openrouter => "openrouter",
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::Openai => "openai",
            ProviderKind::Replay => "replay",
        }
    }
}

/// The models a provider offers: the saved list if it is under a day old, else a new one. With
/// `refresh`, always a new one. When it cannot be fetched, the saved list with a note.
pub fn list(provider: ProviderKind, refresh: bool) -> Result<ModelList, String> {
    if provider == ProviderKind::Replay {
        return Err("the replay provider has no models".into());
    }
    let key = match provider {
        ProviderKind::Openrouter => None,
        _ => Some(key_for(provider).ok_or("no key for this provider (see: deck keys status)")?),
    };
    let saved = load(provider, key.as_deref());
    let t = now();
    if let Some(l) = &saved {
        // A clock set back must not keep a list for ever.
        if !refresh && l.fetched_at <= t && t - l.fetched_at < FRESH_SECS {
            return Ok(l.clone());
        }
    }
    match fetch(provider, key.as_deref(), refresh, t) {
        Ok(l) => {
            // A list with something missing is not saved, so the next look tries again.
            if l.note.is_none() {
                save(&l, key.as_deref());
            }
            Ok(l)
        }
        Err(e) => match saved {
            Some(mut l) => {
                l.note = Some(format!("could not refresh the list ({e}); prices may have changed since"));
                Ok(l)
            }
            None => Err(e),
        },
    }
}

fn fetch(provider: ProviderKind, key: Option<&str>, refresh: bool, t: u64) -> Result<ModelList, String> {
    let done = |mut models: Vec<ModelEntry>, note: Option<String>, fetched_at: u64| {
        models.retain(|m| m.valid(provider));
        if models.is_empty() {
            return Err("the provider's list held no usable models".to_string());
        }
        Ok(ModelList { provider, fetched_at, note, models })
    };
    if provider == ProviderKind::Openrouter {
        // Scores are an extra: fetched alongside, and left out if they cannot be had.
        let scores = std::thread::spawn(|| get_json(SCORES, &[]));
        let v = get_json(OPENROUTER_MODELS, &[])?;
        let mut models = openrouter_models(&v);
        if let Ok(Ok(s)) = scores.join() {
            add_scores(&mut models, &s);
        }
        return done(models, None, t);
    }
    let key = key.unwrap_or_default();
    let bearer = format!("Bearer {key}");
    let own = match provider {
        ProviderKind::Anthropic => get_json(ANTHROPIC_MODELS, &[("x-api-key", key), ("anthropic-version", "2023-06-01")])?,
        _ => get_json(OPENAI_MODELS, &[("Authorization", &bearer)])?,
    };
    // The list is as old as its prices, so it is dated by them and expires with them.
    match (provider, list(ProviderKind::Openrouter, refresh)) {
        (ProviderKind::Anthropic, Ok(l)) => done(anthropic_models(&own, &l.models), l.note, l.fetched_at.min(t)),
        (ProviderKind::Anthropic, Err(e)) => done(anthropic_models(&own, &[]), Some(format!("built-in prices only: {e}")), t),
        (_, Ok(l)) => done(openai_models(&own, &l.models), l.note, l.fetched_at.min(t)),
        (_, Err(e)) => Err(format!("no prices: {e}")),
    }
}

/// Dollars per token (a string in the catalogue) to dollars per million tokens. Negative means
/// "it depends", which is no price at all.
fn per_million(v: &Value) -> Option<f64> {
    let p = v.as_str().and_then(|s| s.trim().parse::<f64>().ok()).or_else(|| v.as_f64())?;
    // Rounded to a millionth of a dollar, so 0.0000014 reads 1.4 and not 1.4000000000000001.
    let m = (p * 1e12).round() / 1e6;
    (m.is_finite() && m >= 0.0).then_some(m)
}

fn has(v: &Value, item: &str) -> bool {
    v.as_array().is_some_and(|a| a.iter().any(|x| x == item))
}

fn text_of(v: &Value) -> Option<String> {
    v.as_str().map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()).filter(|s| !s.is_empty())
}

fn openrouter_models(v: &Value) -> Vec<ModelEntry> {
    let empty = Vec::new();
    let all = v["data"].as_array().unwrap_or(&empty);
    let companies = company_names(all);
    let mut out: Vec<ModelEntry> = all.iter().filter_map(|m| openrouter_model(m, &companies)).collect();
    sort(&mut out);
    out
}

/// Company display names by id prefix: the commonest "Company: Model" prefix, since a few names
/// lack one.
fn company_names(all: &[Value]) -> HashMap<String, String> {
    let mut seen: BTreeMap<(String, String), usize> = BTreeMap::new();
    for m in all {
        if let (Some(id), Some(name)) = (m["id"].as_str(), text_of(&m["name"])) {
            if let (Some((slug, _)), Some((company, _))) = (id.split_once('/'), name.split_once(": ")) {
                *seen.entry((slug.trim_start_matches('~').to_string(), company.to_string())).or_default() += 1;
            }
        }
    }
    let mut best: HashMap<String, (usize, String)> = HashMap::new();
    for ((slug, company), n) in seen {
        let e = best.entry(slug).or_default();
        if n > e.0 {
            *e = (n, company);
        }
    }
    best.into_iter().map(|(k, (_, c))| (k, c)).collect()
}

fn openrouter_model(m: &Value, companies: &HashMap<String, String>) -> Option<ModelEntry> {
    let id = m["id"].as_str()?;
    let (slug, model) = id.split_once('/')?;
    if !openrouter_id(id) {
        return None;
    }
    let arch = &m["architecture"];
    if !has(&arch["input_modalities"], "text") || arch["output_modalities"].as_array().is_none_or(|a| a.len() != 1 || a[0] != "text") {
        return None;
    }
    // Entries that say which endpoints they serve must serve chat.
    if m["endpoints"].is_array() && !has(&m["endpoints"], "/api/v1/chat/completions") {
        return None;
    }
    let params = &m["supported_parameters"];
    if !has(params, "max_tokens") || m["top_provider"]["max_completion_tokens"].as_i64().is_some_and(|n| n < MIN_REPLY) {
        return None;
    }
    let pricing = &m["pricing"];
    let (mut price_in, mut price_out) = (per_million(&pricing["prompt"])?, per_million(&pricing["completion"])?);
    let mut dearer_over: Option<i64> = None;
    let mut varies_by_time = false;
    for o in pricing["overrides"].as_array().into_iter().flatten() {
        // A price left out is unchanged; one that cannot be read leaves the model unpriced.
        let i = if o["prompt"].is_null() { price_in } else { per_million(&o["prompt"])? };
        let u = if o["completion"].is_null() { price_out } else { per_million(&o["completion"])? };
        if let Some(n) = o["min_prompt_tokens"].as_i64() {
            if n >= LONG_PROMPT {
                dearer_over = Some(dearer_over.map_or(n, |d| d.min(n)));
                continue;
            }
        } else {
            varies_by_time |= i != price_in || u != price_out;
        }
        // Allow for the dearest.
        price_in = price_in.max(i);
        price_out = price_out.max(u);
    }
    if price_in <= 0.0 && price_out <= 0.0 {
        return None;
    }
    let company = companies.get(slug).cloned().unwrap_or_else(|| slug.to_string());
    let full = text_of(&m["name"]).unwrap_or_else(|| model.to_string());
    let name = full.split_once(": ").map(|(_, n)| n.to_string()).unwrap_or(full);
    let reasoning = &m["reasoning"];
    let efforts = if has(params, "reasoning") || reasoning.is_object() {
        reasoning["supported_efforts"].as_array().map(|a| a.iter().filter_map(|e| e.as_str()).map(str::to_string).collect())
    } else {
        Some(Vec::new())
    };
    Some(ModelEntry {
        id: id.to_string(),
        company,
        name,
        price_in,
        price_out,
        dearer_over,
        varies_by_time,
        context: m["context_length"].as_i64(),
        created: m["created"].as_i64(),
        efforts,
        retires: text_of(&m["expiration_date"]),
        score: None,
    })
}

fn sort(models: &mut [ModelEntry]) {
    models.sort_by(|a, b| {
        a.company.to_lowercase().cmp(&b.company.to_lowercase()).then(b.created.cmp(&a.created)).then_with(|| a.name.cmp(&b.name))
    });
}

/// Anthropic's own list. The mix always sends an effort, so models that take none of the levels it
/// offers are left out, as are any with no known price.
fn anthropic_models(own: &Value, priced: &[ModelEntry]) -> Vec<ModelEntry> {
    let mut out = Vec::new();
    // Newest first, as Anthropic gives them.
    for m in own["data"].as_array().into_iter().flatten() {
        let Some(id) = m["id"].as_str() else { continue };
        let effort = &m["capabilities"]["effort"];
        if effort["supported"] != true || !LEVELS.iter().any(|e| effort[*e]["supported"] == true) {
            continue;
        }
        // OpenRouter writes claude-opus-5.5 for claude-opus-5-5, and leaves off a dated id's date.
        let twin = priced.iter().find(|p| p.id.strip_prefix("anthropic/").is_some_and(|x| x.replace('.', "-") == undated(id)));
        let Some((price_in, price_out)) = anthropic_list_price(id).or_else(|| twin.map(|p| (p.price_in, p.price_out))) else { continue };
        let name = text_of(&m["display_name"]).unwrap_or_else(|| id.to_string());
        out.push(ModelEntry {
            id: id.to_string(),
            company: "Anthropic".into(),
            name,
            price_in,
            price_out,
            dearer_over: twin.and_then(|p| p.dearer_over),
            varies_by_time: false,
            context: m["max_input_tokens"].as_i64(),
            created: twin.and_then(|p| p.created),
            efforts: Some(["low", "medium", "high", "xhigh", "max"].iter().filter(|e| effort[**e]["supported"] == true).map(|e| e.to_string()).collect()),
            retires: text_of(&m["retires_at"]).map(|d| d.chars().take(10).collect()),
            score: twin.and_then(|p| p.score),
        });
    }
    out
}

/// OpenAI's own list names every kind of model and gives no details, so only those the catalogue
/// knows as priced text models are kept. Pro and Codex models do not answer on the chat endpoint.
fn openai_models(own: &Value, priced: &[ModelEntry]) -> Vec<ModelEntry> {
    let usable: Vec<&str> = own["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).collect();
    priced
        .iter()
        .filter_map(|p| {
            let id = p.id.strip_prefix("openai/")?;
            let words: Vec<&str> = id.split('-').collect();
            if !usable.contains(&id) || words.contains(&"pro") || words.contains(&"codex") {
                return None;
            }
            // The deck sends OpenAI no effort setting.
            Some(ModelEntry { id: id.to_string(), efforts: Some(Vec::new()), ..p.clone() })
        })
        .collect()
}

/// A name as its words in any order but its numbers in theirs, so "Claude 4.5 Sonnet" is
/// claude-sonnet-4-5 but GLM 4.5 is never GLM 5.4.
fn name_key(s: &str) -> String {
    let s = s.to_lowercase().replace('+', " plus ").replace("non-reasoning", "nonreasoning");
    let (mut words, mut numbers) = (Vec::new(), Vec::new());
    for w in s.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        match w {
            "instruct" | "it" | "chat" | "latest" => {}
            _ if w.bytes().all(|b| b.is_ascii_digit()) => numbers.push(w),
            _ => words.push(w),
        }
    }
    words.sort_unstable();
    format!("{} {}", words.join(" "), numbers.join("."))
}

/// A company's name in either source, brought to one spelling.
fn company_key(s: &str) -> String {
    let k: String = s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    match k.as_str() {
        "metallama" => "meta",
        "mistralai" => "mistral",
        "spacexai" => "xai",
        "qwen" | "alibabacloud" => "alibaba",
        "moonshotai" | "moonshot" => "kimi",
        "zhipu" | "zhipuai" => "zai",
        "aws" => "amazon",
        "ibmgranite" => "ibm",
        "bytedanceseed" => "bytedance",
        _ => return k,
    }
    .to_string()
}

/// Join the scores by company and exact name. A wrong score is worse than none, so nothing is
/// matched approximately.
fn add_scores(models: &mut [ModelEntry], scores: &Value) {
    let mut by_name: HashMap<(String, String), f64> = HashMap::new();
    for r in scores["data"].as_array().into_iter().flatten() {
        let score = r["evaluations"]["artificial_analysis_intelligence_index"].as_f64().filter(|s| s.is_finite());
        if let (Some(score), Some(company), Some(slug)) = (score, r["model_creator"]["name"].as_str(), r["slug"].as_str()) {
            by_name.insert((company_key(company), name_key(slug)), score);
        }
    }
    for m in models {
        let Some((slug, model)) = m.id.split_once('/') else { continue };
        // A variant (":tee") is the same model elsewhere.
        let model = model.split(':').next().unwrap_or(model);
        m.score = by_name.get(&(company_key(slug), name_key(model))).copied();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model(id: &str, name: &str, prompt: &str, completion: &str) -> Value {
        json!({
            "id": id, "name": name, "created": 100, "context_length": 200000,
            "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
            "pricing": {"prompt": prompt, "completion": completion},
            "supported_parameters": ["max_tokens", "reasoning"],
            "endpoints": ["/api/v1/chat/completions"],
            "top_provider": {"max_completion_tokens": 65536},
            "reasoning": {"mandatory": true, "supported_efforts": ["max", "high", "low"]}
        })
    }

    fn with(mut m: Value, path: &str, v: Value) -> Value {
        *m.pointer_mut(path).unwrap() = v;
        m
    }

    fn ids(models: &[ModelEntry]) -> Vec<&str> {
        models.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn a_catalogue_entry_reads_as_company_name_and_price() {
        let l = openrouter_models(&json!({"data": [model("z-ai/glm-5.4", "Z.ai: GLM 5.4", "0.0000014", "0.0000044")]}));
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].company.as_str(), l[0].name.as_str()), ("Z.ai", "GLM 5.4"));
        assert_eq!((l[0].price_in, l[0].price_out), (1.4, 4.4));
        assert_eq!(l[0].efforts.as_deref(), Some(&["max".to_string(), "high".into(), "low".into()][..]));
    }

    #[test]
    fn only_models_that_can_do_the_job_at_a_known_price_are_listed() {
        let ok = || model("a/ok", "A: Ok", "0.000001", "0.000002");
        let l = openrouter_models(&json!({"data": [
            ok(),
            model("a/free:free", "A: Free (free)", "0", "0"),
            model("a/zero", "A: Zero", "0", "0"),
            model("a/ok:batch", "A: Ok (batch)", "0.000001", "0.000002"),
            model("~a/ok-latest", "A: Ok Latest", "0.000001", "0.000002"),
            model("openrouter/auto", "Auto Router", "-1", "-1"),
            model("a/router", "A: Router", "-1", "-1"),
            model("a/odd", "A: Odd", "NaN", "0.000002"),
            with(with(ok(), "/id", json!("a/brief")), "/top_provider", json!({"max_completion_tokens": 8192})),
            model("a/huge", "A: Huge", "1e300", "0.000002"),
            model("a/ok-latest", "A: Ok Latest", "0.000001", "0.000002"),
            model("a/ spaced", "A: Spaced", "0.000001", "0.000002"),
            with(with(ok(), "/id", json!("a/image")), "/architecture/output_modalities", json!(["text", "image"])),
            with(with(ok(), "/id", json!("a/completions")), "/endpoints", json!(["/api/v1/completions"])),
            with(with(ok(), "/id", json!("a/nolimit")), "/supported_parameters", json!(["reasoning", "max_completion_tokens"])),
            json!({"id": 7}), json!(null),
        ]}));
        let l: Vec<ModelEntry> = l.into_iter().filter(|m| m.valid(ProviderKind::Openrouter)).collect();
        assert_eq!(ids(&l), ["a/ok"]);
        assert!(openrouter_models(&json!({"error": "down"})).is_empty());
    }

    #[test]
    fn a_price_that_varies_by_time_is_listed_at_its_dearest() {
        let mut m = model("d/pro", "D: Pro", "0.00000066", "0.00000198");
        m["pricing"]["overrides"] = json!([
            {"utc_start": 0, "utc_end": 100, "prompt": "0.00000066", "completion": "0.00000198"},
            {"utc_start": 100, "utc_end": 400, "prompt": "0.00000132", "completion": "0.00000396"},
            {"utc_start": 400, "utc_end": 0, "prompt": "0.0000005", "completion": "0.000001"}
        ]);
        let l = openrouter_models(&json!({"data": [m]}));
        assert_eq!((l[0].price_in, l[0].price_out, l[0].varies_by_time), (1.32, 3.96, true));
        // A condition whose price cannot be read could be any price: not listed.
        let mut m = model("d/odd", "D: Odd", "0.00000066", "0.00000198");
        m["pricing"]["overrides"] = json!([{"utc_start": 0, "utc_end": 100, "prompt": "-1"}]);
        assert!(openrouter_models(&json!({"data": [m]})).is_empty());
        // Dearer from a length a mix might reach: the dearer price.
        let mut m = model("d/short", "D: Short", "0.000001", "0.000002");
        m["pricing"]["overrides"] = json!([{"min_prompt_tokens": 32000, "prompt": "0.000002", "completion": "0.000003"}]);
        let l = openrouter_models(&json!({"data": [m]}));
        assert_eq!((l[0].price_in, l[0].price_out, l[0].varies_by_time), (2.0, 3.0, false));
        // A dearer price for very long prompts is noted, not used: a mix's prompts are short.
        let mut m = model("d/long", "D: Long", "0.000001", "0.000002");
        m["pricing"]["overrides"] = json!([{"min_prompt_tokens": 272000, "prompt": "0.000002", "completion": "0.000003"}, {"min_prompt_tokens": 200000, "prompt": "0.000002"}]);
        let l = openrouter_models(&json!({"data": [m]}));
        assert_eq!((l[0].price_in, l[0].dearer_over, l[0].varies_by_time), (1.0, Some(200_000), false));
    }

    #[test]
    fn companies_sort_by_name_and_models_newest_first() {
        let l = openrouter_models(&json!({"data": [
            with(model("z/old", "Zed: Old", "0.000001", "0.000002"), "/created", json!(1)),
            with(model("z/new", "Zed: New", "0.000001", "0.000002"), "/created", json!(2)),
            model("amazon/ergo", "Amazon Ergo", "0.000001", "0.000002"),
            model("amazon/nova", "Amazon: Nova", "0.000001", "0.000002"),
        ]}));
        assert_eq!(ids(&l), ["amazon/ergo", "amazon/nova", "z/new", "z/old"]);
        // A name with no company takes it from the company's other models.
        assert_eq!((l[0].company.as_str(), l[0].name.as_str()), ("Amazon", "Amazon Ergo"));
    }

    #[test]
    fn a_model_that_does_not_think_takes_no_effort() {
        let mut m = with(model("a/plain", "A: Plain", "0.000001", "0.000002"), "/supported_parameters", json!(["max_tokens"]));
        m["reasoning"] = Value::Null;
        assert_eq!(openrouter_models(&json!({"data": [m]}))[0].efforts, Some(vec![]));
        // One that thinks but does not say how: unknown.
        let m = with(model("a/quiet", "A: Quiet", "0.000001", "0.000002"), "/reasoning", json!({"mandatory": true}));
        assert_eq!(openrouter_models(&json!({"data": [m]}))[0].efforts, None);
    }

    #[test]
    fn anthropic_models_take_prices_from_the_list_or_the_catalogue() {
        let priced = openrouter_models(&json!({"data": [
            model("anthropic/claude-opus-5.5", "Anthropic: Claude Opus 5.5", "0.000009", "0.000009"),
            model("anthropic/claude-next-9.1", "Anthropic: Claude Next 9.1", "0.000003", "0.000006"),
        ]}));
        let able = json!({"effort": {"supported": true, "low": {"supported": true}, "high": {"supported": true}, "max": {"supported": false}}});
        let own = json!({"data": [
            {"id": "claude-next-9-1-20270101", "display_name": "Claude Next 9.1", "max_input_tokens": 1000000, "capabilities": able, "retires_at": "2027-03-01T00:00:00Z"},
            {"id": "claude-opus-5-5", "display_name": "Claude Opus 5.5", "capabilities": able, "retires_at": null},
            {"id": "claude-opus-5-20270101", "display_name": "Claude Opus 5", "capabilities": able},
            {"id": "claude-unknown", "display_name": "Claude Unknown", "capabilities": able},
            {"id": "claude-opus-4-8", "display_name": "Max only", "capabilities": {"effort": {"supported": true, "max": {"supported": true}}}},
            {"id": "claude-haiku-4-5-20251001", "display_name": "Claude Haiku 4.5", "capabilities": {"effort": {"supported": false}}},
        ]});
        let l = anthropic_models(&own, &priced);
        assert_eq!(ids(&l), ["claude-next-9-1-20270101", "claude-opus-5-5", "claude-opus-5-20270101"]);
        assert_eq!((l[0].price_in, l[0].price_out), (3.0, 6.0));
        assert_eq!(l[0].efforts.as_deref(), Some(&["low".to_string(), "high".into()][..]));
        assert_eq!(l[0].retires.as_deref(), Some("2027-03-01"));
        assert_eq!((l[1].price_in, l[1].price_out), (4.0, 20.0), "Anthropic's own list price wins");
        assert_eq!(l[2].price_in, 5.0, "a dated id takes its model's price");
    }

    #[test]
    fn openai_models_are_those_the_key_can_use_for_text() {
        let priced = openrouter_models(&json!({"data": [
            model("openai/gpt-6", "OpenAI: GPT-6", "0.000001", "0.000002"),
            model("openai/gpt-6-pro", "OpenAI: GPT-6 Pro", "0.000001", "0.000002"),
            model("openai/gpt-7", "OpenAI: GPT-7", "0.000001", "0.000002"),
            model("z-ai/gpt-6", "Z.ai: Other", "0.000001", "0.000002"),
        ]}));
        let own = json!({"data": [{"id": "gpt-6"}, {"id": "gpt-6-pro"}, {"id": "whisper-1"}]});
        let l = openai_models(&own, &priced);
        assert_eq!(ids(&l), ["gpt-6"]);
        assert_eq!(l[0].efforts, Some(vec![]));
    }

    #[test]
    fn a_saved_list_is_used_only_if_sound_and_this_keys() {
        let list = ModelList { provider: ProviderKind::Openai, fetched_at: 5, note: None, models: openrouter_models(&json!({"data": [model("openai/gpt-6", "OpenAI: GPT-6", "0.000001", "0.000002")]})) };
        let text = |l: &ModelList| serde_json::to_string(&Saved { format: FORMAT, key: Some(key_mark("key-a")), list: l.clone() }).unwrap();
        let good = text(&list);
        assert!(!good.contains("key-a"));
        assert_eq!(accept(&good, ProviderKind::Openai, Some("key-a")), Some(list.clone()));
        assert_eq!(accept(&good, ProviderKind::Openai, Some("key-b")), None, "another key's list");
        assert_eq!(accept(&good, ProviderKind::Openrouter, Some("key-a")), None);
        assert_eq!(accept(&good[..good.len() / 2], ProviderKind::Openai, Some("key-a")), None);
        for damage in [|m: &mut ModelEntry| m.price_in = -1.0, |m: &mut ModelEntry| { m.price_in = 0.0; m.price_out = 0.0 }, |m: &mut ModelEntry| m.id = String::new()] {
            let mut l = list.clone();
            damage(&mut l.models[0]);
            assert_eq!(accept(&text(&l), ProviderKind::Openai, Some("key-a")), None);
        }
        let mut l = list.clone();
        l.models[0].name = "echo key-abcdefgh".into();
        let echoed = serde_json::to_string(&Saved { format: FORMAT, key: Some(key_mark("key-abcdefgh")), list: l }).unwrap();
        assert_eq!(accept(&echoed, ProviderKind::Openai, Some("key-abcdefgh")), None, "a key is never shown");
        assert!(!openrouter_id("a/b:free") && !openrouter_id("a/b-latest") && openrouter_id("a/b"));
        let mut m = list.models[0].clone();
        m.efforts = Some(vec!["max".into()]);
        assert!(!m.valid(ProviderKind::Anthropic));
        let l = ModelList { fetched_at: u64::MAX, ..list };
        assert_eq!(accept(&text(&l), ProviderKind::Openai, Some("key-a")), None);
    }

    #[test]
    fn scores_join_on_exact_names_only() {
        let mut l = openrouter_models(&json!({"data": [
            model("z-ai/glm-5.4", "Z.ai: GLM 5.4", "0.000001", "0.000002"),
            model("z-ai/glm-4.5", "Z.ai: GLM 4.5", "0.000001", "0.000002"),
            model("z-ai/glm-5.4-flash", "Z.ai: GLM 5.4 Flash", "0.000001", "0.000002"),
            model("anthropic/claude-sonnet-4.5", "Anthropic: Claude Sonnet 4.5", "0.000001", "0.000002"),
            model("x-ai/grok-5", "xAI: Grok 5", "0.000001", "0.000002"),
        ]}));
        let row = |company: &str, slug: &str, n: Value| json!({"slug": slug, "model_creator": {"name": company}, "evaluations": {"artificial_analysis_intelligence_index": n}});
        add_scores(&mut l, &json!({"data": [
            row("Z.ai", "glm-5-4", json!(37)), row("Z.ai", "glm-5-4-low", json!(27)),
            row("Anthropic", "claude-4-5-sonnet", json!(30)), row("SpaceXAI", "grok-5", json!(50)),
            row("Z.ai", "glm-5-4-flash", Value::Null), json!({"slug": 3}),
        ]}));
        let score = |id: &str| l.iter().find(|m| m.id == id).unwrap().score;
        assert_eq!(score("z-ai/glm-5.4"), Some(37.0));
        assert_eq!(score("z-ai/glm-4.5"), None, "4.5 is not 5.4");
        assert_eq!(score("z-ai/glm-5.4-flash"), None);
        assert_eq!(score("anthropic/claude-sonnet-4.5"), Some(30.0));
        assert_eq!(score("x-ai/grok-5"), Some(50.0));
    }
}
