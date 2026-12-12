//! Several keys for one provider: when a request fails in a way another key
//! could fix (quota used up, rate limit, revoked key, provider error), send
//! the same request again with the next key.
//!
//! Keys are tried in the user's order. A key that just failed rests for a
//! while (longer for a bad key than for a rate limit), and resting keys go
//! to the back of the line, so a run doesn't keep hitting a dead key first.
//! Once its rest is over a key gets its turn again in the user's order.

use super::{stream_turn, TurnRequest};
use crate::types::{StreamDelta, Turn};
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// An HTTP error from a provider API, kept typed so failover can read the status.
#[derive(Debug)]
pub struct ApiError {
    pub provider: String,
    pub status: reqwest::StatusCode,
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} returned {}: {}", self.provider, self.status, self.message)
    }
}

impl std::error::Error for ApiError {}

/// Words providers use when a key is out of credit, over its limit or not valid.
const KEY_WORDS: &[&str] = &[
    "quota",
    "rate limit",
    "rate_limit",
    "ratelimit",
    "too many requests",
    "credit",
    "billing",
    "balance",
    "insufficient",
    "exceeded",
    "overloaded",
    "api key",
    "api_key",
    "unauthorized",
    "resource_exhausted",
    "payment",
];

fn mentions_key_trouble(msg: &str) -> bool {
    let m = msg.to_lowercase();
    KEY_WORDS.iter().any(|w| m.contains(w))
}

/// How long a key rests after this error, or `None` when another key
/// wouldn't help (a bad request, a model that doesn't exist, no network).
pub fn rest_for(err: &anyhow::Error) -> Option<Duration> {
    if let Some(e) = err.downcast_ref::<ApiError>() {
        return match e.status.as_u16() {
            // Bad, revoked or unpaid key: it won't fix itself soon.
            401 | 402 | 403 => Some(Duration::from_secs(30 * 60)),
            429 => Some(Duration::from_secs(2 * 60)),
            408 | 500..=599 => Some(Duration::from_secs(30)),
            // Some APIs answer 400 for an exhausted or invalid key.
            _ if mentions_key_trouble(&e.message) => Some(Duration::from_secs(10 * 60)),
            _ => None,
        };
    }
    // An error sent inside the stream before any output (e.g. "overloaded").
    let msg = err.to_string();
    (msg.contains("stream error") && mentions_key_trouble(&msg)).then(|| Duration::from_secs(60))
}

/// Waits before each retry of a request that failed for a passing reason.
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(6)];

/// A failure that waiting a few seconds can fix: rate limits, server errors,
/// overload. Not a bad key, and not a quota or bill that is used up.
pub fn is_transient(err: &anyhow::Error) -> bool {
    let spent = |m: &str| {
        let m = m.to_lowercase();
        ["quota", "billing", "credit", "balance", "insufficient", "payment"].iter().any(|w| m.contains(w))
    };
    if let Some(e) = err.downcast_ref::<ApiError>() {
        let s = e.status.as_u16();
        return (s == 408 || s == 429 || (500..=599).contains(&s)) && !spent(&e.message);
    }
    let msg = err.to_string().to_lowercase();
    msg.contains("stream error") && (msg.contains("overloaded") || msg.contains("rate limit") || msg.contains("rate_limit")) && !spent(&msg)
}

/// A short reason for the switch notice.
fn reason(err: &anyhow::Error) -> String {
    match err.downcast_ref::<ApiError>().map(|e| e.status.as_u16()) {
        Some(401) | Some(403) => "rejected".into(),
        Some(402) => "out of credit".into(),
        Some(429) => "rate limited or out of quota".into(),
        Some(s) if s >= 500 => format!("provider error {s}"),
        _ if mentions_key_trouble(&err.to_string().to_lowercase()) => "out of quota".into(),
        _ => "failed".into(),
    }
}

/// Keys resting after a failure: (provider, key) -> until.
fn resting() -> &'static Mutex<HashMap<(String, String), Instant>> {
    static R: OnceLock<Mutex<HashMap<(String, String), Instant>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

fn mark_failed(provider: &str, key: &str, rest: Duration) {
    resting().lock().insert((provider.to_string(), key.to_string()), Instant::now() + rest);
}

fn mark_ok(provider: &str, key: &str) {
    resting().lock().remove(&(provider.to_string(), key.to_string()));
}

/// Indexes into `keys` in the order to try them: keys that aren't resting in
/// the user's order, then resting keys, the one that rests least first.
pub fn order(provider: &str, keys: &[String]) -> Vec<usize> {
    let now = Instant::now();
    let r = resting().lock();
    let until = |k: &String| r.get(&(provider.to_string(), k.clone())).copied().filter(|t| *t > now);
    let mut ready: Vec<usize> = vec![];
    let mut waiting: Vec<(Instant, usize)> = vec![];
    for (i, k) in keys.iter().enumerate() {
        match until(k) {
            Some(t) => waiting.push((t, i)),
            None => ready.push(i),
        }
    }
    waiting.sort();
    ready.extend(waiting.into_iter().map(|(_, i)| i));
    ready
}

/// The key to use for a one-off call (like listing models).
pub fn best_key(provider: &str, keys: &[String]) -> Option<String> {
    order(provider, keys).first().map(|&i| keys[i].clone())
}

/// A switch to another key, for the UI. Indexes are 1-based like the settings list.
pub struct Switch {
    pub from: usize,
    pub to: usize,
    pub total: usize,
    pub why: String,
}

/// `stream_turn` across a provider's keys. With zero or one key this is a
/// plain `stream_turn`. Falls over to the next key only when the failure
/// looks key-related and nothing has been streamed to the UI yet, so a
/// reply is never shown twice.
pub async fn stream_turn_with_keys(
    http: &reqwest::Client,
    req: TurnRequest<'_>,
    keys: &[String],
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
    on_switch: &mut (dyn FnMut(Switch) + Send),
) -> Result<Turn> {
    if keys.len() <= 1 {
        // With one key there is nothing to fail over to, so a busy or
        // briefly failing provider (429, 5xx, "overloaded") gets a couple of
        // retries before the run ends, as long as nothing was shown yet.
        let req = TurnRequest { api_key: keys.first().cloned().or(req.api_key), ..req };
        let mut attempt = 0;
        loop {
            let mut emitted = false;
            let result = {
                let mut wrap = |d: StreamDelta| {
                    emitted = true;
                    on_delta(d)
                };
                stream_turn(http, req.clone(), &mut wrap).await
            };
            match result {
                Err(e) if !emitted && attempt < RETRY_DELAYS.len() && is_transient(&e) => {
                    tokio::time::sleep(RETRY_DELAYS[attempt]).await;
                    attempt += 1;
                }
                other => return other,
            }
        }
    }
    let provider = req.provider.to_string();
    let tries = order(&provider, keys);
    let mut failures: Vec<String> = vec![];
    let mut last: Option<anyhow::Error> = None;
    for (n, &i) in tries.iter().enumerate() {
        let key = &keys[i];
        let attempt = TurnRequest { api_key: Some(key.clone()), ..req.clone() };
        let mut emitted = false;
        let result = {
            let mut wrap = |d: StreamDelta| {
                emitted = true;
                on_delta(d)
            };
            stream_turn(http, attempt, &mut wrap).await
        };
        let err = match result {
            Ok(turn) => {
                mark_ok(&provider, key);
                return Ok(turn);
            }
            Err(e) => e,
        };
        let Some(rest) = rest_for(&err) else { return Err(err) };
        mark_failed(&provider, key, rest);
        if emitted {
            return Err(err);
        }
        failures.push(format!("key {}: {err}", i + 1));
        if let Some(&next) = tries.get(n + 1) {
            on_switch(Switch { from: i + 1, to: next + 1, total: keys.len(), why: reason(&err) });
        }
        last = Some(err);
    }
    match last {
        Some(_) => Err(anyhow!("All {} keys for {} failed.\n{}", keys.len(), provider, failures.join("\n"))),
        None => Err(anyhow!("No API key set for {provider}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::*;
    use std::io::{Read, Write};

    fn api(status: u16, msg: &str) -> anyhow::Error {
        ApiError { provider: "X".into(), status: reqwest::StatusCode::from_u16(status).unwrap(), message: msg.into() }.into()
    }

    #[test]
    fn classifies_errors() {
        assert!(rest_for(&api(429, "slow down")).is_some());
        assert!(rest_for(&api(401, "bad key")).is_some());
        assert!(rest_for(&api(402, "pay")).is_some());
        assert!(rest_for(&api(503, "down")).is_some());
        assert!(rest_for(&api(400, "You exceeded your current quota")).is_some());
        assert!(rest_for(&api(400, "messages: field required")).is_none());
        assert!(rest_for(&api(404, "model not found")).is_none());
        assert!(rest_for(&anyhow!("Anthropic stream error: Overloaded")).is_some());
        assert!(rest_for(&anyhow!("error sending request")).is_none());
        // The message reads the same as before.
        assert_eq!(api(429, "slow").to_string(), "X returned 429 Too Many Requests: slow");
    }

    #[test]
    fn retries_only_passing_failures() {
        assert!(is_transient(&api(529, "Overloaded")));
        assert!(is_transient(&api(429, "slow down")));
        assert!(!is_transient(&api(429, "You exceeded your current quota")));
        assert!(!is_transient(&api(401, "bad key")));
        assert!(!is_transient(&api(400, "messages: field required")));
        assert!(is_transient(&anyhow!("Anthropic stream error: Overloaded")));
    }

    #[test]
    fn resting_keys_go_last() {
        let keys: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(order("t-order", &keys), [0, 1, 2]);
        mark_failed("t-order", "a", Duration::from_secs(60));
        assert_eq!(order("t-order", &keys), [1, 2, 0]);
        mark_failed("t-order", "b", Duration::from_secs(30));
        assert_eq!(order("t-order", &keys), [2, 1, 0]);
        mark_ok("t-order", "a");
        assert_eq!(order("t-order", &keys), [0, 2, 1]);
        assert_eq!(best_key("t-order", &keys).as_deref(), Some("a"));
    }

    /// Answer each request with the next canned response; report the Authorization headers seen.
    fn serve(responses: Vec<(&'static str, &'static str)>) -> (String, std::sync::mpsc::Receiver<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for (status, body) in responses {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = vec![0u8; 65536];
                let n = s.read(&mut buf).unwrap();
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let auth = head.lines().find(|l| l.to_lowercase().starts_with("authorization:")).unwrap_or("").to_string();
                tx.send(auth).unwrap();
                let ctype = if status.starts_with("200") { "text/event-stream" } else { "application/json" };
                let resp = format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                s.write_all(resp.as_bytes()).unwrap();
            }
        });
        (format!("http://{addr}"), rx)
    }

    fn req<'a>(provider: &'a str, base: String, msgs: &'a [Message], tools: &'a [ToolSpec]) -> TurnRequest<'a> {
        TurnRequest { provider, model: "m", system: "sys", messages: msgs, tools, api_key: None, base_url: Some(base), thinking: "off", session_id: "", saving: Default::default() }
    }

    const OK: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";

    #[tokio::test]
    async fn falls_over_to_the_next_key() {
        let (base, rx) = serve(vec![
            ("429 Too Many Requests", "{\"error\":{\"message\":\"quota exceeded\"}}"),
            ("401 Unauthorized", "{\"error\":{\"message\":\"invalid api key\"}}"),
            ("200 OK", OK),
        ]);
        let msgs = vec![Message::user_text("hi")];
        let tools: Vec<ToolSpec> = vec![];
        let keys: Vec<String> = ["k1", "k2", "k3"].iter().map(|s| s.to_string()).collect();
        let mut switches = vec![];
        let turn = stream_turn_with_keys(&reqwest::Client::new(), req("custom", base, &msgs, &tools), &keys, &mut |_| {}, &mut |s| {
            switches.push((s.from, s.to, s.why))
        })
        .await
        .unwrap();
        assert!(matches!(&turn.content[0], Block::Text { text } if text == "hi"));
        assert_eq!(rx.recv().unwrap(), "authorization: Bearer k1");
        assert_eq!(rx.recv().unwrap(), "authorization: Bearer k2");
        assert_eq!(rx.recv().unwrap(), "authorization: Bearer k3");
        assert_eq!(switches.len(), 2);
        assert_eq!((switches[0].0, switches[0].1), (1, 2));
        assert_eq!((switches[1].0, switches[1].1), (2, 3));
        // The failed keys rest, so the next request starts with key 3.
        assert_eq!(order("custom", &keys), [2, 0, 1]);
        mark_ok("custom", "k1");
        mark_ok("custom", "k2");
    }

    #[tokio::test]
    async fn does_not_fall_over_on_a_bad_request() {
        let (base, rx) = serve(vec![("404 Not Found", "{\"error\":{\"message\":\"model not found\"}}")]);
        let msgs = vec![Message::user_text("hi")];
        let tools: Vec<ToolSpec> = vec![];
        let keys: Vec<String> = ["n1", "n2"].iter().map(|s| s.to_string()).collect();
        let err = stream_turn_with_keys(&reqwest::Client::new(), req("custom", base, &msgs, &tools), &keys, &mut |_| {}, &mut |_| panic!("no switch"))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("model not found"));
        assert_eq!(rx.recv().unwrap(), "authorization: Bearer n1");
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn reports_every_key_when_all_fail() {
        let (base, _rx) = serve(vec![
            ("429 Too Many Requests", "{\"error\":{\"message\":\"slow down\"}}"),
            ("402 Payment Required", "{\"error\":{\"message\":\"no credit\"}}"),
        ]);
        let msgs = vec![Message::user_text("hi")];
        let tools: Vec<ToolSpec> = vec![];
        let keys: Vec<String> = ["f1", "f2"].iter().map(|s| s.to_string()).collect();
        let err = stream_turn_with_keys(&reqwest::Client::new(), req("custom", base, &msgs, &tools), &keys, &mut |_| {}, &mut |_| {})
            .await
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("All 2 keys for custom failed."), "{err}");
        assert!(err.contains("key 1: custom returned 429") && err.contains("key 2: custom returned 402"), "{err}");
    }
}
