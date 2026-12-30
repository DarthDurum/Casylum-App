//! Anthropic Messages API adapter (raw HTTP; there is no official Rust SDK).

use super::{check, LongContext, Saving, Sse, TurnRequest};
use crate::types::*;
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// Models from the 4.6 generation onward take adaptive thinking and effort.
fn modern(model: &str) -> bool {
    let legacy = ["claude-3", "-4-5", "-4-1", "-4-0", "sonnet-4-2", "opus-4-2", "claude-2"];
    !legacy.iter().any(|p| model.contains(p))
}

/// Older models that take a fixed thinking budget instead of adaptive thinking.
fn budget_thinking(model: &str) -> bool {
    ["claude-3-7", "-4-5", "-4-1", "-4-0", "sonnet-4-2", "opus-4-2", "claude-sonnet-4", "claude-opus-4"].iter().any(|p| model.contains(p))
}

/// Thinking settings for a modern model: (thinking, effort).
/// Fable and Opus 5.5 can't turn thinking off, so "off" means the lowest effort;
/// Sonnet 5.5 turns it off with `between_tools`; the rest accept `disabled`.
fn adaptive(model: &str, level: &str) -> (Value, &'static str) {
    let on = json!({"type": "adaptive", "display": "summarized"});
    // xhigh arrived with Opus 4.7; the 4.6 models top out at high (then max).
    let has_xhigh = !model.contains("-4-6");
    let effort = match level {
        "off" | "low" => "low",
        "medium" => "medium",
        "xhigh" if has_xhigh => "xhigh",
        "max" => "max",
        _ => "high",
    };
    if level != "off" {
        return (on, effort);
    }
    if model.contains("fable") || model.contains("mythos") || model.contains("opus-5-5") {
        (on, "low")
    } else if model.contains("sonnet-5-5") {
        (json!({"type": "between_tools"}), "low")
    } else {
        (json!({"type": "disabled"}), "low")
    }
}

/// Models that support the server-side refusal fallback.
fn supports_fallback(model: &str) -> bool {
    ["claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-5", "claude-fable-5-1", "claude-fable-5-2"]
        .iter()
        .any(|m| model == *m)
}

fn to_wire(messages: &[Message]) -> Vec<Value> {
    use super::safe_id;
    messages
        .iter()
        .filter_map(|m| {
            let content: Vec<Value> = m
                .content
                .iter()
                .filter_map(|b| match b {
                    Block::Text { text } if text.is_empty() => None,
                    Block::Text { text } => Some(json!({"type": "text", "text": text})),
                    // Reasoning from another provider (or a cut-off stream) has no
                    // signature, and the API rejects the request if it's sent back.
                    Block::Thinking { thinking, signature } => match signature.as_deref().filter(|s| !s.is_empty()) {
                        Some(sig) => Some(json!({"type": "thinking", "thinking": thinking, "signature": sig})),
                        None => None,
                    },
                    Block::RedactedThinking { data } => Some(json!({"type": "redacted_thinking", "data": data})),
                    Block::ToolUse { id, name, input, .. } => {
                        let input = if input.is_object() && input.get("__invalid").is_none() { input.clone() } else { json!({}) };
                        Some(json!({"type": "tool_use", "id": safe_id(id), "name": name, "input": input}))
                    }
                    Block::ToolResult { tool_use_id, content, is_error, .. } => {
                        Some(json!({"type": "tool_result", "tool_use_id": safe_id(tool_use_id), "content": content, "is_error": is_error}))
                    }
                    Block::Image { media_type, data, .. } => {
                        Some(json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": data}}))
                    }
                    Block::File { name, text } => Some(json!({"type": "text", "text": file_as_text(name, text)})),
                    Block::Compaction { content } => Some(json!({"type": "compaction", "content": content})),
                    Block::Interrupted { .. } | Block::OutputLimit { .. } => None,
                })
                .collect();
            if content.is_empty() {
                return None;
            }
            Some(json!({"role": if m.role == Role::User { "user" } else { "assistant" }, "content": content}))
        })
        .collect()
}

enum Partial {
    Text(String),
    Thinking { text: String, sig: String },
    Redacted(String),
    Tool { id: String, name: String, json: String },
    Compaction(String),
}

/// Tools that hold the plan and the skill text: never cleared.
const KEEP_TOOLS: [&str; 2] = ["update_plan", "use_skill"];

/// `context_management` edits for long chats, with the beta they need.
fn context_edits(saving: &Saving) -> Option<(Value, &'static str)> {
    let at = saving.long_context_at.max(50_000);
    match saving.long_context {
        LongContext::Off => None,
        // Clearing rewrites the cached prefix, so only clear when it frees
        // enough to pay for the cache write that follows.
        LongContext::ClearTools => Some((
            json!({"edits": [{
                "type": "clear_tool_uses_20250919",
                "trigger": {"type": "input_tokens", "value": at},
                "keep": {"type": "tool_uses", "value": 4},
                "clear_at_least": {"type": "input_tokens", "value": (at / 4).max(20_000)},
                "exclude_tools": KEEP_TOOLS,
            }]}),
            "context-management-2025-06-27",
        )),
        LongContext::Compact => Some((
            json!({"edits": [{"type": "compact_20260112", "trigger": {"type": "input_tokens", "value": at}}]}),
            "compact-2026-01-12",
        )),
    }
}

/// The request body and the betas it needs (`stream` is set by the caller).
fn build(req: &TurnRequest<'_>) -> (Value, Vec<&'static str>) {
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.schema, "eager_input_streaming": true}))
        .collect();

    let mut betas = vec![];
    let mut body = json!({
        "model": req.model,
        "max_tokens": 64000,
        "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
        "messages": to_wire(req.messages),
    });
    if req.saving.cache {
        // Automatic caching: the breakpoint follows the end of the conversation,
        // so each turn reads everything before it from the cache. Together with
        // the system breakpoint this uses 2 of the 4 allowed.
        body["cache_control"] = json!({"type": "ephemeral"});
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    if modern(req.model) {
        let (thinking, effort) = adaptive(req.model, req.thinking);
        body["thinking"] = thinking;
        body["output_config"] = json!({"effort": effort});
        if let Some((edits, beta)) = context_edits(&req.saving) {
            body["context_management"] = edits;
            betas.push(beta);
        }
    } else if budget_thinking(req.model) && req.thinking != "off" {
        // Must stay under max_tokens.
        let budget = match req.thinking {
            "low" => 2048,
            "medium" => 8000,
            "xhigh" => 32000,
            "max" => 48000,
            _ => 16000,
        };
        body["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
    }
    if supports_fallback(req.model) {
        betas.push("server-side-fallback-2026-07-01");
        body["fallbacks"] = json!("default");
    }
    (body, betas)
}

fn base() -> String {
    std::env::var("CASYLUM_ANTHROPIC_BASE").unwrap_or_else(|_| "https://api.anthropic.com".into())
}

fn post(http: &reqwest::Client, key: &str, betas: &[&str]) -> reqwest::RequestBuilder {
    let mut b = http
        .post(format!("{}/v1/messages", base()))
        .header("x-api-key", key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json");
    if !betas.is_empty() {
        b = b.header("anthropic-beta", betas.join(","));
    }
    b
}

// ---- Keeping a chat's cache warm between replies ----
//
// A cache entry lives 5 minutes from the start of the request that wrote or
// last read it. When the user takes longer than that to reply, the next turn
// pays to write the whole conversation again. Resending the last request with
// `max_tokens: 0` just before expiry reads it (a fraction of the input price,
// no output) and restarts the timer. On Fable and Opus 5.5 that is cheaper than
// the 1-hour TTL, whose writes cost twice the input price.

/// A cache entry's lifetime, and how long before it ends we refresh it.
const CACHE_TTL: Duration = Duration::from_secs(300);
const REFRESH_AT: Duration = Duration::from_secs(270);

struct Warm {
    body: Value,
    betas: Vec<&'static str>,
    key: String,
    started: Instant,
    gen: u64,
}

static WARM: LazyLock<Mutex<HashMap<String, Warm>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static GEN: AtomicU64 = AtomicU64::new(1);

fn remember(sid: &str, body: &Value, betas: &[&'static str], key: &str, started: Instant) {
    let mut body = body.clone();
    body["max_tokens"] = json!(0);
    // `max_tokens: 0` can't stream; the server-side fallback is a request
    // option, not part of the cached prompt, so it can go too.
    // Compaction only changes the prompt once it triggers, and a refresh must
    // never trigger one, so it goes too. Tool clearing stays: it shapes the
    // cached prompt.
    if let Some(o) = body.as_object_mut() {
        o.remove("stream");
        o.remove("fallbacks");
        if betas.contains(&"compact-2026-01-12") {
            o.remove("context_management");
        }
    }
    let betas = betas
        .iter()
        .copied()
        .filter(|b| *b != "server-side-fallback-2026-07-01" && *b != "compact-2026-01-12")
        .collect();
    let gen = GEN.fetch_add(1, Ordering::Relaxed);
    WARM.lock().insert(sid.to_string(), Warm { body, betas, key: key.to_string(), started, gen });
}

/// The latest request of a chat that can be kept warm, by generation.
pub fn warm_gen(sid: &str) -> Option<u64> {
    WARM.lock().get(sid).map(|w| w.gen)
}

/// How long to wait before refreshing, or None when the chat has moved on
/// (a newer request) or its cache has already expired.
pub fn next_refresh(sid: &str, gen: u64) -> Option<Duration> {
    let map = WARM.lock();
    let w = map.get(sid).filter(|w| w.gen == gen)?;
    let age = w.started.elapsed();
    (age < CACHE_TTL - Duration::from_secs(10)).then(|| REFRESH_AT.saturating_sub(age))
}

/// Refresh the cache of a chat's latest request. Returns false when there is
/// nothing to refresh any more.
pub async fn keep_warm(http: &reqwest::Client, sid: &str, gen: u64) -> Result<bool> {
    let (body, betas, key) = {
        let map = WARM.lock();
        match map.get(sid).filter(|w| w.gen == gen && w.started.elapsed() < CACHE_TTL) {
            Some(w) => (w.body.clone(), w.betas.clone(), w.key.clone()),
            None => return Ok(false),
        }
    };
    let started = Instant::now();
    let resp = check(post(http, &key, &betas).json(&body).send().await?, "Anthropic").await?;
    let v: Value = resp.json().await?;
    let u = &v["usage"];
    let read = u["cache_read_input_tokens"].as_u64().unwrap_or(0);

    if let Some(w) = WARM.lock().get_mut(sid).filter(|w| w.gen == gen) {
        w.started = started;
    }
    // Nothing read means the entry was gone; keeping on would only pay for writes.
    Ok(read > 0)
}

/// Forget a chat (deleted, or switched off).
pub fn forget(sid: &str) {
    WARM.lock().remove(sid);
}

pub async fn stream(
    http: &reqwest::Client,
    key: &str,
    req: &TurnRequest<'_>,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<Turn> {
    let (mut body, betas) = build(req);
    body["stream"] = json!(true);
    let started = Instant::now();
    let resp = check(post(http, key, &betas).json(&body).send().await?, "Anthropic").await?;
    if req.saving.cache && !req.session_id.is_empty() {
        remember(req.session_id, &body, &betas, key, started);
    }
    let mut sse = Sse::new(resp);

    let mut blocks: Vec<Option<Partial>> = Vec::new();
    let mut usage = Usage::default();
    let mut stop = StopReason::Other;

    while let Some(ev) = sse.next().await? {
        if ev.data.is_empty() {
            continue;
        }
        let v: Value = match serde_json::from_str(&ev.data) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let ty = v["type"].as_str().unwrap_or("");
        match ty {
            "message_start" => {
                let u = &v["message"]["usage"];
                usage.cached_tokens = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
                usage.cache_write_tokens = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                usage.input_tokens = u["input_tokens"].as_u64().unwrap_or(0) + usage.cached_tokens + usage.cache_write_tokens;
            }
            "content_block_start" => {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                while blocks.len() <= idx {
                    blocks.push(None);
                }
                let cb = &v["content_block"];
                blocks[idx] = match cb["type"].as_str().unwrap_or("") {
                    "text" => Some(Partial::Text(cb["text"].as_str().unwrap_or("").to_string())),
                    "thinking" => Some(Partial::Thinking { text: String::new(), sig: String::new() }),
                    "redacted_thinking" => Some(Partial::Redacted(cb["data"].as_str().unwrap_or("").to_string())),
                    "compaction" => Some(Partial::Compaction(cb["content"].as_str().unwrap_or("").to_string())),
                    "tool_use" => {
                        let name = cb["name"].as_str().unwrap_or("").to_string();
                        on_delta(StreamDelta::ToolStarted { name: name.clone() });
                        Some(Partial::Tool { id: cb["id"].as_str().unwrap_or("").to_string(), name, json: String::new() })
                    }
                    _ => None,
                };
            }
            "content_block_delta" => {
                let idx = v["index"].as_u64().unwrap_or(0) as usize;
                let d = &v["delta"];
                if let Some(Some(p)) = blocks.get_mut(idx) {
                    match (p, d["type"].as_str().unwrap_or("")) {
                        (Partial::Text(t), "text_delta") => {
                            let s = d["text"].as_str().unwrap_or("");
                            t.push_str(s);
                            on_delta(StreamDelta::Text(s.to_string()));
                        }
                        (Partial::Thinking { text, .. }, "thinking_delta") => {
                            let s = d["thinking"].as_str().unwrap_or("");
                            text.push_str(s);
                            on_delta(StreamDelta::Thinking(s.to_string()));
                        }
                        (Partial::Thinking { sig, .. }, "signature_delta") => sig.push_str(d["signature"].as_str().unwrap_or("")),
                        (Partial::Tool { json, .. }, "input_json_delta") => json.push_str(d["partial_json"].as_str().unwrap_or("")),
                        (Partial::Compaction(c), "compaction_delta") => c.push_str(d["content"].as_str().unwrap_or("")),
                        _ => {}
                    }
                }
            }
            "message_delta" => {
                if let Some(o) = v["usage"]["output_tokens"].as_u64() {
                    usage.output_tokens = o;
                }
                // A compaction is billed as its own iteration, outside the top-level counts.
                for it in v["usage"]["iterations"].as_array().into_iter().flatten() {
                    if it["type"] == "compaction" {
                        usage.input_tokens += it["input_tokens"].as_u64().unwrap_or(0);
                        usage.output_tokens += it["output_tokens"].as_u64().unwrap_or(0);
                    }
                }
                if let Some(r) = v["delta"]["stop_reason"].as_str() {
                    stop = match r {
                        "end_turn" | "stop_sequence" => StopReason::EndTurn,
                        "tool_use" => StopReason::ToolUse,
                        "max_tokens" => StopReason::MaxTokens,
                        "refusal" => StopReason::Refusal,
                        _ => StopReason::Other,
                    };
                }
            }
            "error" => {
                let msg = v["error"]["message"].as_str().unwrap_or("unknown error");
                return Err(anyhow!("Anthropic stream error: {msg}"));
            }
            _ => {}
        }
    }

    let content = blocks
        .into_iter()
        .flatten()
        .map(|p| match p {
            Partial::Text(text) => Block::Text { text },
            Partial::Thinking { text, sig } => Block::Thinking { thinking: text, signature: Some(sig) },
            Partial::Redacted(data) => Block::RedactedThinking { data },
            Partial::Compaction(content) => Block::Compaction { content },
            Partial::Tool { id, name, json } => {
                // With eager input streaming the API does not validate input,
                // so a broken payload is surfaced to the tool layer as `__invalid`.
                let input = super::parse_tool_input(&json);
                Block::ToolUse { id, name, input, provider_meta: None }
            }
        })
        .filter(|b| !matches!(b, Block::Text { text } | Block::Compaction { content: text } if text.is_empty()))
        .collect::<Vec<_>>();

    // After a compaction the next request starts from the summary, so the
    // entry just written won't be read again.
    if content.iter().any(|b| matches!(b, Block::Compaction { .. })) {
        forget(req.session_id);
    }
    Ok(Turn { content, stop, usage })
}

#[cfg(test)]
mod thinking_tests {
    use super::adaptive;

    #[test]
    fn levels_map_to_effort() {
        assert_eq!(adaptive("claude-opus-5-5", "high").1, "high");
        assert_eq!(adaptive("claude-opus-5-5", "xhigh").1, "xhigh");
        assert_eq!(adaptive("claude-opus-4-6", "xhigh").1, "high");
        assert_eq!(adaptive("claude-sonnet-5-5", "max").1, "max");
    }

    #[test]
    fn off_uses_what_each_model_accepts() {
        assert_eq!(adaptive("claude-fable-5-2", "off").0["type"], "adaptive");
        assert_eq!(adaptive("claude-opus-5-5", "off").0["type"], "adaptive");
        assert_eq!(adaptive("claude-sonnet-5-5", "off").0, serde_json::json!({"type": "between_tools"}));
        assert_eq!(adaptive("claude-opus-4-8", "off").0["type"], "disabled");
        assert_eq!(adaptive("claude-opus-4-8", "off").1, "low");
    }
}

#[cfg(test)]
mod saving_tests {
    use super::*;
    use crate::providers::{LongContext, Saving, TurnRequest};

    fn req<'a>(msgs: &'a [Message], saving: Saving) -> TurnRequest<'a> {
        TurnRequest {
            provider: "anthropic",
            model: "claude-fable-5-2",
            system: "sys",
            messages: msgs,
            tools: &[],
            api_key: None,
            base_url: None,
            thinking: "high",
            session_id: "s",
            saving,
        }
    }

    #[test]
    fn caches_the_conversation_when_on() {
        let msgs = [Message::user_text("hi")];
        let (on, _) = build(&req(&msgs, Saving { cache: true, ..Default::default() }));
        assert_eq!(on["cache_control"], json!({"type": "ephemeral"}));
        let (off, _) = build(&req(&msgs, Saving::default()));
        assert!(off.get("cache_control").is_none());
        // The system prompt is cached either way.
        assert_eq!(off["system"][0]["cache_control"], json!({"type": "ephemeral"}));
    }

    #[test]
    fn long_context_modes() {
        let msgs = [Message::user_text("hi")];
        let (b, betas) = build(&req(&msgs, Saving { cache: true, long_context: LongContext::Compact, long_context_at: 10 }));
        assert_eq!(b["context_management"]["edits"][0]["type"], "compact_20260112");
        assert_eq!(b["context_management"]["edits"][0]["trigger"]["value"], 50_000);
        assert!(betas.contains(&"compact-2026-01-12"));

        let (b, betas) = build(&req(&msgs, Saving { cache: true, long_context: LongContext::ClearTools, long_context_at: 150_000 }));
        let e = &b["context_management"]["edits"][0];
        assert_eq!(e["type"], "clear_tool_uses_20250919");
        assert_eq!(e["trigger"]["value"], 150_000);
        assert_eq!(e["exclude_tools"], json!(["update_plan", "use_skill"]));
        assert!(betas.contains(&"context-management-2025-06-27"));

        let (b, _) = build(&req(&msgs, Saving::default()));
        assert!(b.get("context_management").is_none());
    }

    #[test]
    fn refresh_resends_the_same_prompt_without_output() {
        let msgs = [Message::user_text("hi")];
        let (mut body, betas) = build(&req(&msgs, Saving { cache: true, long_context: LongContext::Compact, long_context_at: 100_000 }));
        body["stream"] = json!(true);
        remember("t1", &body, &betas, "k", Instant::now());
        let gen = warm_gen("t1").unwrap();
        let map = WARM.lock();
        let w = map.get("t1").unwrap();
        assert_eq!(w.body["max_tokens"], 0);
        assert!(w.body.get("stream").is_none());
        assert!(w.body.get("fallbacks").is_none());
        assert!(w.body.get("context_management").is_none());
        assert_eq!(w.body["messages"], body["messages"]);
        assert_eq!(w.body["system"], body["system"]);
        assert!(w.betas.is_empty());
        drop(map);
        assert!(next_refresh("t1", gen).unwrap() <= REFRESH_AT);
        assert!(next_refresh("t1", gen + 1).is_none());
        forget("t1");
        assert!(warm_gen("t1").is_none());
    }

    #[test]
    fn compaction_blocks_go_back_as_sent() {
        let msgs = [
            Message::user_text("hi"),
            Message { role: Role::Assistant, content: vec![Block::Compaction { content: "summary".into() }, Block::Text { text: "ok".into() }] },
        ];
        let w = to_wire(&msgs);
        assert_eq!(w[1]["content"][0], json!({"type": "compaction", "content": "summary"}));
    }
}
