//! Request cost and context windows for the usage shown in each chat's header.
//!
//! Prices come from the models.dev catalog (per provider and model, with
//! cache prices, long-context tiers and time-of-day pricing such as
//! DeepSeek's peak hours), downloaded at most once a day and kept on disk.
//! A small built-in table covers Claude models when the catalog can't be
//! reached. A cost the provider reports itself (OpenRouter) wins over both.

use crate::types::Usage;
use chrono::{DateTime, Datelike, Timelike, Utc};
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

const CATALOG_URLS: [&str; 2] = ["https://models.dev/experimental/v2.0/api.json", "https://models.dev/api.json"];
const REFRESH: Duration = Duration::from_secs(24 * 3600);
const RETRY: Duration = Duration::from_secs(15 * 60);

/// What we keep of a catalog model: its `cost` object and context window.
#[derive(Clone, Debug, Default)]
struct Entry {
    cost: Value,
    context: Option<u64>,
}

#[derive(Default)]
struct Catalog {
    /// provider id → model id (lowercase) → entry.
    providers: HashMap<String, HashMap<String, Entry>>,
    loaded: bool,
    last_try: Option<std::time::Instant>,
}

static CATALOG: LazyLock<Mutex<Catalog>> = LazyLock::new(|| Mutex::new(Catalog::default()));

fn cache_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("prices.json")
}

/// Keep only what pricing needs from a downloaded catalog.
fn slim(raw: &Value) -> Value {
    let mut out = Map::new();
    for (pid, p) in raw.as_object().into_iter().flatten() {
        // Models keyed by id, or a list of objects that carry their id.
        let models: Vec<(String, &Value)> = match p.get("models") {
            Some(Value::Object(o)) => o.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Some(Value::Array(a)) => a.iter().filter_map(|m| Some((m["id"].as_str()?.to_string(), m))).collect(),
            _ => continue,
        };
        let mut ms = Map::new();
        for (mid, m) in models {
            let cost = m.get("cost").cloned().unwrap_or(Value::Null);
            let context = m.pointer("/limit/context").cloned().unwrap_or(Value::Null);
            if cost.is_null() && context.is_null() {
                continue;
            }
            ms.insert(mid.to_ascii_lowercase(), json!({"cost": cost, "context": context}));
        }
        out.insert(pid.to_ascii_lowercase(), Value::Object(ms));
    }
    Value::Object(out)
}

/// Whether Casylum can read most of a catalog's prices. The v2 catalog's
/// shape is still experimental; if it changes, the v1 one is used instead.
fn usable(slimmed: &Value) -> bool {
    let ctx = Ctx { now: Utc::now(), context: 0 };
    let (mut priced, mut read) = (0usize, 0usize);
    for ms in slimmed.as_object().into_iter().flat_map(|o| o.values()) {
        for e in ms.as_object().into_iter().flat_map(|o| o.values()) {
            if e["cost"].is_object() {
                priced += 1;
                read += usize::from(rates_from(&e["cost"], &ctx, false).is_some());
            }
        }
    }
    priced > 0 && read * 2 >= priced
}

fn install(slimmed: &Value) {
    let mut providers = HashMap::new();
    for (pid, ms) in slimmed.as_object().into_iter().flatten() {
        let mut map = HashMap::new();
        for (mid, e) in ms.as_object().into_iter().flatten() {
            map.insert(mid.clone(), Entry { cost: e["cost"].clone(), context: e["context"].as_u64() });
        }
        providers.insert(pid.clone(), map);
    }
    let mut c = CATALOG.lock();
    c.providers = providers;
    c.loaded = true;
}

/// Load the catalog from disk, and download a fresh one when it is a day old.
/// Cheap to call often: it does nothing while the catalog is fresh, and waits
/// 15 minutes between failed downloads.
pub async fn ensure(http: &reqwest::Client) {
    let path = cache_path();
    let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
    {
        let loaded = CATALOG.lock().loaded;
        if !loaded {
            if let Some(v) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                install(&v);
            }
        }
        let c = CATALOG.lock();
        let fresh = c.loaded && age.map(|a| a < REFRESH).unwrap_or(false);
        let waiting = c.last_try.map(|t| t.elapsed() < RETRY).unwrap_or(false);
        if fresh || waiting {
            return;
        }
    }
    CATALOG.lock().last_try = Some(std::time::Instant::now());
    for url in CATALOG_URLS {
        let got = async {
            let r = http.get(url).timeout(Duration::from_secs(30)).send().await.ok()?;
            if !r.status().is_success() {
                return None;
            }
            r.json::<Value>().await.ok()
        }
        .await;
        if let Some(raw) = got {
            let s = slim(&raw);
            if !usable(&s) {
                continue;
            }
            install(&s);
            if let Ok(bytes) = serde_json::to_vec(&s) {
                let tmp = path.with_extension("json.tmp");
                if std::fs::write(&tmp, bytes).is_ok() {
                    let _ = std::fs::rename(tmp, &path);
                }
            }
            return;
        }
    }
}

/// Casylum provider ids that models.dev spells differently.
fn catalog_ids(provider: &str) -> Vec<&str> {
    let alias: &[(&str, &[&str])] = &[
        ("gemini", &["google"]),
        ("together", &["togetherai", "together"]),
        ("fireworks", &["fireworks-ai", "fireworks"]),
        ("moonshot", &["moonshotai", "moonshot"]),
        ("qwen", &["alibaba", "qwen"]),
        ("zai", &["zai", "zhipuai"]),
        ("siliconflow-cn", &["siliconflow-cn", "siliconflow"]),
        ("inference-net", &["inference", "inference-net"]),
    ];
    alias.iter().find(|(id, _)| *id == provider).map(|(_, v)| v.to_vec()).unwrap_or_else(|| vec![provider])
}

/// The labs whose own prices stand in when a host isn't in the catalog.
const LABS: [&str; 10] = ["anthropic", "openai", "google", "deepseek", "mistral", "xai", "moonshotai", "alibaba", "zai", "meta"];

fn lookup(provider: &str, model: &str) -> Option<Entry> {
    let c = CATALOG.lock();
    if !c.loaded {
        return None;
    }
    let m = model.to_ascii_lowercase();
    let short = m.rsplit('/').next().unwrap_or(&m).to_string();
    let get = |pid: &str, mid: &str| c.providers.get(pid).and_then(|ms| ms.get(mid)).cloned();
    // The host's own price first: that's what the bill follows.
    for pid in catalog_ids(provider) {
        if let Some(e) = get(pid, &m).or_else(|| get(pid, &short)) {
            return Some(e);
        }
    }
    // "anthropic/claude-…" on a gateway the catalog doesn't list: the lab's price.
    if let Some((lab, rest)) = m.split_once('/') {
        if let Some(e) = get(lab, rest) {
            return Some(e);
        }
    }
    LABS.iter().find_map(|lab| get(lab, &short))
}

/// Built-in Claude prices (USD per million: input, output, cache read), used
/// when the catalog isn't available. A 5-minute cache write is 1.25× input.
fn builtin(model: &str) -> Option<(f64, f64, f64)> {
    let m = model.rsplit('/').next().unwrap_or(model);
    let table: [(&str, (f64, f64, f64)); 15] = [
        ("claude-fable-5-2", (8.0, 40.0, 0.20)),
        ("claude-mythos-5-2", (8.0, 40.0, 0.20)),
        ("claude-fable-5-1", (10.0, 50.0, 0.25)),
        ("claude-mythos-5-1", (10.0, 50.0, 0.25)),
        ("claude-fable-5", (10.0, 50.0, 1.0)),
        ("claude-opus-5-5", (4.0, 20.0, 0.20)),
        ("claude-opus-5", (5.0, 25.0, 0.50)),
        ("claude-opus-4", (5.0, 25.0, 0.50)),
        ("claude-sonnet-5-5", (2.0, 10.0, 0.10)),
        ("claude-sonnet-5", (2.0, 10.0, 0.20)),
        ("claude-sonnet-4", (3.0, 15.0, 0.30)),
        ("claude-haiku-5-5", (0.10, 0.50, 0.01)),
        ("claude-haiku-4", (1.0, 5.0, 0.10)),
        ("claude-3", (3.0, 15.0, 0.30)),
        ("claude-", (5.0, 25.0, 0.50)),
    ];
    // Longest matching prefix wins, so "claude-opus-5-5" beats "claude-opus-5".
    table.iter().filter(|(p, _)| m.starts_with(p)).max_by_key(|(p, _)| p.len()).map(|(_, v)| *v)
}

/// The moment and the request a price condition is checked against.
struct Ctx {
    now: DateTime<Utc>,
    /// Prompt size in tokens, for long-context tiers.
    context: u64,
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// Compare a request value with one condition (`{"gte": "06:00"}` …).
fn check(cond: &Value, actual: &Value) -> bool {
    let Some((op, want)) = cond.as_object().and_then(|o| o.iter().next()) else { return false };
    let cmp = |a: &Value, b: &Value| -> Option<std::cmp::Ordering> {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64()?.partial_cmp(&y.as_f64()?),
            (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
            _ => None,
        }
    };
    use std::cmp::Ordering::*;
    match op.as_str() {
        "equals" => actual == want,
        "in" => want.as_array().map(|a| a.contains(actual)).unwrap_or(false),
        "gt" => cmp(actual, want) == Some(Greater),
        "gte" => matches!(cmp(actual, want), Some(Greater | Equal)),
        "lt" => cmp(actual, want) == Some(Less),
        "lte" => matches!(cmp(actual, want), Some(Less | Equal)),
        _ => false,
    }
}

/// Does a `when` clause hold? Conditions we can't know (batch, service tier,
/// region, a public holiday…) count as not met, so only the plain price and
/// what really applies (time of day, prompt size) is used.
fn holds(when: &Value, ctx: &Ctx) -> bool {
    let Some(o) = when.as_object() else { return false };
    o.iter().all(|(k, v)| match k.as_str() {
        "all" => v.as_array().map(|a| a.iter().all(|w| holds(w, ctx))).unwrap_or(false),
        "any" => v.as_array().map(|a| a.iter().any(|w| holds(w, ctx))).unwrap_or(false),
        "not" => !holds(v, ctx),
        "context" => check(v, &json!(ctx.context)),
        "utc_days" => {
            let d = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"][ctx.now.weekday().num_days_from_monday() as usize];
            check(v, &json!(d))
        }
        "utc_hours" => check(v, &json!(format!("{:02}:{:02}", ctx.now.hour(), ctx.now.minute()))),
        "date" => check(v, &json!(ctx.now.format("%Y-%m-%d").to_string())),
        _ => false,
    })
}

/// A multiplier's factor for one price, by its path (["text","input","cache","read"]).
fn factor_at(f: &Value, path: &[&str]) -> f64 {
    let mut cur = f;
    for key in path {
        if let Some(n) = num(cur) {
            return n;
        }
        match cur.get(*key) {
            Some(next) => cur = next,
            None => return 1.0,
        }
    }
    num(cur).unwrap_or(1.0)
}

/// Per-million prices for one request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub output: f64,
    /// A time-of-day or other multiplier applied (e.g. peak hours).
    pub surcharged: bool,
}

fn write_price(v: &Value) -> Option<f64> {
    // A number, or prices by TTL ({"5m": 10, "1h": 16}): Casylum writes 5-minute entries.
    num(v).or_else(|| v.get("5m").and_then(num)).or_else(|| v.as_object().and_then(|o| o.values().find_map(num)))
}

/// Read a catalog `cost` object (v2 nested form, or the v1 flat form).
fn rates_from(cost: &Value, ctx: &Ctx, anthropic_style: bool) -> Option<Rates> {
    let default_write = |input: f64| if anthropic_style { input * 1.25 } else { input };
    let mut r = if let Some(text) = cost.get("text") {
        let inp = &text["input"];
        let out = &text["output"];
        let mut input = num(&inp["price"])?;
        let mut output = num(&out["price"])?;
        let cache = |c: &Value, which: &str| c.get("cache").and_then(|x| x.get(which).or_else(|| x.pointer(&format!("/explicit/{which}")))).cloned();
        let mut read = cache(inp, "read").as_ref().and_then(num);
        let mut write = cache(inp, "write").as_ref().and_then(write_price);
        for o in inp["overrides"].as_array().into_iter().flatten() {
            if holds(&o["when"], ctx) {
                input = num(&o["price"]).unwrap_or(input);
                if let Some(c) = o.get("cache") {
                    read = c.get("read").and_then(num).or(read);
                    write = c.get("write").and_then(write_price).or(write);
                }
            }
        }
        for o in out["overrides"].as_array().into_iter().flatten() {
            if holds(&o["when"], ctx) {
                output = num(&o["price"]).unwrap_or(output);
            }
        }
        Rates { input, cache_read: read.unwrap_or(input), cache_write: write.unwrap_or(default_write(input)), output, surcharged: false }
    } else {
        // v1: flat prices, long-context tiers as `tiers` or `context_over_200k`.
        let mut c = cost.clone();
        let mut best = 0u64;
        for t in cost["tiers"].as_array().into_iter().flatten() {
            let size = t.pointer("/tier/size").and_then(|s| s.as_u64()).unwrap_or(u64::MAX);
            if ctx.context > size && size >= best {
                best = size;
                c = t.clone();
            }
        }
        if best == 0 && ctx.context > 200_000 && cost["context_over_200k"].is_object() {
            c = cost["context_over_200k"].clone();
        }
        let input = num(&c["input"])?;
        Rates {
            input,
            cache_read: num(&c["cache_read"]).unwrap_or(input),
            cache_write: num(&c["cache_write"]).unwrap_or(default_write(input)),
            output: num(&c["output"])?,
            surcharged: false,
        }
    };
    for m in cost["multipliers"].as_array().into_iter().flatten() {
        if !holds(&m["when"], ctx) {
            continue;
        }
        let f = &m["factor"];
        r.input *= factor_at(f, &["text", "input", "price"]);
        r.cache_read *= factor_at(f, &["text", "input", "cache", "read"]);
        r.cache_write *= factor_at(f, &["text", "input", "cache", "write"]);
        r.output *= factor_at(f, &["text", "output", "price"]);
        r.surcharged = true;
    }
    Some(r)
}

fn rates_at(provider: &str, model: &str, ctx: &Ctx) -> Option<Rates> {
    let claude = model.rsplit('/').next().unwrap_or(model).starts_with("claude-");
    if let Some(r) = lookup(provider, model).and_then(|e| rates_from(&e.cost, ctx, claude)) {
        return Some(r);
    }
    builtin(model).map(|(i, o, r)| Rates { input: i, cache_read: r, cache_write: i * 1.25, output: o, surcharged: false })
}

/// Local servers bill nothing.
pub fn is_free(provider: &str) -> bool {
    matches!(provider, "ollama" | "lmstudio" | "llamacpp" | "vllm" | "localai" | "jan")
}

/// The cost in USD of one request and whether a surcharge (peak hours…)
/// applied, or None when its price is unknown. A cost the provider reported
/// (`usage.cost_usd > 0`) is kept as is.
pub fn cost(provider: &str, model: &str, u: &Usage) -> Option<(f64, bool)> {
    cost_at(provider, model, u, Utc::now())
}

fn cost_at(provider: &str, model: &str, u: &Usage, now: DateTime<Utc>) -> Option<(f64, bool)> {
    if u.cost_usd > 0.0 {
        return Some((u.cost_usd, false));
    }
    if is_free(provider) {
        return Some((0.0, false));
    }
    let r = rates_at(provider, model, &Ctx { now, context: u.input_tokens })?;
    let fresh = u.input_tokens.saturating_sub(u.cached_tokens + u.cache_write_tokens);
    let usd = (fresh as f64 * r.input
        + u.cache_write_tokens as f64 * r.cache_write
        + u.cached_tokens as f64 * r.cache_read
        + u.output_tokens as f64 * r.output)
        / 1_000_000.0;
    Some((usd, r.surcharged))
}

/// The context window, in tokens, when it is known.
pub fn context_window(provider: &str, model: &str) -> Option<u64> {
    if let Some(n) = lookup(provider, model).and_then(|e| e.context) {
        return Some(n);
    }
    let m = model.rsplit('/').next().unwrap_or(model).to_ascii_lowercase();
    if m.starts_with("claude-") {
        // 1M from the 4.6 generation on; earlier models and Haiku 4.5 have 200K.
        let small = ["claude-3", "haiku-4", "-4-5", "-4-1", "-4-0", "sonnet-4-2", "opus-4-2"];
        return Some(if small.iter().any(|p| m.contains(p)) || m == "claude-sonnet-4" || m == "claude-opus-4" { 200_000 } else { 1_000_000 });
    }
    if m.starts_with("gemini-") {
        return Some(1_048_576);
    }
    if m.starts_with("gpt-5") {
        return Some(400_000);
    }
    if m.starts_with("gpt-4.1") {
        return Some(1_047_576);
    }
    if m.starts_with("gpt-4o") {
        return Some(128_000);
    }
    if m.starts_with("o3") || m.starts_with("o4") {
        return Some(200_000);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn ctx(y: i32, mo: u32, d: u32, h: u32, mi: u32, context: u64) -> Ctx {
        Ctx { now: Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap(), context }
    }

    /// DeepSeek V4 Pro as models.dev lists it: off-peak base, ×2 at weekday peak.
    fn deepseek() -> Value {
        json!({
            "text": {"input": {"price": 0.66, "cache": {"read": 0.022}}, "output": {"price": 1.98}},
            "multipliers": [{
                "when": {
                    "utc_days": {"in": ["mon", "tue", "wed", "thu", "fri"]},
                    "not": {"holiday": {"equals": "CN"}},
                    "any": [
                        {"all": [{"utc_hours": {"gte": "01:00"}}, {"utc_hours": {"lt": "04:00"}}]},
                        {"all": [{"utc_hours": {"gte": "06:00"}}, {"utc_hours": {"lt": "10:00"}}]}
                    ]
                },
                "factor": 2
            }]
        })
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn peak_hours_double_deepseek() {
        // Friday 2026-12-04 07:30 UTC: peak.
        let r = rates_from(&deepseek(), &ctx(2026, 12, 4, 7, 30, 1000), false).unwrap();
        assert!(close(r.input, 1.32) && close(r.output, 3.96) && close(r.cache_read, 0.044));
        assert!(r.surcharged);
        // 10:00 sharp is off-peak again; so is Saturday.
        let r = rates_from(&deepseek(), &ctx(2026, 12, 4, 10, 0, 1000), false).unwrap();
        assert!(close(r.input, 0.66) && !r.surcharged);
        let r = rates_from(&deepseek(), &ctx(2026, 12, 5, 7, 30, 1000), false).unwrap();
        assert!(close(r.output, 1.98));
    }

    #[test]
    fn unknown_conditions_dont_apply() {
        let cost = json!({
            "text": {"input": {"price": 8, "cache": {"read": 0.2, "write": {"5m": 10, "1h": 16}}}, "output": {"price": 40}},
            "multipliers": [{"when": {"batch": {"equals": true}}, "factor": {"text": 0.5}}]
        });
        let r = rates_from(&cost, &ctx(2026, 12, 4, 7, 0, 1000), true).unwrap();
        assert_eq!((r.input, r.cache_read, r.cache_write, r.output), (8.0, 0.2, 10.0, 40.0));
    }

    #[test]
    fn long_context_overrides() {
        let v2 = json!({"text": {
            "input": {"price": 1.25, "cache": {"read": 0.125}, "overrides": [{"when": {"context": {"gt": 272000}}, "price": 2.5}]},
            "output": {"price": 10}
        }});
        assert_eq!(rates_from(&v2, &ctx(2026, 1, 1, 0, 0, 100_000), false).unwrap().input, 1.25);
        assert_eq!(rates_from(&v2, &ctx(2026, 1, 1, 0, 0, 300_000), false).unwrap().input, 2.5);
        let v1 = json!({"input": 1.25, "output": 10, "cache_read": 0.125, "context_over_200k": {"input": 2.5, "output": 15}});
        assert_eq!(rates_from(&v1, &ctx(2026, 1, 1, 0, 0, 300_000), false).unwrap().output, 15.0);
        assert_eq!(rates_from(&v1, &ctx(2026, 1, 1, 0, 0, 1_000), false).unwrap().output, 10.0);
    }

    #[test]
    fn nested_factors() {
        let f = json!({"text": {"input": {"price": 0.5}, "output": 0.5}});
        assert_eq!(factor_at(&f, &["text", "input", "price"]), 0.5);
        assert_eq!(factor_at(&f, &["text", "input", "cache", "read"]), 1.0);
        assert_eq!(factor_at(&f, &["text", "output", "price"]), 0.5);
        assert_eq!(factor_at(&json!(2), &["text", "input", "price"]), 2.0);
    }

    // One test touches the shared catalog, so the lookups run in order in it.
    #[test]
    fn catalog_lookup_builtin_and_reported_cost() {
        let u = Usage { input_tokens: 2_000_000, cached_tokens: 1_000_000, output_tokens: 1_000_000, ..Default::default() };
        let t = Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap();
        // Without a catalog: 1M fresh × 8 + 1M read × 0.2 + 1M out × 40.
        let (c, _) = cost_at("anthropic", "claude-fable-5-2", &u, t).unwrap();
        assert!(close(c, 48.2), "{c}");
        let reported = Usage { cost_usd: 0.42, ..u.clone() };
        assert_eq!(cost_at("openrouter", "x/y", &reported, t), Some((0.42, false)));
        assert_eq!(cost_at("ollama", "llama3", &u, t), Some((0.0, false)));
        assert_eq!(cost_at("somehost", "unknown-model", &u, t), None);

        let raw = json!({
            "google": {"name": "Google", "models": {"gemini-3-pro": {"cost": {"input": 2, "output": 12}, "limit": {"context": 1048576}}}},
            "anthropic": {"models": {"claude-opus-5-5": {"cost": {"input": 4, "output": 20, "cache_read": 0.2, "cache_write": 5}, "limit": {"context": 1000000}}}},
            "deepseek": {"models": {"deepseek-v4-pro": {"cost": deepseek(), "limit": {"context": 1048576}}}}
        });
        assert!(usable(&slim(&raw)));
        assert!(!usable(&slim(&json!({"x": {"models": {"m": {"cost": {"weird": 1}}}}}))));
        install(&slim(&raw));
        assert_eq!(context_window("gemini", "gemini-3-pro"), Some(1_048_576));
        let g = Usage { input_tokens: 1_000_000, output_tokens: 1_000_000, ..Default::default() };
        assert_eq!(cost_at("gemini", "gemini-3-pro", &g, t), Some((14.0, false)));
        // A gateway the catalog doesn't list falls back to the lab's price.
        assert!(lookup("somegateway", "anthropic/claude-opus-5-5").is_some());
        assert!(lookup("somegateway", "claude-opus-5-5").is_some());
        // DeepSeek at peak (Friday 07:00 UTC) costs twice off-peak (12:00).
        let peak = Utc.with_ymd_and_hms(2026, 12, 4, 7, 0, 0).unwrap();
        let (p, sur) = cost_at("deepseek", "deepseek-v4-pro", &g, peak).unwrap();
        let (o, _) = cost_at("deepseek", "deepseek-v4-pro", &g, t).unwrap();
        assert!(sur && close(p, 2.0 * o));
    }
}
