//! OpenAI Chat Completions adapter. Also used for OpenRouter, Groq, Mistral,
//! DeepSeek and every other OpenAI-compatible provider or local server.

use super::{check, error_message, Sse, TurnRequest};
use crate::types::*;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Mistral only takes tool call ids of exactly nine letters and digits, so ids
/// from another provider (or its own, after a model switch) are mapped to one.
fn wire_id(provider: &str, id: &str) -> String {
    if provider != "mistral" || (id.len() == 9 && id.chars().all(|c| c.is_ascii_alphanumeric())) {
        return id.to_string();
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    let mut n = h.finish();
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    (0..9).map(|_| { let c = A[(n % 62) as usize] as char; n /= 62; c }).collect()
}

/// Whether the reasoning that led to a tool call is sent back with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Echo {
    /// Hosted APIs that don't take it, or keep it themselves.
    No,
    /// DeepSeek and Kimi reject the request without it.
    All,
    /// Servers the user runs. Their chat templates write an empty thinking
    /// block before each call when it is missing, so the model sees no trace
    /// of what it had worked out and plans from the prompt again each step.
    /// Reasoning from before the current message is left out: templates drop
    /// it, and LM Studio, which doesn't, would only fill up the context.
    CurrentRun,
}

fn echo(provider: &str, base: &str) -> Echo {
    if matches!(provider, "deepseek" | "moonshot") {
        Echo::All
    } else if super::is_local(provider) || local_address(base) {
        Echo::CurrentRun
    } else {
        Echo::No
    }
}

/// An address on this computer or the local network, for servers added as a
/// custom provider.
fn local_address(base: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base) else { return false };
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_unspecified(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        Err(_) => host == "localhost" || host.ends_with(".local"),
    }
}

/// Where the current run starts: after the last user message without tool
/// results. One that has both (a message sent after stopping a tool) goes on
/// with the same work.
fn run_start(messages: &[Message]) -> usize {
    messages
        .iter()
        .rposition(|m| m.role == Role::User && !m.content.iter().any(|b| matches!(b, Block::ToolResult { .. })))
        .map_or(0, |i| i + 1)
}

fn to_wire(system: &str, messages: &[Message], provider: &str, model: &str, echo: Echo) -> Vec<Value> {
    let mut out = vec![json!({"role": "system", "content": system})];
    let current = run_start(messages);
    for (i, m) in messages.iter().enumerate() {
        match m.role {
            Role::User => {
                // Tool results become separate `tool` messages; text stays as a user message.
                let mut text = String::new();
                let mut images = vec![];
                let push_text = |t: &str, text: &mut String| {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(t);
                };
                for b in &m.content {
                    match b {
                        Block::ToolResult { tool_use_id, content, .. } => {
                            out.push(json!({"role": "tool", "tool_call_id": wire_id(provider, tool_use_id), "content": content}));
                        }
                        Block::Text { text: t } => push_text(t, &mut text),
                        Block::File { name, text: t } => push_text(&file_as_text(name, t), &mut text),
                        Block::Image { media_type, data, .. } => images.push(json!({
                            "type": "image_url",
                            "image_url": {"url": format!("data:{media_type};base64,{data}")}
                        })),
                        _ => {}
                    }
                }
                if !images.is_empty() {
                    // Images need the multi-part content form.
                    let mut parts = vec![];
                    if !text.is_empty() {
                        parts.push(json!({"type": "text", "text": text}));
                    }
                    parts.extend(images);
                    out.push(json!({"role": "user", "content": parts}));
                } else if !text.is_empty() {
                    out.push(json!({"role": "user", "content": text}));
                }
            }
            Role::Assistant => {
                let mut text = String::new();
                let mut reasoning = String::new();
                let mut calls = vec![];
                for b in &m.content {
                    match b {
                        Block::Text { text: t } => text.push_str(t),
                        Block::Thinking { thinking, .. } => reasoning.push_str(thinking),
                        Block::ToolUse { id, name, input, .. } => calls.push(json!({
                            "id": wire_id(provider, id),
                            "type": "function",
                            "function": {"name": name, "arguments": input.to_string()}
                        })),
                        _ => {}
                    }
                }
                // A reply that was only reasoning has nothing to send, and most
                // servers reject an assistant message with neither content nor calls.
                if text.is_empty() && calls.is_empty() {
                    continue;
                }
                let mut msg = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
                if !calls.is_empty() {
                    if !reasoning.is_empty() {
                        match echo {
                            Echo::All => msg["reasoning_content"] = json!(reasoning),
                            // gpt-oss's template refuses a call with both text and reasoning.
                            Echo::CurrentRun if i >= current && (text.is_empty() || !bare(model).starts_with("gpt-oss")) => {
                                // llama.cpp and chat templates read `reasoning_content`,
                                // Ollama and newer vLLM read `reasoning`; each ignores the other.
                                msg["reasoning_content"] = json!(reasoning);
                                msg["reasoning"] = json!(reasoning);
                            }
                            _ => {}
                        }
                    }
                    msg["tool_calls"] = json!(calls);
                }
                out.push(msg);
            }
        }
    }
    out
}

/// Remove sent-back reasoning from a request; false if it had none.
fn strip_reasoning(body: &mut Value) -> bool {
    let mut found = false;
    for m in body["messages"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        for field in ["reasoning_content", "reasoning"] {
            found |= m.remove(field).is_some();
        }
    }
    found
}

/// Maps streamed tool-call chunks to calls. Most servers number calls with
/// `index`; some leave it out, or number every call 0 and tell them apart
/// only by id, which would otherwise glue two calls' arguments together.
#[derive(Default)]
struct Slots {
    remap: std::collections::HashMap<u64, u64>,
    last: Option<u64>,
}

impl Slots {
    fn slot(&mut self, index: Option<u64>, id: Option<&str>, calls: &BTreeMap<u64, CallAcc>) -> u64 {
        let base = match index {
            Some(i) => self.remap.get(&i).copied().unwrap_or(i),
            None => self.last.unwrap_or(0),
        };
        let taken = id.is_some_and(|id| calls.get(&base).is_some_and(|a| !a.id.is_empty() && a.id != id));
        let slot = if taken { calls.keys().max().map_or(0, |k| k + 1) } else { base };
        if let Some(i) = index {
            self.remap.insert(i, slot);
        }
        self.last = Some(slot);
        slot
    }
}

#[derive(Default)]
struct CallAcc {
    id: String,
    name: String,
    args: String,
}

pub async fn stream(
    http: &reqwest::Client,
    base: &str,
    key: Option<&str>,
    is_openai: bool,
    req: &TurnRequest<'_>,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<Turn> {
    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.schema}}))
        .collect();
    let echo = echo(req.provider, base);
    let mut body = json!({
        "model": req.model,
        "messages": to_wire(req.system, req.messages, req.provider, req.model, echo),
        "stream": true,
    });
    // Mistral and Cohere reject fields they don't know; they send usage anyway.
    if !matches!(req.provider, "mistral" | "cohere") {
        body["stream_options"] = json!({"include_usage": true});
    }
    // OpenRouter reports what the request cost; Casylum shows that instead of an estimate.
    if req.provider == "openrouter" {
        body["usage"] = json!({"include": true});
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    if is_openai {
        body["max_completion_tokens"] = json!(32000);
    }
    apply_reasoning(&mut body, req.provider, base, is_openai, req.model, req.thinking);

    let send = |body: &Value| {
        let mut b = http.post(format!("{base}/chat/completions")).json(body);
        if let Some(k) = key.filter(|k| !k.is_empty()) {
            b = b.bearer_auth(k);
        }
        if base.contains("openrouter.ai") {
            b = b.header("X-Title", "Casylum");
        }
        b.send()
    };
    let mut resp = send(&body).await?;
    let mut retried = false;
    // A local server that can't take the reasoning back: go on without it.
    // Some report a chat template's refusal as a 500.
    if echo == Echo::CurrentRun && matches!(resp.status().as_u16(), 400 | 422 | 500) && strip_reasoning(&mut body) {
        resp = send(&body).await?;
    }
    while matches!(resp.status().as_u16(), 400 | 422) {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        // Groq (and servers copying it) answer 400 when the model wrote a tool
        // call it couldn't parse. That's the model's mistake, so let it retry.
        if text.contains("tool_use_failed") || text.contains("Failed to call a function") || text.contains("failed_generation") {
            return Ok(Turn { content: vec![], stop: StopReason::BadToolCall, usage: Usage::default() });
        }
        // A host that doesn't take the thinking setting: send again without it
        // rather than failing the whole request.
        let had_reasoning = REASONING_FIELDS.iter().any(|f| body.get(*f).is_some());
        if !retried && had_reasoning {
            retried = true;
            if let Some(o) = body.as_object_mut() {
                for f in REASONING_FIELDS {
                    o.remove(*f);
                }
            }
            resp = send(&body).await?;
            continue;
        }
        return Err(super::failover::ApiError { provider: req.provider.to_string(), status, message: error_message(&text) }.into());
    }
    let resp = check(resp, req.provider).await?;
    let mut sse = Sse::new(resp);

    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls: BTreeMap<u64, CallAcc> = BTreeMap::new();
    let mut slots = Slots::default();
    let mut usage = Usage::default();
    let mut finish = String::new();

    while let Some(ev) = sse.next().await? {
        if ev.data == "[DONE]" {
            break;
        }
        let v: Value = match serde_json::from_str(&ev.data) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(err) = v.get("error") {
            return Err(anyhow!("{} stream error: {}", req.provider, err["message"].as_str().unwrap_or(&err.to_string())));
        }
        if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
            usage.input_tokens = u["prompt_tokens"].as_u64().unwrap_or(usage.input_tokens);
            usage.output_tokens = u["completion_tokens"].as_u64().unwrap_or(usage.output_tokens);
            // Cached prompt tokens: OpenAI-style details, or DeepSeek's cache hits.
            if let Some(c) = u.pointer("/prompt_tokens_details/cached_tokens").and_then(|c| c.as_u64()).or_else(|| u["prompt_cache_hit_tokens"].as_u64()) {
                usage.cached_tokens = c;
            }
            if let Some(c) = u["cost"].as_f64().filter(|c| *c > 0.0) {
                usage.cost_usd = c;
            }
        }
        let Some(choice) = v["choices"].get(0) else { continue };
        let d = &choice["delta"];
        if let Some(s) = d["content"].as_str() {
            text.push_str(s);
            on_delta(StreamDelta::Text(s.to_string()));
        }
        // OpenRouter / some local servers stream reasoning separately.
        if let Some(s) = d["reasoning"].as_str().or_else(|| d["reasoning_content"].as_str()) {
            reasoning.push_str(s);
            on_delta(StreamDelta::Thinking(s.to_string()));
        }
        if let Some(arr) = d["tool_calls"].as_array() {
            for tc in arr {
                let id = tc["id"].as_str().filter(|s| !s.is_empty());
                let slot = slots.slot(tc["index"].as_u64(), id, &calls);
                let acc = calls.entry(slot).or_default();
                if let Some(id) = id {
                    acc.id = id.to_string();
                }
                if let Some(n) = tc["function"]["name"].as_str().filter(|n| !n.is_empty()) {
                    if acc.name.is_empty() {
                        on_delta(StreamDelta::ToolStarted { name: n.to_string() });
                        acc.name = n.to_string();
                    } else if acc.name != n {
                        // Split across chunks. Some servers instead resend the
                        // whole name with every chunk, which is skipped above.
                        acc.name.push_str(n);
                    }
                }
                match &tc["function"]["arguments"] {
                    Value::String(a) => acc.args.push_str(a),
                    Value::Null => {}
                    // A few servers send the arguments as an object.
                    other => acc.args = other.to_string(),
                }
            }
        }
        if let Some(f) = choice["finish_reason"].as_str() {
            finish = f.to_string();
        }
    }

    // No structured calls, but the model may have written them into the text.
    let mut text_calls = vec![];
    if calls.is_empty() {
        if let Some((rest, found)) = super::calls_in_text(&text, req.tools) {
            text = rest;
            text_calls = found;
        }
    }
    let limit = matches!(finish.as_str(), "length" | "max_tokens" | "MAX_TOKENS");
    let calls_cut = limit && !calls.is_empty();
    // The stream ended while the model was still reasoning and never said why:
    // some hosts just close it at their limit.
    let only_reasoning = finish.is_empty() && text.trim().is_empty() && !reasoning.trim().is_empty();
    let mut content = vec![];
    if !reasoning.is_empty() {
        content.push(Block::Thinking { thinking: reasoning, signature: None });
    }
    if !text.is_empty() {
        content.push(Block::Text { text });
    }
    for (_, c) in calls {
        if c.name.is_empty() {
            continue;
        }
        let id = if c.id.is_empty() { format!("call_{}", uuid::Uuid::new_v4().simple()) } else { c.id };
        content.push(Block::ToolUse { id, name: c.name, input: super::parse_tool_input(&c.args), provider_meta: None });
    }
    for (name, input) in text_calls {
        on_delta(StreamDelta::ToolStarted { name: name.clone() });
        content.push(Block::ToolUse { id: format!("call_{}", uuid::Uuid::new_v4().simple()), name, input, provider_meta: None });
    }
    let has_tools = content.iter().any(|b| matches!(b, Block::ToolUse { .. }));
    let stop = match finish.as_str() {
        _ if calls_cut => StopReason::MaxTokens,
        _ if has_tools => StopReason::ToolUse,
        _ if limit || only_reasoning => StopReason::MaxTokens,
        "content_filter" => StopReason::Refusal,
        // Said it was calling a tool but sent none we could read.
        "tool_calls" | "function_call" => StopReason::BadToolCall,
        _ => StopReason::EndTurn,
    };
    Ok(Turn { content, stop, usage })
}

/// The bare model name: "openai/gpt-5.2:free" -> "gpt-5.2".
/// Also drops a vendor prefix some gateways add ("openai.gpt-5", "azure-o4-mini").
fn bare(model: &str) -> String {
    let m = model.rsplit('/').next().unwrap_or(model);
    let m = m.split(':').next().unwrap_or(m).to_ascii_lowercase();
    for p in ["openai.", "openai-", "azure.", "azure-"] {
        if let Some(rest) = m.strip_prefix(p) {
            return rest.to_string();
        }
    }
    m
}

/// GPT-5 minor version: "gpt-5" -> Some(0), "gpt-5.2-codex" -> Some(2).
fn gpt5_minor(m: &str) -> Option<u32> {
    let rest = m.strip_prefix("gpt-5")?;
    match rest.strip_prefix('.') {
        Some(v) => v.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok(),
        None if rest.is_empty() || rest.starts_with('-') => Some(0),
        None => None,
    }
}

/// OpenAI reasoning models: the GPT-5 family (not the chat-only or pro
/// variants) and the o-series.
pub fn openai_reasoning(m: &str) -> bool {
    let o_series = m.starts_with('o') && m[1..].starts_with(|c: char| c.is_ascii_digit());
    o_series || (gpt5_minor(m).is_some() && !m.contains("-chat") && !m.contains("-pro"))
}

/// GPT-5.2 and later, and Codex Max, have an extra-high step.
fn openai_xhigh(m: &str) -> bool {
    gpt5_minor(m).is_some_and(|v| v >= 2) || m.contains("codex-max")
}

/// Set reasoning depth in the way each API understands. Mirrors
/// `thinkingLevels` in src/lib/models.ts, which decides what the picker shows.
fn apply_reasoning(body: &mut Value, provider: &str, base: &str, is_openai: bool, model: &str, level: &str) {
    let m = bare(model);
    let clamp3 = |l: &str| match l {
        "off" | "low" => "low",
        "medium" => "medium",
        _ => "high",
    };
    let openrouter = base.contains("openrouter.ai") || provider == "openrouter";
    // GPT-5 and o-series models take the same efforts wherever they're
    // hosted: OpenAI, OpenRouter, Abacus, Azure or a custom gateway.
    if openai_reasoning(&m) {
        let o_series = gpt5_minor(&m).is_none();
        let effort = match level {
            "off" if o_series || m.contains("codex") => "low",
            // GPT-5 itself goes down to "minimal"; 5.1 and later can switch off.
            "off" if gpt5_minor(&m) == Some(0) => "minimal",
            "off" => "none",
            "xhigh" | "max" if openai_xhigh(&m) => "xhigh",
            l => clamp3(l),
        };
        if openrouter {
            body["reasoning"] = json!({"effort": effort});
        } else {
            // Always sent: GPT-5.1 and later default to no reasoning at all.
            body["reasoning_effort"] = json!(effort);
        }
        return;
    }
    if is_openai {
        return;
    }
    if openrouter {
        // OpenRouter turns an effort into a thinking budget for Claude, which
        // has room for an extra-high step.
        let xhigh = m.starts_with("claude");
        body["reasoning"] = match level {
            "off" => json!({"enabled": false}),
            "xhigh" | "max" if xhigh => json!({"effort": "xhigh"}),
            l => json!({"effort": clamp3(l)}),
        };
    } else if m.starts_with("gpt-oss") {
        // Groq, Cerebras, Together, Fireworks, Ollama, LM Studio…
        body["reasoning_effort"] = json!(clamp3(level));
    } else if provider == "xai" && m.starts_with("grok-3-mini") {
        body["reasoning_effort"] = json!(if matches!(level, "off" | "low" | "medium") { "low" } else { "high" });
    } else if provider == "groq" && m.starts_with("qwen3") {
        // Only on/off: levels below "high" round down to off, as the picker shows.
        body["reasoning_effort"] = json!(if matches!(level, "high" | "xhigh" | "max") { "default" } else { "none" });
    } else if provider == "zai" && m.starts_with("glm-") {
        body["thinking"] = json!({"type": if matches!(level, "high" | "xhigh" | "max") { "enabled" } else { "disabled" }});
    } else if provider == "qwen" && qwen_hybrid(&m) {
        body["enable_thinking"] = json!(level != "off");
        match level {
            "low" => body["thinking_budget"] = json!(1024),
            "medium" => body["thinking_budget"] = json!(8192),
            _ => {}
        }
    } else if provider != "xai" {
        // Any other host: a known reasoning model gets the standard field.
        // Hosts that don't take it are retried without it (see `stream`).
        if let Some(always_on) = reasoning_family(&m) {
            body["reasoning_effort"] = json!(if level == "off" && !always_on { "none" } else { clamp3(level) });
        }
    }
}

/// Model families that reason, wherever they're hosted. `Some(true)` for
/// models that always think (no "off"), `Some(false)` for ones that can
/// switch it off. Mirrors `reasoningFamily` in src/lib/models.ts.
pub fn reasoning_family(m: &str) -> Option<bool> {
    use std::sync::OnceLock;
    static ALWAYS: OnceLock<regex::Regex> = OnceLock::new();
    static HYBRID: OnceLock<regex::Regex> = OnceLock::new();
    let always = ALWAYS.get_or_init(|| regex::Regex::new(r"^(deepseek-r1|deepseek-reasoner|qwq|kimi-k2-thinking|magistral|minimax-m\d)|thinking|reasoning").unwrap());
    let hybrid = HYBRID.get_or_init(|| {
        regex::Regex::new(r"^(claude-(3-7|(opus|sonnet|haiku)-[4-9]|fable|mythos)|gemini-(2\.5|[3-9])|deepseek-(v3\.[1-9]|v[4-9])|qwen3|qwen-(plus|flash|turbo)|glm-(4\.[5-9]|[5-9])|grok-3-mini)").unwrap()
    });
    if always.is_match(m) {
        return Some(true);
    }
    let not_chat = ["coder", "instruct", "image", "tts", "embed", "-vl"];
    (hybrid.is_match(m) && !not_chat.iter().any(|w| m.contains(w))).then_some(false)
}

/// Fields `apply_reasoning` may add, removed when a host rejects them.
const REASONING_FIELDS: &[&str] = &["reasoning_effort", "reasoning", "thinking", "enable_thinking", "thinking_budget"];

/// Alibaba models that switch thinking on and off with `enable_thinking`.
fn qwen_hybrid(m: &str) -> bool {
    let fixed = ["coder", "instruct", "thinking", "-vl", "-mt", "max"];
    (m.starts_with("qwen3") || m.starts_with("qwen-plus") || m.starts_with("qwen-flash") || m.starts_with("qwen-turbo"))
        && !fixed.iter().any(|f| m.contains(f))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &str) -> ToolSpec {
        ToolSpec { name: name.into(), description: String::new(), schema: json!({"type": "object"}) }
    }

    fn effort(provider: &str, model: &str, level: &str) -> Value {
        let mut b = json!({});
        apply_reasoning(&mut b, provider, "https://x", provider == "openai", model, level);
        b
    }

    #[test]
    fn openai_reasoning_levels() {
        assert_eq!(effort("openai", "gpt-5", "off")["reasoning_effort"], "minimal");
        assert_eq!(effort("openai", "gpt-5.1", "off")["reasoning_effort"], "none");
        assert_eq!(effort("openai", "gpt-5.1", "high")["reasoning_effort"], "high");
        assert_eq!(effort("openai", "gpt-5.1", "max")["reasoning_effort"], "high");
        assert_eq!(effort("openai", "gpt-5.2", "xhigh")["reasoning_effort"], "xhigh");
        assert_eq!(effort("openai", "o4-mini", "off")["reasoning_effort"], "low");
        assert!(effort("openai", "gpt-4.1", "low").get("reasoning_effort").is_none());
        assert!(effort("openai", "gpt-5-chat-latest", "low").get("reasoning_effort").is_none());
    }

    #[test]
    fn compatible_reasoning_levels() {
        assert_eq!(effort("groq", "openai/gpt-oss-120b", "max")["reasoning_effort"], "high");
        assert_eq!(effort("groq", "qwen/qwen3-32b", "off")["reasoning_effort"], "none");
        assert_eq!(effort("xai", "grok-3-mini", "medium")["reasoning_effort"], "low");
        assert_eq!(effort("zai", "glm-4.6", "off")["thinking"]["type"], "disabled");
        assert_eq!(effort("qwen", "qwen-plus", "low")["thinking_budget"], 1024);
        assert!(effort("qwen", "qwen3-coder-plus", "low").get("enable_thinking").is_none());
        assert_eq!(effort("openrouter", "openai/gpt-5.2", "max")["reasoning"]["effort"], "xhigh");
        assert_eq!(effort("openrouter", "anthropic/claude-sonnet-5-5", "off")["reasoning"]["enabled"], false);
        assert!(effort("mistral", "mistral-large-latest", "low").as_object().unwrap().is_empty());
        // Known reasoning families on any host.
        assert_eq!(effort("together", "deepseek-ai/DeepSeek-R1", "off")["reasoning_effort"], "low");
        assert_eq!(effort("abacus", "claude-sonnet-5-5", "off")["reasoning_effort"], "none");
        assert_eq!(effort("ollama", "qwen3:8b", "medium")["reasoning_effort"], "medium");
        assert!(effort("ollama", "qwen3-coder", "medium").get("reasoning_effort").is_none());
        assert!(effort("xai", "grok-4", "medium").get("reasoning_effort").is_none());
        // GPT models on other hosts.
        assert_eq!(effort("abacus", "gpt-5", "medium")["reasoning_effort"], "medium");
        assert_eq!(effort("custom", "openai.gpt-5.2", "max")["reasoning_effort"], "xhigh");
        assert_eq!(effort("custom-work", "o3", "off")["reasoning_effort"], "low");
        assert_eq!(effort("openrouter", "openai/gpt-5.1", "off")["reasoning"]["effort"], "none");
        assert_eq!(effort("openrouter", "anthropic/claude-opus-5-5", "max")["reasoning"]["effort"], "xhigh");
        assert!(effort("abacus", "gpt-4.1", "low").as_object().unwrap().is_empty());
    }

    /// An earlier task, then the current one with two steps done.
    fn chat() -> Vec<Message> {
        let step = |id: &str, why: &str| {
            [
                Message {
                    role: Role::Assistant,
                    content: vec![
                        Block::Thinking { thinking: why.into(), signature: None },
                        Block::ToolUse { id: id.into(), name: "x".into(), input: json!({}), provider_meta: None },
                    ],
                },
                Message { role: Role::User, content: vec![Block::ToolResult { tool_use_id: id.into(), content: "ok".into(), is_error: false, meta: None }] },
            ]
        };
        let mut m = vec![Message::user_text("old task")];
        m.extend(step("a", "old plan"));
        m.push(Message { role: Role::Assistant, content: vec![Block::Text { text: "done".into() }] });
        m.push(Message::user_text("new task"));
        m.extend(step("b", "first"));
        m.extend(step("c", "second"));
        m
    }

    fn sent_back(messages: &[Message], provider: &str, base: &str) -> Vec<String> {
        let wire = to_wire("s", messages, provider, "qwen3.5-9b", echo(provider, base));
        wire.iter().filter_map(|m| m["reasoning_content"].as_str().map(Into::into)).collect()
    }

    #[test]
    fn local_servers_get_the_reasoning_of_the_current_run() {
        for (provider, base) in [("lmstudio", "http://localhost:1234/v1"), ("ollama", "http://x/v1"), ("custom", "http://192.168.1.5:1234/v1"), ("custom-a", "http://[::1]:80/v1")] {
            assert_eq!(sent_back(&chat(), provider, base), ["first", "second"], "{provider}");
        }
        assert_eq!(sent_back(&chat(), "deepseek", "https://api.deepseek.com/v1"), ["old plan", "first", "second"]);
        assert!(sent_back(&chat(), "groq", "https://api.groq.com/openai/v1").is_empty());
        assert!(sent_back(&chat(), "custom", "https://example.com/v1").is_empty());
        // The prompt itself goes out once.
        let wire = to_wire("s", &chat(), "lmstudio", "qwen3.5-9b", Echo::CurrentRun);
        assert_eq!(wire.iter().filter(|m| m["content"] == "new task").count(), 1);
        assert_eq!(wire[6]["reasoning"], "first");
    }

    #[test]
    fn going_on_after_a_stopped_tool_keeps_the_reasoning() {
        let mut m = chat();
        m.last_mut().unwrap().content.push(Block::Text { text: "go on".into() });
        assert_eq!(sent_back(&m, "lmstudio", ""), ["first", "second"]);
    }

    #[test]
    fn gpt_oss_never_gets_text_and_reasoning_together() {
        let mut m = chat();
        m[5].content.insert(1, Block::Text { text: "Looking.".into() });
        let wire = to_wire("s", &m, "lmstudio", "openai/gpt-oss-20b", Echo::CurrentRun);
        assert!(wire[6].get("reasoning_content").is_none());
        assert_eq!(wire[8]["reasoning_content"], "second");
    }

    /// A server that refuses returned reasoning still gets an answer out.
    #[tokio::test]
    async fn retries_without_reasoning_when_a_local_server_refuses_it() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut seen = vec![];
            for _ in 0..2 {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut buf = vec![];
                let body = loop {
                    let mut chunk = [0u8; 8192];
                    let n = s.read(&mut chunk).await.unwrap();
                    assert!(n > 0, "request ended early");
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some((_, body)) = text.split_once("\r\n\r\n") {
                        if serde_json::from_str::<Value>(body).is_ok() {
                            break body.to_string();
                        }
                    }
                };
                let refuse = body.contains("reasoning_content");
                seen.push(refuse);
                let (status, reply) = if refuse {
                    ("500 Internal Server Error", "{\"error\":{\"message\":\"template\"}}".to_string())
                } else {
                    ("200 OK", "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_string())
                };
                s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await.unwrap();
            }
            seen
        });
        let messages = chat();
        let req = TurnRequest {
            provider: "lmstudio",
            model: "m",
            system: "s",
            messages: &messages,
            tools: &[],
            api_key: None,
            base_url: None,
            thinking: "high",
            session_id: "t",
            saving: Default::default(),
        };
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let turn = stream(&http, &base, None, false, &req, &mut |_| {}).await.unwrap();
        assert!(matches!(&turn.content[0], Block::Text { text } if text == "hi"));
        assert_eq!(server.await.unwrap(), [true, false]);
    }

    #[test]
    fn mistral_ids_are_nine_alphanumerics() {
        let id = wire_id("mistral", "toolu_01ABC");
        assert!(id.len() == 9 && id.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(id, wire_id("mistral", "toolu_01ABC"));
        assert_eq!(wire_id("mistral", "abcDEF123"), "abcDEF123");
        assert_eq!(wire_id("groq", "toolu_01ABC"), "toolu_01ABC");
    }

    #[test]
    fn slots_split_calls_that_share_an_index() {
        let mut calls: BTreeMap<u64, CallAcc> = BTreeMap::new();
        let mut s = Slots::default();
        let a = s.slot(Some(0), Some("a"), &calls);
        calls.entry(a).or_default().id = "a".into();
        let a2 = s.slot(Some(0), None, &calls);
        let b = s.slot(Some(0), Some("b"), &calls);
        calls.entry(b).or_default().id = "b".into();
        let b2 = s.slot(Some(0), None, &calls);
        assert_eq!((a, a2, b, b2), (0, 0, 1, 1));
    }

    #[test]
    fn reads_tool_calls_written_as_text() {
        let tools = [spec("read_file"), spec("list_dir")];
        let (rest, calls) = crate::providers::calls_in_text(
            "Looking.\n<tool_call>\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"a.rs\"}}\n</tool_call>",
            &tools,
        )
        .unwrap();
        assert_eq!(rest, "Looking.");
        assert_eq!(calls[0].0, "read_file");
        assert_eq!(calls[0].1["path"], "a.rs");

        let (_, calls) = crate::providers::calls_in_text(
            "<tool_call>\n<function=list_dir>\n<parameter=path>\nsrc\n</parameter>\n<parameter=depth>\n2\n</parameter>\n</function>\n</tool_call>",
            &tools,
        )
        .unwrap();
        assert_eq!(calls[0].0, "list_dir");
        assert_eq!(calls[0].1, json!({"path": "src", "depth": 2}));

        let (_, calls) = crate::providers::calls_in_text("[TOOL_CALLS][{\"name\": \"list_dir\", \"arguments\": {}}]", &tools).unwrap();
        assert_eq!(calls[0].0, "list_dir");
        assert!(crate::providers::calls_in_text("<tool_call>{\"name\": \"rm_rf\"}</tool_call>", &tools).is_none());
        assert!(crate::providers::calls_in_text("plain text", &tools).is_none());
    }

    #[test]
    fn tool_input_is_read_leniently() {
        use crate::providers::parse_tool_input as p;
        assert_eq!(p(""), json!({}));
        assert_eq!(p("{\"a\":1}"), json!({"a": 1}));
        assert_eq!(p("\"{\\\"a\\\":1}\""), json!({"a": 1}));
        assert_eq!(p("```json\n{\"a\":1}\n```"), json!({"a": 1}));
        assert_eq!(p("{\"a\":1}{\"a\":1}"), json!({"a": 1}));
        assert!(p("{\"a\":").get("__invalid").is_some());
    }
}
