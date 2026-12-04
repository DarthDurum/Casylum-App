//! Estimated request cost from Anthropic's list prices, and model context
//! windows, for the usage shown in each chat's header.
//!
//! Only Claude models are priced; other providers show tokens without a cost.

/// List prices in USD per million tokens: (input, output, cache read).
/// A 5-minute cache write costs 1.25× input.
fn prices(model: &str) -> Option<(f64, f64, f64)> {
    let m = model.trim_start_matches("anthropic/");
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

/// The cost in USD of one request.
/// `fresh` is uncached input, `written` input written to the cache, `read` input read from it.
pub fn cost(model: &str, fresh: u64, written: u64, read: u64, output: u64) -> f64 {
    let Some((i, o, r)) = prices(model) else { return 0.0 };
    let m = 1_000_000.0;
    (fresh as f64 * i + written as f64 * i * 1.25 + read as f64 * r + output as f64 * o) / m
}

/// The context window, in tokens, when it is known.
pub fn context_window(provider: &str, model: &str) -> Option<u64> {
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
    if m.starts_with("gpt-4o") || m.starts_with("o3") || m.starts_with("o4") {
        return Some(if m.starts_with("gpt-4o") { 128_000 } else { 200_000 });
    }
    let _ = provider;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_pick_the_longest_prefix() {
        assert_eq!(prices("claude-opus-5-5"), Some((4.0, 20.0, 0.20)));
        assert_eq!(prices("claude-opus-5"), Some((5.0, 25.0, 0.50)));
        assert_eq!(prices("claude-fable-5-2"), Some((8.0, 40.0, 0.20)));
        assert_eq!(prices("gpt-5"), None);
    }

    #[test]
    fn cost_of_a_fable_turn() {
        // 1M fresh + 1M written + 1M read + 1M out = 8 + 10 + 0.2 + 40.
        let c = cost("claude-fable-5-2", 1_000_000, 1_000_000, 1_000_000, 1_000_000);
        assert!((c - 58.2).abs() < 1e-9);
        assert_eq!(cost("gpt-5", 1, 1, 1, 1), 0.0);
    }

    #[test]
    fn context_windows() {
        assert_eq!(context_window("anthropic", "claude-fable-5-2"), Some(1_000_000));
        assert_eq!(context_window("anthropic", "claude-haiku-4-5"), Some(200_000));
        assert_eq!(context_window("openrouter", "anthropic/claude-opus-5-5"), Some(1_000_000));
        assert_eq!(context_window("ollama", "llama3"), None);
    }
}
