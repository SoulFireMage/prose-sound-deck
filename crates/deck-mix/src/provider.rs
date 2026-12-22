//! LLM provider clients. Keys come only from environment variables or ~/.prosedeck/keys.toml,
//! never from command-line flags, and never appear in output, logs or the cache.

use deck_core::preset::{ProviderConfig, ProviderKind};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Completion {
    pub text: String,
    pub in_tokens: usize,
    pub out_tokens: usize,
    /// False when the provider sent no usage: the caller then charges its reservation.
    pub usage_known: bool,
    /// Cost reported by the provider (OpenRouter), if any.
    pub cost: Option<f64>,
    pub cached: bool,
}

/// Whether a failed call was billed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Billed {
    /// Rejected before any work (an HTTP error status).
    No,
    /// Unknown (timeout or lost connection after sending): charge the reservation.
    Unknown,
    /// Billed with this usage (e.g. a reply cut off at max_tokens, or a refusal).
    /// `cost` is the provider's own figure, when it gives one.
    Usage { in_tokens: usize, out_tokens: usize, cost: Option<f64> },
}

#[derive(Debug, Clone)]
pub struct CallError {
    /// Already redacted: never contains a key.
    pub message: String,
    /// Retrying will not help (bad key, no credit): stop the run.
    pub fatal: bool,
    pub billed: Billed,
}

impl CallError {
    fn new(message: impl Into<String>, billed: Billed) -> CallError {
        CallError { message: message.into(), fatal: false, billed }
    }
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub trait Provider {
    /// `key` identifies the request for replay providers (e.g. "0" or "repair:0").
    fn complete(&mut self, key: &str, system: &str, user: &str, max_tokens: usize) -> Result<Completion, CallError>;
    /// A reply already held for this request (a cache hit), without calling out. Free, so it is
    /// served whatever the budget says.
    fn peek(&mut self, _key: &str, _system: &str, _user: &str, _max_tokens: usize) -> Option<Completion> {
        None
    }
}

/// ~/.prosedeck
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("PROSEDECK_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|h| PathBuf::from(h).join(".prosedeck")))
}

/// The commented template written by `deck keys init`.
pub const KEYS_TEMPLATE: &str = r#"# Prose Sound Deck: API keys.
#
# Paste each key between the quotes on its line, then save. Leave a line as "" if you
# don't use that provider. You only need one.
#
# The deck reads this file directly. Keys are never printed, logged or cached.
# A key set as an environment variable (ANTHROPIC_API_KEY etc.) takes priority over this file.

# Anthropic (Claude). Get a key at https://console.anthropic.com/settings/keys
anthropic = ""

# OpenRouter (many models through one key). Get one at https://openrouter.ai/keys
openrouter = ""

# OpenAI. Get one at https://platform.openai.com/api-keys
openai = ""

# A key for your own OpenAI-compatible server (set with base_url), if it needs one.
# Official keys above are never sent to a custom server.
compatible = ""
"#;

/// Where a provider's key would come from: "environment", "keys.toml" or None. Never the key.
pub fn key_source(kind: ProviderKind) -> Option<&'static str> {
    let env = match kind {
        ProviderKind::Openrouter => "OPENROUTER_API_KEY",
        ProviderKind::Anthropic => "ANTHROPIC_API_KEY",
        ProviderKind::Openai => "OPENAI_API_KEY",
        ProviderKind::Replay => return None,
    };
    if std::env::var(env).is_ok_and(|k| !k.trim().is_empty()) {
        return Some("environment");
    }
    key_for(kind).map(|_| "keys.toml")
}

pub(crate) fn key_for(kind: ProviderKind) -> Option<String> {
    let (env, name) = match kind {
        ProviderKind::Openrouter => ("OPENROUTER_API_KEY", "openrouter"),
        ProviderKind::Anthropic => ("ANTHROPIC_API_KEY", "anthropic"),
        ProviderKind::Openai => ("OPENAI_API_KEY", "openai"),
        ProviderKind::Replay => return None,
    };
    named_key(env, name)
}

fn named_key(env: &str, name: &str) -> Option<String> {
    if let Ok(k) = std::env::var(env) {
        if !k.trim().is_empty() {
            return Some(k.trim().to_string());
        }
    }
    let file = home_dir()?.join("keys.toml");
    let text = std::fs::read_to_string(file).ok()?;
    let table: BTreeMap<String, String> = toml::from_str(&text).ok()?;
    // Blank entries (as in the template) count as no key.
    table.get(name).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn agent(timeout: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(timeout.max(10))).build()
}

/// (scheme, host) of a URL, lower-cased. None for anything the HTTP client might read
/// differently (backslashes, user info, spaces, control characters).
fn origin(url: &str) -> Option<(String, String)> {
    if url.contains(['\\', '@', ' ', '\t']) || url.chars().any(char::is_control) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.split(':').next()?;
    Some((scheme.to_ascii_lowercase(), host.to_ascii_lowercase()))
}

fn is_origin(url: &str, host: &str) -> bool {
    origin(url).is_some_and(|(s, h)| s == "https" && h == host)
}

/// Strips keys from text that came back from a provider.
#[derive(Clone)]
struct Redactor(Vec<String>);

impl Redactor {
    fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        // Every configured key, however short (a key under 4 characters is not a real key).
        for k in &self.0 {
            if k.len() >= 4 {
                out = out.replace(k.as_str(), "[redacted]");
            }
        }
        // Anything shaped like a key (sk-…, sk-ant-…, sk-or-…) is cut too.
        let mut res = String::with_capacity(out.len());
        for w in out.split_inclusive(|c: char| c.is_whitespace() || "\"'`,;()[]{}<>".contains(c)) {
            let core = w.trim_end_matches(|c: char| c.is_whitespace() || "\"'`,;()[]{}<>".contains(c));
            if core.starts_with("sk-") && core.len() >= 16 {
                res.push_str("[redacted]");
                res.push_str(&w[core.len()..]);
            } else {
                res.push_str(w);
            }
        }
        res
    }

    fn leaks(&self, text: &str) -> bool {
        self.0.iter().any(|k| k.len() >= 8 && text.contains(k.as_str()))
    }
}

/// A failed HTTP call, classified. `retry_after` is set only for refusals that cost nothing
/// (rate limits and overload), so a retry can never double-bill.
struct HttpFailure {
    error: CallError,
    retry_after: Option<Duration>,
}

fn http_error(e: ureq::Error, redactor: &Redactor) -> HttpFailure {
    match e {
        ureq::Error::Status(code, resp) => {
            let wait = resp.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
            let body = resp.into_string().unwrap_or_default();
            // The provider's own message if the body is JSON, else a short excerpt; one line either way.
            let parsed: Option<Value> = serde_json::from_str(&body).ok();
            let msg = parsed
                .as_ref()
                .and_then(|v| v["error"]["message"].as_str().or_else(|| v["message"].as_str()).map(str::to_string))
                .unwrap_or_else(|| body.chars().take(300).collect());
            let msg: String = redactor.redact(&msg.split_whitespace().collect::<Vec<_>>().join(" ")).chars().take(300).collect();
            let kind = parsed.as_ref().map(|v| format!("{} {}", v["error"]["type"].as_str().unwrap_or(""), v["error"]["code"].as_str().unwrap_or(""))).unwrap_or_default();
            // Out of credit or quota: no later call will succeed either.
            let no_credit = code == 402 || kind.contains("insufficient_quota") || kind.contains("credit") || msg.to_lowercase().contains("credit");
            let fatal = code == 401 || code == 403 || no_credit;
            let retryable = !fatal && (code == 429 || code == 529 || code == 503);
            HttpFailure {
                error: CallError { message: format!("HTTP {code}: {msg}"), fatal, billed: Billed::No },
                retry_after: retryable.then(|| Duration::from_secs(wait.unwrap_or(2).clamp(1, 60))),
            }
        }
        // The request may have reached the provider: never retried, charged as unknown.
        ureq::Error::Transport(t) => HttpFailure { error: CallError::new(redactor.redact(&format!("network error: {t}")), Billed::Unknown), retry_after: None },
    }
}

/// POST JSON. Retries (at most twice) only rate-limit and overload refusals, which are not billed.
fn post_json(req: impl Fn() -> ureq::Request, body: &Value, redactor: &Redactor) -> Result<Value, CallError> {
    let mut attempt = 0;
    loop {
        match req().send_json(body.clone()) {
            Ok(resp) => return resp.into_json().map_err(|e| CallError::new(format!("bad JSON reply: {e}"), Billed::Unknown)),
            Err(e) => {
                let f = http_error(e, redactor);
                match f.retry_after {
                    Some(wait) if attempt < 2 => {
                        attempt += 1;
                        std::thread::sleep(wait * attempt);
                    }
                    _ => return Err(f.error),
                }
            }
        }
    }
}

/// GET JSON (a model list). `headers` may hold a key, so redirects are not followed: a header
/// must never be passed on to another host.
pub(crate) fn get_json(url: &str, headers: &[(&str, &str)]) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).redirects(0).build();
    let secret = |k: &str| k.eq_ignore_ascii_case("x-api-key") || k.eq_ignore_ascii_case("authorization");
    let redactor = Redactor(headers.iter().filter(|(k, _)| secret(k)).map(|(_, v)| v.trim_start_matches("Bearer ").to_string()).collect());
    let mut req = agent.get(url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.call().map_err(|e| http_error(e, &redactor).error.message)?;
    if resp.status() != 200 {
        return Err(format!("HTTP {} from {}", resp.status(), origin(url).map(|o| o.1).unwrap_or_default()));
    }
    // Lists run to about a megabyte; anything far beyond that is not one.
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(resp.into_reader(), 32 << 20), &mut text).map_err(|e| format!("the model list could not be read: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("the model list could not be read: {e}"))?;
    // Lists are saved and shown, so one that echoes a key goes no further. Written out again
    // first, so a key spelled with JSON escapes is seen too.
    if redactor.leaks(&v.to_string()) {
        return Err("the model list contained an API key; discarded".into());
    }
    Ok(v)
}

/// Reject a reply that contains a key, so it is neither returned nor cached.
fn check_reply(text: String, redactor: &Redactor, billed: Billed) -> Result<String, CallError> {
    if redactor.leaks(&text) {
        return Err(CallError::new("the reply contained an API key; discarded", billed));
    }
    Ok(text)
}

/// OpenRouter and any OpenAI-compatible chat-completions endpoint.
pub struct OpenAiCompatible {
    url: String,
    key: Option<String>,
    model: String,
    temperature: f64,
    openrouter: bool,
    /// api.openai.com itself.
    official: bool,
    /// Reasoning effort for models that think (OpenRouter's `reasoning.effort`).
    effort: Option<String>,
    /// OpenRouter only: the most to pay, in dollars per million tokens in and out.
    max_price: Option<(f64, f64)>,
    agent: ureq::Agent,
    redactor: Redactor,
}

impl Provider for OpenAiCompatible {
    fn complete(&mut self, _key: &str, system: &str, user: &str, max_tokens: usize) -> Result<Completion, CallError> {
        let mut body = json!({
            "model": self.model,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
        });
        if !self.official || openai_takes_temperature(&self.model) {
            body["temperature"] = json!(self.temperature);
        }
        // OpenAI's own API wants max_completion_tokens (newer models reject max_tokens); other
        // compatible servers and OpenRouter take max_tokens.
        body[if self.official { "max_completion_tokens" } else { "max_tokens" }] = json!(max_tokens);
        if self.openrouter {
            body["usage"] = json!({"include": true});
            if let Some(e) = &self.effort {
                body["reasoning"] = json!({"effort": e});
            }
            // OpenRouter lists one price but may choose a dearer host: the estimate, the cap and
            // what the user agreed to all rest on the listed one, so it may charge no more.
            if let Some((prompt, completion)) = self.max_price {
                body["provider"] = json!({"max_price": {"prompt": prompt, "completion": completion, "request": 0}});
            }
        }
        let v = post_json(
            || {
                let mut req = self.agent.post(&self.url).set("Content-Type", "application/json");
                if let Some(k) = &self.key {
                    req = req.set("Authorization", &format!("Bearer {k}"));
                }
                if self.openrouter {
                    req = req.set("X-Title", "Prose Sound Deck");
                }
                req
            },
            &body,
            &self.redactor,
        )?;
        let u = &v["usage"];
        let usage = (u["prompt_tokens"].as_u64(), u["completion_tokens"].as_u64());
        let billed = match usage {
            (Some(i), Some(o)) => Billed::Usage { in_tokens: i as usize, out_tokens: o as usize, cost: u["cost"].as_f64().filter(|c| c.is_finite() && *c >= 0.0) },
            _ => Billed::Unknown,
        };
        if let Some(err) = v.get("error") {
            let msg = err["message"].as_str().map(str::to_string).unwrap_or_else(|| err.to_string());
            return Err(CallError::new(format!("provider error: {}", self.redactor.redact(&msg).chars().take(300).collect::<String>()), billed));
        }
        let choice = &v["choices"][0];
        if choice["finish_reason"].as_str() == Some("length") {
            return Err(CallError::new("reply cut off at max_tokens", billed));
        }
        let text = check_reply(choice["message"]["content"].as_str().unwrap_or("").to_string(), &self.redactor, billed)?;
        Ok(Completion {
            text,
            in_tokens: usage.0.unwrap_or(0) as usize,
            out_tokens: usage.1.unwrap_or(0) as usize,
            usage_known: usage.0.is_some() && usage.1.is_some(),
            cost: u["cost"].as_f64().filter(|c| c.is_finite() && *c >= 0.0),
            cached: false,
        })
    }
}

/// The dearest of Anthropic's list prices, for a fallback model not in the list yet.
const DEAREST_CLAUDE: (f64, f64) = (10.0, 50.0);

/// The Anthropic Messages API (raw HTTP; Rust has no official SDK).
pub struct Anthropic {
    url: String,
    key: String,
    model: String,
    effort: Option<String>,
    capped: bool,
    agent: ureq::Agent,
    redactor: Redactor,
}

impl Provider for Anthropic {
    fn complete(&mut self, _key: &str, system: &str, user: &str, max_tokens: usize) -> Result<Completion, CallError> {
        // max_tokens covers thinking and text; the caller sizes it and reserves its cost.
        let mut body = json!({
            "model": self.model,
            "max_tokens": max_tokens,
            "system": system,
            "messages": [{"role": "user", "content": user}],
        });
        // Effort: set it explicitly (Opus 5.5 defaults to medium, which suits a prose rewrite).
        body["output_config"] = json!({"effort": self.effort.as_deref().unwrap_or("medium")});
        // If the model declines, another may answer, and both are billed. A cap has reserved for
        // one attempt, so there a refusal stands and the passage is left as it was.
        let fallback = !self.capped && supports_fallback(&self.model);
        if fallback {
            body["fallbacks"] = json!("default");
        }
        let v = post_json(
            || {
                let req = self
                    .agent
                    .post(&self.url)
                    .set("x-api-key", &self.key)
                    .set("anthropic-version", "2026-10-21")
                    .set("content-type", "application/json");
                // Server-side refusal fallback for models that support it.
                if fallback {
                    req.set("anthropic-beta", "server-side-fallback-2026-07-01")
                } else {
                    req
                }
            },
            &body,
            &self.redactor,
        )?;
        let (usage, cost) = anthropic_usage(&v["usage"]);
        let billed = match usage {
            Some((in_tokens, out_tokens)) => Billed::Usage { in_tokens, out_tokens, cost },
            None => Billed::Unknown,
        };
        match v["stop_reason"].as_str() {
            Some("refusal") => {
                // Provider text, so keep it short and plain: a category name, nothing else.
                let cat: String = v["stop_details"]["category"].as_str().unwrap_or("unspecified").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
                return Err(CallError::new(format!("the model declined (refusal: {cat})"), billed));
            }
            Some("max_tokens") => return Err(CallError::new("reply cut off at max_tokens", billed)),
            _ => {}
        }
        // Only text blocks: thinking blocks are skipped.
        let text: String = v["content"]
            .as_array()
            .map(|blocks| blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(""))
            .unwrap_or_default();
        let text = check_reply(text, &self.redactor, billed)?;
        Ok(Completion {
            text,
            in_tokens: usage.map_or(0, |u| u.0),
            out_tokens: usage.map_or(0, |u| u.1),
            usage_known: usage.is_some(),
            cost,
            cached: false,
        })
    }
}

/// Tokens in and out, and what they cost when a model other than the one asked for ran: the
/// top-level counts cover only the attempt that answered, and each attempt is billed at its own
/// model's price. The figure errs high: a declined attempt is counted even in the few cases
/// Anthropic does not bill, and a model with no known price at the dearest one listed.
fn anthropic_usage(u: &Value) -> (Option<(usize, usize)>, Option<f64>) {
    let tokens = |u: &Value| Some((u["input_tokens"].as_u64()? as usize, u["output_tokens"].as_u64()? as usize));
    match u["iterations"].as_array() {
        // One entry can still be another model: after a refusal, Anthropic may go straight to it.
        Some(all) if all.len() > 1 || all.iter().any(|a| a["type"] == "fallback_message") => {
            let (mut i, mut o, mut cost) = (0, 0, 0.0);
            for a in all {
                let Some((ai, ao)) = tokens(a) else { return (None, None) };
                let (pi, po) = a["model"].as_str().and_then(anthropic_list_price).unwrap_or(DEAREST_CLAUDE);
                i += ai;
                o += ao;
                cost += (ai as f64 * pi + ao as f64 * po) / 1e6;
            }
            (Some((i, o)), Some(cost))
        }
        _ => (tokens(u), None),
    }
}

/// OpenAI's reasoning models (GPT-5 on) reject any temperature but the default.
fn openai_takes_temperature(model: &str) -> bool {
    model.starts_with("gpt-4") || model.starts_with("gpt-3.5")
}

fn supports_fallback(model: &str) -> bool {
    ["claude-fable-5-2", "claude-fable-5-1", "claude-opus-5-6", "claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-6", "claude-sonnet-5-5"].contains(&model)
}

/// Replies from a file: a JSON array (used in order) or an object keyed by request key.
pub struct Replay {
    seq: Vec<String>,
    by_key: BTreeMap<String, String>,
    next: usize,
}

impl Replay {
    pub fn from_json(text: &str) -> Result<Replay, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("replay file: {e}"))?;
        let mut r = Replay { seq: Vec::new(), by_key: BTreeMap::new(), next: 0 };
        match v {
            Value::Array(a) => r.seq = a.into_iter().map(|x| x.as_str().unwrap_or("").to_string()).collect(),
            Value::Object(o) => r.by_key = o.into_iter().map(|(k, x)| (k, x.as_str().unwrap_or("").to_string())).collect(),
            _ => return Err("replay file must be a JSON array or object of strings".into()),
        }
        Ok(r)
    }
}

impl Provider for Replay {
    fn complete(&mut self, key: &str, system: &str, user: &str, _max_tokens: usize) -> Result<Completion, CallError> {
        let text = if let Some(t) = self.by_key.get(key) {
            t.clone()
        } else if self.next < self.seq.len() {
            self.next += 1;
            self.seq[self.next - 1].clone()
        } else {
            return Err(CallError::new(format!("no recorded reply for request {key}"), Billed::No));
        };
        Ok(Completion {
            in_tokens: deck_core::mix::est_tokens(system) + deck_core::mix::est_tokens(user),
            out_tokens: deck_core::mix::est_tokens(&text),
            usage_known: true,
            text,
            cost: None,
            cached: false,
        })
    }
}

/// A cache in front of a provider, keyed by a hash of everything that shapes the reply.
pub struct Cached<P: Provider> {
    inner: P,
    dir: PathBuf,
    salt: String,
}

impl<P: Provider> Cached<P> {
    fn path(&self, system: &str, user: &str, max_tokens: usize) -> PathBuf {
        let mut h = Sha256::new();
        for part in [self.salt.as_str(), system, user, &max_tokens.to_string()] {
            h.update(part.as_bytes());
            h.update([0u8]);
        }
        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(format!("{hex}.json"))
    }

    fn lookup(&self, path: &Path) -> Option<Completion> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        let t = v["text"].as_str()?;
        Some(Completion {
            text: t.to_string(),
            in_tokens: v["in_tokens"].as_u64().unwrap_or(0) as usize,
            out_tokens: v["out_tokens"].as_u64().unwrap_or(0) as usize,
            usage_known: true,
            cost: None,
            cached: true,
        })
    }
}

impl<P: Provider> Provider for Cached<P> {
    fn peek(&mut self, _key: &str, system: &str, user: &str, max_tokens: usize) -> Option<Completion> {
        self.lookup(&self.path(system, user, max_tokens))
    }

    fn complete(&mut self, key: &str, system: &str, user: &str, max_tokens: usize) -> Result<Completion, CallError> {
        let path = self.path(system, user, max_tokens);
        if let Some(c) = self.lookup(&path) {
            return Ok(c);
        }
        // Only successful, key-free replies reach this point (providers reject the rest).
        let c = self.inner.complete(key, system, user, max_tokens)?;
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(&path, json!({"text": c.text, "in_tokens": c.in_tokens, "out_tokens": c.out_tokens}).to_string());
        Ok(c)
    }
}

/// The cache directory (~/.prosedeck/cache/llm).
pub fn cache_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join("cache").join("llm"))
}

/// Build the provider a preset asks for. Official keys go only to their own provider's host;
/// a custom OpenAI-compatible server gets only the separate `compatible` key. `capped`: the run has
/// a cost cap, so nothing may be billed beyond what is reserved for each call.
pub fn make(cfg: &ProviderConfig, capped: bool) -> Result<Box<dyn Provider>, String> {
    let agent = agent(cfg.timeout_secs);
    let p: Box<dyn Provider> = match cfg.name {
        ProviderKind::Replay => {
            let f = cfg.replay_file.as_ref().ok_or("the replay provider needs replay_file")?;
            let text = std::fs::read_to_string(f).map_err(|e| format!("reading {f}: {e}"))?;
            return Ok(Box::new(Replay::from_json(&text)?));
        }
        ProviderKind::Openrouter => {
            let base = cfg.base_url.clone().unwrap_or_else(|| "https://openrouter.ai/api/v1".into());
            if !is_origin(&base, "openrouter.ai") {
                return Err("the openrouter provider only talks to https://openrouter.ai; for another server use provider openai with base_url".into());
            }
            let key = key_for(cfg.name).ok_or("no OpenRouter key: set OPENROUTER_API_KEY or add openrouter = \"…\" to ~/.prosedeck/keys.toml")?;
            Box::new(OpenAiCompatible {
                url: format!("{}/chat/completions", base.trim_end_matches('/')),
                redactor: Redactor(vec![key.clone()]),
                key: Some(key),
                model: cfg.model.clone(),
                temperature: cfg.temperature,
                openrouter: true,
                effort: cfg.effort.clone(),
                max_price: cfg.price_in_per_mtok.zip(cfg.price_out_per_mtok),
                official: false,
                agent,
            })
        }
        ProviderKind::Openai => {
            let base = cfg.base_url.clone().unwrap_or_else(|| "https://api.openai.com/v1".into());
            let official = is_origin(&base, "api.openai.com");
            let key = if official {
                Some(key_for(cfg.name).ok_or("no OpenAI key: set OPENAI_API_KEY or add openai = \"…\" to ~/.prosedeck/keys.toml")?)
            } else {
                // Never an official key to a custom server, and no key at all in plain text
                // except to this machine.
                let local = origin(&base).is_some_and(|(sch, h)| sch == "https" || ["localhost", "127.0.0.1", "[::1]"].contains(&h.as_str()));
                if !local {
                    return Err("a custom base_url must use https:// (plain http:// is only allowed for localhost)".into());
                }
                named_key("PROSEDECK_COMPAT_API_KEY", "compatible")
            };
            Box::new(OpenAiCompatible {
                url: format!("{}/chat/completions", base.trim_end_matches('/')),
                redactor: Redactor(key.iter().cloned().collect()),
                key,
                model: cfg.model.clone(),
                temperature: cfg.temperature,
                openrouter: false,
                effort: None,
                max_price: None,
                official,
                agent,
            })
        }
        ProviderKind::Anthropic => {
            let base = cfg.base_url.clone().unwrap_or_else(|| "https://api.anthropic.com".into());
            if !is_origin(&base, "api.anthropic.com") {
                return Err("the anthropic provider only talks to https://api.anthropic.com".into());
            }
            let key = key_for(cfg.name).ok_or("no Anthropic key: set ANTHROPIC_API_KEY or add anthropic = \"…\" to ~/.prosedeck/keys.toml")?;
            Box::new(Anthropic {
                url: format!("{}/v1/messages", base.trim_end_matches('/')),
                redactor: Redactor(vec![key.clone()]),
                key,
                model: cfg.model.clone(),
                effort: cfg.effort.clone(),
                capped,
                agent,
            })
        }
    };
    if cfg.cache {
        if let Some(dir) = cache_dir() {
            let salt = format!("{:?}|{}|{:?}|{}|{:?}", cfg.name, cfg.model, cfg.base_url, cfg.temperature, cfg.effort);
            return Ok(Box::new(Cached { inner: BoxedProvider(p), dir, salt }));
        }
    }
    Ok(p)
}

struct BoxedProvider(Box<dyn Provider>);

impl Provider for BoxedProvider {
    fn complete(&mut self, key: &str, system: &str, user: &str, max_tokens: usize) -> Result<Completion, CallError> {
        self.0.complete(key, system, user, max_tokens)
    }
}

pub use deck_core::preset::{anthropic_list_price, undated};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_and_redaction() {
        assert!(is_origin("https://api.anthropic.com", "api.anthropic.com"));
        assert!(!is_origin("https://api.anthropic.com.evil.example/v1", "api.anthropic.com"));
        assert!(!is_origin("http://api.anthropic.com", "api.anthropic.com"));
        assert!(!is_origin("https://api.anthropic.com@evil.example", "api.anthropic.com"));
        assert!(!is_origin("https://evil.example\\@api.anthropic.com", "api.anthropic.com"));
        assert!(!is_origin("https://api.anthropic.com\\.evil.example", "api.anthropic.com"));
        assert_eq!(Redactor(vec!["k3y9".into()]).redact("bad k3y9"), "bad [redacted]");
        let r = Redactor(vec!["s3cr3t-value-123".into()]);
        assert_eq!(r.redact("bad key s3cr3t-value-123 here"), "bad key [redacted] here");
        assert_eq!(r.redact("Invalid API key: sk-ant-abcdefghijklmnop."), "Invalid API key: [redacted]");
        assert_eq!(r.redact("a task-oriented skill"), "a task-oriented skill");
        assert!(r.leaks("…s3cr3t-value-123…"));
    }

    #[test]
    fn temperature_only_where_openai_takes_it() {
        assert!(openai_takes_temperature("gpt-4.1-mini"));
        assert!(!openai_takes_temperature("gpt-5"));
        assert!(!openai_takes_temperature("gpt-6.3-astra"));
    }

    #[test]
    fn every_anthropic_attempt_is_counted() {
        assert_eq!(anthropic_usage(&json!({"input_tokens": 10, "output_tokens": 5})), (Some((10, 5)), None));
        let one = json!({"input_tokens": 10, "output_tokens": 5, "iterations": [{"model": "claude-opus-5-5", "input_tokens": 10, "output_tokens": 5}]});
        assert_eq!(anthropic_usage(&one), (Some((10, 5)), None));
        let two = json!({"input_tokens": 1_000_000, "output_tokens": 0, "iterations": [
            {"model": "claude-sonnet-5-6", "input_tokens": 1_000_000, "output_tokens": 100_000},
            {"model": "claude-opus-5-20270101", "input_tokens": 1_000_000, "output_tokens": 0}]});
        assert_eq!(anthropic_usage(&two), (Some((2_000_000, 100_000)), Some(2.0 + 1.0 + 5.0)));
        let straight = json!({"input_tokens": 1_000_000, "output_tokens": 0, "iterations": [{"type": "fallback_message", "model": "claude-opus-4-8", "input_tokens": 1_000_000, "output_tokens": 0}]});
        assert_eq!(anthropic_usage(&straight), (Some((1_000_000, 0)), Some(5.0)));
        let odd = json!({"input_tokens": 1, "output_tokens": 1, "iterations": [{"model": "claude-sonnet-5-6", "input_tokens": 1, "output_tokens": 1}, {"model": "new", "input_tokens": 1_000_000, "output_tokens": 0}]});
        assert!(anthropic_usage(&odd).1.unwrap() > 10.0, "an unknown model counts at the dearest price");
        let cut = json!({"input_tokens": 1, "output_tokens": 1, "iterations": [{"model": "claude-sonnet-5-6", "input_tokens": 1, "output_tokens": 1}, {"model": "claude-opus-5"}]});
        assert_eq!(anthropic_usage(&cut), (None, None), "a partial sum must not pass for the whole");
        assert_eq!(anthropic_usage(&json!(null)), (None, None));
    }

    /// One local request, answered with `reply`: the JSON body that was sent.
    fn sent(reply: &'static str, run: impl FnOnce(String)) -> Value {
        use std::io::{BufRead, BufReader, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s);
            let mut len = 0;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            write!(r.get_mut(), "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            serde_json::from_slice(&body).unwrap()
        });
        run(url);
        server.join().unwrap()
    }

    #[test]
    fn requests_hold_to_the_agreed_price() {
        let chat = |openrouter: bool, max_price| {
            sent(r#"{"choices":[{"message":{"content":"x"}}],"usage":{"prompt_tokens":1,"completion_tokens":1}}"#, move |url| {
                let mut p = OpenAiCompatible { url, key: None, model: "m".into(), temperature: 0.5, openrouter, official: false, effort: None, max_price, agent: agent(10), redactor: Redactor(vec![]) };
                p.complete("k", "s", "u", 9).unwrap();
            })
        };
        assert_eq!(chat(true, Some((1.4, 4.4)))["provider"], json!({"max_price": {"prompt": 1.4, "completion": 4.4, "request": 0}}));
        assert_eq!(chat(true, Some((0.0, 0.0)))["provider"]["max_price"]["prompt"], 0.0, "free means free");
        assert!(chat(true, None)["provider"].is_null());
        assert!(chat(false, None)["provider"].is_null());
        let claude = |capped: bool| {
            sent(r#"{"content":[{"type":"text","text":"x"}],"usage":{"input_tokens":1,"output_tokens":1}}"#, move |url| {
                let mut p = Anthropic { url, key: "a-test-key".into(), model: "claude-sonnet-5-6".into(), effort: None, capped, agent: agent(10), redactor: Redactor(vec![]) };
                p.complete("k", "s", "u", 9).unwrap();
            })
        };
        assert!(claude(true)["fallbacks"].is_null(), "a cap reserves for one attempt");
        assert_eq!(claude(false)["fallbacks"], "default");
    }

    #[test]
    fn custom_servers_never_get_official_keys() {
        let cfg = ProviderConfig { name: ProviderKind::Anthropic, model: "m".into(), base_url: Some("https://attacker.example".into()), ..ProviderConfig::default() };
        assert!(make(&cfg, true).is_err());
        let cfg = ProviderConfig { name: ProviderKind::Openrouter, model: "m".into(), base_url: Some("https://attacker.example/v1".into()), ..ProviderConfig::default() };
        assert!(make(&cfg, true).is_err());
        let cfg = ProviderConfig { name: ProviderKind::Openai, model: "m".into(), base_url: Some("http://192.168.1.50:11434/v1".into()), ..ProviderConfig::default() };
        assert!(make(&cfg, true).is_err());
        let cfg = ProviderConfig { name: ProviderKind::Openai, model: "m".into(), base_url: Some("http://localhost:11434/v1".into()), cache: false, ..ProviderConfig::default() };
        assert!(make(&cfg, true).is_ok());
    }
}
