//! Provider-neutral conversation model shared by the agent loop, the
//! provider adapters, session storage and the UI.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    /// Model reasoning. `signature` must be replayed unchanged to Anthropic.
    Thinking {
        thinking: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    RedactedThinking {
        data: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
        /// Opaque provider data that must be echoed back (e.g. Gemini thought signatures).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_meta: Option<Value>,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
        /// UI-only extras (diffs etc.). Never sent to a provider.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        meta: Option<Value>,
    },
    /// An image the user attached. `data` is base64 with no `data:` prefix.
    Image {
        name: String,
        media_type: String,
        data: String,
    },
    /// A text file the user attached. Sent to the model inline as text.
    File {
        name: String,
        text: String,
    },
    /// A server-written summary of the turns before it (Anthropic compaction).
    /// Anthropic ignores everything before it; other providers skip it.
    Compaction {
        content: String,
    },
    /// Marks where a run was cut off: by the Stop button, or by an error in
    /// the middle of a reply. Never sent as is: `wire_messages` turns it into
    /// a note that hands the model back its unfinished reasoning.
    Interrupted {
        by_user: bool,
        /// A tool call that was still being written, so it never ran.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<String>,
    },
    /// Follows a reply that hit the model's output limit, in a user message.
    /// The chat shows it as a thin line, and `wire_messages` turns it into a
    /// hidden "continue".
    OutputLimit {
        /// Casylum had the model go on by itself, without asking the user.
        continued: bool,
    },
}

impl Block {
    /// Whether this block is something the user attached to a message.
    pub fn is_attachment(&self) -> bool {
        matches!(self, Block::Image { .. } | Block::File { .. })
    }
}

/// How an attached text file is shown to a model.
pub fn file_as_text(name: &str, text: &str) -> String {
    format!("<attached_file name=\"{name}\">\n{text}\n</attached_file>")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Block>,
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self { role: Role::User, content: vec![Block::Text { text: text.into() }] }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
    /// The model tried to call a tool but the call could not be read
    /// (Gemini MALFORMED_FUNCTION_CALL, Groq tool_use_failed, …). The agent
    /// asks it to try again.
    BadToolCall,
    Other,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Part of `input_tokens` read from the prompt cache (billed at a fraction).
    #[serde(default)]
    pub cached_tokens: u64,
    /// Part of `input_tokens` written to the prompt cache (billed at 1.25×).
    #[serde(default)]
    pub cache_write_tokens: u64,
    /// Estimated cost in USD (Claude models on the Anthropic API; 0 otherwise).
    #[serde(default)]
    pub cost_usd: f64,
    /// Chat totals only: the size of the conversation the model will read next
    /// (last prompt + its reply), and the model's context window (0 = unknown).
    #[serde(default)]
    pub context_tokens: u64,
    #[serde(default)]
    pub context_window: u64,
    /// Chat totals only: the same counts for each model used in the chat.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub by_model: std::collections::BTreeMap<String, ModelUsage>,
    /// Some requests had no known price, so `cost_usd` leaves them out.
    #[serde(default)]
    pub unpriced: bool,
    /// Requests billed with a time-of-day surcharge (peak hours).
    #[serde(default)]
    pub peak_turns: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub unpriced: bool,
}

impl Usage {
    /// Add one request's usage to a chat's totals.
    pub fn add(&mut self, model: &str, t: &Usage) {
        self.input_tokens += t.input_tokens;
        self.output_tokens += t.output_tokens;
        self.cached_tokens += t.cached_tokens;
        self.cache_write_tokens += t.cache_write_tokens;
        self.cost_usd += t.cost_usd;
        self.unpriced |= t.unpriced;
        self.peak_turns += t.peak_turns;
        let m = self.by_model.entry(model.to_string()).or_default();
        m.input_tokens += t.input_tokens;
        m.output_tokens += t.output_tokens;
        m.cached_tokens += t.cached_tokens;
        m.cost_usd += t.cost_usd;
        m.unpriced |= t.unpriced;
    }
}

#[derive(Debug, Clone)]
pub struct Turn {
    pub content: Vec<Block>,
    pub stop: StopReason,
    pub usage: Usage,
}

/// Live deltas emitted while a provider streams.
pub enum StreamDelta {
    Text(String),
    Thinking(String),
    ToolStarted { name: String },
}
