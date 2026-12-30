//! The agent loop: stream a turn, run the requested tools (asking the user
//! when the permission mode says so), feed results back, and repeat until the
//! model is done. Conversations persist to disk as JSON.

use crate::commands::Body as CommandBody;
use crate::hooks::Hook;
use crate::mcp::Manager;
use crate::plugins::Loaded;
use crate::providers::{self, TurnRequest};
use crate::skills::Skill;
use crate::subagents::Agent;
use crate::settings::{self, PermissionMode};
use crate::tools::{self, Checkpoint, Original, Risk, ToolCtx, ToolOutput};
use crate::types::*;
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const MAX_STEPS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    /// Text files as they were before the run; `None`: the run created it.
    #[serde(default)]
    pub files: HashMap<String, Option<String>>,
    /// Files that weren't valid UTF-8, as base64.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub binary: HashMap<String, String>,
    #[serde(default)]
    pub reverted: bool,
}

impl Run {
    fn new(id: &str, checkpoint: &Checkpoint) -> Self {
        use base64::Engine;
        let mut files = HashMap::new();
        let mut binary = HashMap::new();
        for (path, orig) in checkpoint {
            let path = path.to_string_lossy().to_string();
            match orig {
                Original::Missing => {
                    files.insert(path, None);
                }
                Original::Text(t) => {
                    files.insert(path, Some(t.clone()));
                }
                Original::Bytes(b) => {
                    binary.insert(path, base64::engine::general_purpose::STANDARD.encode(b));
                }
            }
        }
        Run { id: id.to_string(), files, binary, reverted: false }
    }

    fn checkpoint(&self) -> Checkpoint {
        use base64::Engine;
        let mut cp: Checkpoint = self.files.iter().map(|(k, v)| (PathBuf::from(k), v.clone().map_or(Original::Missing, Original::Text))).collect();
        for (k, v) in &self.binary {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(v) {
                cp.insert(PathBuf::from(k), Original::Bytes(bytes));
            }
        }
        cp
    }

    fn paths(&self) -> Vec<&String> {
        self.files.keys().chain(self.binary.keys()).collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub project: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub runs: Vec<Run>,
    #[serde(default)]
    pub usage: Usage,
    /// The project this chat belongs to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub project: String,
    pub title: String,
    pub updated_at: i64,
    pub model: String,
    pub project_id: Option<String>,
}

fn sessions_dir() -> PathBuf {
    let d = settings::data_dir().join("sessions");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn session_path(id: &str) -> Result<PathBuf> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(anyhow!("Bad session id"));
    }
    Ok(sessions_dir().join(format!("{id}.json")))
}

pub fn load_session(id: &str) -> Result<Session> {
    Ok(serde_json::from_str(&std::fs::read_to_string(session_path(id)?)?)?)
}

pub fn save_session(s: &Session) -> Result<()> {
    let p = session_path(&s.id)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(s)?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

pub fn delete_session(id: &str) -> Result<()> {
    crate::providers::anthropic::forget(id);
    let _ = std::fs::remove_file(session_path(id)?);
    Ok(())
}

pub fn list_sessions(project: Option<&str>) -> Vec<SessionSummary> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(sessions_dir()) else { return out };
    for e in rd.flatten() {
        if e.path().extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
        // Parse only the light fields.
        #[derive(Deserialize)]
        struct Head {
            id: String,
            project: String,
            title: String,
            updated_at: i64,
            model: String,
            #[serde(default)]
            project_id: Option<String>,
        }
        if let Ok(h) = serde_json::from_str::<Head>(&text) {
            if project.map_or(true, |p| p == h.project) {
                out.push(SessionSummary { id: h.id, project: h.project, title: h.title, updated_at: h.updated_at, model: h.model, project_id: h.project_id });
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    AllowAlways,
    Deny,
}

#[derive(Default)]
pub struct AgentState {
    pub running: Mutex<HashMap<String, CancellationToken>>,
    pub approvals: Mutex<HashMap<String, oneshot::Sender<Decision>>>,
    /// What plugins' SessionStart hooks told each chat, kept while the app runs.
    pub session_context: Mutex<HashMap<String, String>>,
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentEvent {
    Started { session_id: String, run_id: String },
    TextDelta { session_id: String, text: String },
    ThinkingDelta { session_id: String, text: String },
    ToolStarted { session_id: String, name: String },
    Message { session_id: String, message: Message },
    ToolRunning { session_id: String, tool_use_id: String },
    ToolResult { session_id: String, block: Block },
    Approval { session_id: String, request_id: String, tool_use_id: String, name: String, input: Value },
    Usage { session_id: String, turn: Usage, total: Usage },
    Done { session_id: String, run_id: String, files_changed: usize, stopped: bool },
    Error { session_id: String, message: String },
    /// Something the user should know that isn't an error, like a switch to a fallback key.
    Notice { session_id: String, message: String },
}

fn emit(app: &AppHandle, ev: AgentEvent) {
    let _ = app.emit("agent", ev);
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn title_from(text: &str) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 60 {
        format!("{}…", t.chars().take(58).collect::<String>())
    } else if t.is_empty() {
        "New chat".into()
    } else {
        t
    }
}

pub fn new_session(project: &str, provider: &str, model: &str, project_id: Option<String>) -> Session {
    Session {
        id: uuid::Uuid::new_v4().to_string(),
        project: project.to_string(),
        title: "New chat".into(),
        created_at: now(),
        updated_at: now(),
        provider: provider.into(),
        model: model.into(),
        messages: vec![],
        runs: vec![],
        usage: Usage::default(),
        project_id,
    }
}

fn system_prompt(root: &Path) -> String {
    let os = std::env::consts::OS;
    let date = chrono::Utc::now().format("%Y-%m-%d");
    let mut s = format!(
        "You are Casylum, an expert software engineer working inside the user's project on their computer.\n\
         Project root: {root}\nOS: {os}\nDate: {date}\n\n\
         How to work:\n\
         - Explore before changing: use list_dir, search and read_file to understand the code.\n\
         - For multi-step tasks, call update_plan first and keep it current. Give each step a short title and a one-sentence description.\n\
         - Make focused changes with edit_file; use write_file for new files.\n\
         - Verify your work with run_command (build, tests, linters) when the project has them.\n\
         - Paths are relative to the project root. Never touch files outside it.\n\
         - Be concise. When done, summarize what changed and anything the user should check.\n",
        root = root.display()
    );
    for name in ["CASYLUM.md", "AGENTS.md", "CLAUDE.md"] {
        if let Ok(text) = std::fs::read_to_string(root.join(name)) {
            let text: String = text.chars().take(20_000).collect();
            s.push_str(&format!("\nProject instructions from {name}:\n<project_instructions>\n{text}\n</project_instructions>\n"));
            break;
        }
    }
    s
}

/// Skills, agents and standing instructions from the user's folders and
/// installed plugins.
fn extensions_prompt(skills: &[Skill], agents: &[Agent], plugins: &[Loaded]) -> String {
    let short = |s: &str| s.replace('\n', " ").chars().take(600).collect::<String>();
    let mut s = String::new();
    if !skills.is_empty() {
        s.push_str("\nAvailable skills. When a task matches one, call use_skill with its name before starting:\n");
        for sk in skills {
            s.push_str(&format!("- {}: {}\n", sk.name, short(&sk.description)));
        }
    }
    if !agents.is_empty() {
        s.push_str("\nAvailable agents. Hand a self-contained task to one with run_agent when it fits; it sees only the task you write:\n");
        for a in agents {
            s.push_str(&format!("- {}: {}\n", a.name, short(&a.description)));
        }
    }
    for p in plugins {
        for (file, text) in &p.parts.context {
            s.push_str(&format!("\n<plugin_instructions plugin=\"{}\" file=\"{file}\">\n{text}\n</plugin_instructions>\n", p.record.name));
        }
    }
    s
}

fn run_agent_spec() -> ToolSpec {
    ToolSpec {
        name: "run_agent".into(),
        description: "Give a task to one of the available agents and get its report back. Write the task so it stands on its own.".into(),
        schema: json!({"type": "object", "properties": {
            "agent": {"type": "string", "description": "The agent's name"},
            "task": {"type": "string", "description": "What to do, with the context it needs"}
        }, "required": ["agent", "task"]}),
    }
}

/// The instructions behind `/name args`, when the message is a command.
async fn expand_command(text: &str, project: &str, mcp: &Arc<Manager>) -> Result<Option<Block>> {
    let Some((name, rest)) = crate::commands::invocation(text) else { return Ok(None) };
    mcp.wait_ready(std::time::Duration::from_secs(15)).await;
    let block = |name: &str, body: String| Block::File {
        name: format!("/{name}"),
        text: format!("The user ran the /{name} command. Follow these instructions.\n\n{body}"),
    };
    let prompts = mcp.prompts();
    if let Some((server, prompt)) = prompts.iter().find(|(s, p)| format!("{s}:{}", p.name) == name) {
        let mut parts = crate::commands::split_args(rest);
        // The last argument takes everything left over.
        if !prompt.args.is_empty() && parts.len() > prompt.args.len() {
            let tail = parts.split_off(prompt.args.len() - 1).join(" ");
            parts.push(tail);
        }
        let args: Vec<(String, String)> = prompt.args.iter().cloned().zip(parts).collect();
        return Ok(Some(block(name, mcp.get_prompt(server, &prompt.name, &args).await?)));
    }
    let commands = crate::commands::list(Some(project), &settings::load().disabled_skills);
    let Some(cmd) = crate::commands::find(&commands, name) else { return Ok(None) };
    let body = match &cmd.body {
        CommandBody::Text(t) => crate::commands::render(t, rest),
        CommandBody::Skill(skill) => crate::commands::render(&crate::skills::render(skill)?, rest),
        _ => return Ok(None),
    };
    Ok(Some(block(&cmd.name, body)))
}

/// What one tool call needs: where it runs, what may run without asking and
/// the hooks around it. Shared by the chat's loop and by agents it starts.
struct Exec<'a> {
    app: &'a AppHandle,
    state: &'a Arc<AgentState>,
    mcp: &'a Arc<Manager>,
    sid: &'a str,
    root: Option<&'a Path>,
    whole_pc: bool,
    cancel: &'a CancellationToken,
    checkpoint: &'a mut Checkpoint,
    always: &'a mut HashSet<String>,
    hooks: &'a [Hook],
}

impl Exec<'_> {
    fn notices(&self, errors: Vec<String>) {
        for message in errors {
            emit(self.app, AgentEvent::Notice { session_id: self.sid.to_string(), message });
        }
    }

    async fn hook(&self, event: &str, tool: Option<&str>, payload: Value) -> crate::hooks::Outcome {
        if self.hooks.is_empty() {
            return Default::default();
        }
        let mut out = tokio::select! {
            o = crate::hooks::run(self.hooks, event, tool, payload, self.root, self.sid) => o,
            _ = self.cancel.cancelled() => Default::default(),
        };
        self.notices(std::mem::take(&mut out.errors));
        out
    }

    /// Run one call: hooks, the user's permission, the tool. `card` is the id
    /// of the step the chat shows it under.
    async fn call(&mut self, card: &str, name: &str, input: &Value) -> ToolOutput {
        let pre = self.hook("PreToolUse", Some(name), json!({"tool_input": input})).await;
        if let Some(why) = pre.block {
            return ToolOutput::err(format!("A plugin hook blocked this: {why}"));
        }
        let mode = settings::load().permission_mode;
        let is_mcp = crate::mcp::is_mcp_tool(name);
        let risk = if is_mcp {
            if self.mcp.is_safe(name) { Risk::Read } else { Risk::Command }
        } else {
            tools::risk(name)
        };
        // "Always allow" covers every edit, every command, or one MCP tool.
        let class = match (is_mcp, risk) {
            (true, _) => name.to_string(),
            (false, Risk::Edit) => "edits".to_string(),
            (false, _) => "commands".to_string(),
        };
        let needs_ok = match (risk, mode) {
            (Risk::Read, _) => false,
            (_, PermissionMode::FullAuto) => false,
            (Risk::Edit, PermissionMode::AutoEdit) => false,
            _ => !self.always.contains(&class),
        };
        if needs_ok {
            let request_id = uuid::Uuid::new_v4().to_string();
            let (tx, rx) = oneshot::channel();
            self.state.approvals.lock().insert(request_id.clone(), tx);
            emit(self.app, AgentEvent::Approval { session_id: self.sid.to_string(), request_id: request_id.clone(), tool_use_id: card.to_string(), name: name.to_string(), input: input.clone() });
            let decision = tokio::select! {
                d = rx => d.unwrap_or(Decision::Deny),
                _ = self.cancel.cancelled() => Decision::Deny,
            };
            self.state.approvals.lock().remove(&request_id);
            match decision {
                Decision::Deny => {
                    return ToolOutput::err(if self.cancel.is_cancelled() { "Stopped by the user." } else { "The user declined this action. Ask them how to proceed or try a different approach." });
                }
                Decision::AllowAlways => {
                    self.always.insert(class);
                }
                Decision::Allow => {}
            }
        }
        if is_mcp && input.get("__invalid").is_some() {
            return ToolOutput::err("The tool input was not valid JSON (it may have been cut off). Please retry.");
        }
        let running = AgentEvent::ToolRunning { session_id: self.sid.to_string(), tool_use_id: card.to_string() };
        // Stop must end a long command too, not wait for it to finish.
        let mut out = if is_mcp {
            emit(self.app, running);
            tokio::select! {
                o = self.mcp.call(name, input) => o,
                _ = self.cancel.cancelled() => ToolOutput::err("Stopped by the user."),
            }
        } else {
            // Skills can be read from any chat; the rest needs a folder.
            let none = PathBuf::new();
            let Some(root) = self.root.or((name == "use_skill").then_some(none.as_path())) else {
                return ToolOutput::err(NO_FOLDER);
            };
            emit(self.app, running);
            let disabled = settings::load().disabled_skills;
            let read_roots = crate::plugins::Store::default()
                .read_roots()
                .into_iter()
                .chain(crate::skills::list(Some(&root.to_string_lossy()), &disabled).into_iter().filter(|s| s.enabled).map(|s| PathBuf::from(s.dir)))
                .collect::<Vec<_>>();
            let mut ctx = ToolCtx { root, unrestricted: self.whole_pc, disabled_skills: &disabled, read_roots: &read_roots, checkpoint: self.checkpoint };
            tokio::select! {
                o = tools::run(name, input, &mut ctx) => o,
                _ = self.cancel.cancelled() => ToolOutput::err("Stopped by the user."),
            }
        };
        let post = self.hook("PostToolUse", Some(name), json!({"tool_input": input, "tool_response": out.content})).await;
        for extra in pre.context.iter().chain(&post.context).chain(post.block.iter()) {
            out.content.push_str(&format!("\n\n<hook_feedback>\n{extra}\n</hook_feedback>"));
        }
        out
    }
}

/// An agent's own short conversation: it gets the task, works with its tools
/// and hands back its last reply.
async fn run_subagent(exec: &mut Exec<'_>, http: &reqwest::Client, args: &SendArgs, card: &str, input: &Value, usage: &mut Vec<Usage>) -> ToolOutput {
    let wanted = input["agent"].as_str().unwrap_or_default();
    let task = input["task"].as_str().unwrap_or_default();
    let project = exec.root.map(|r| r.to_string_lossy().to_string());
    let agents = crate::subagents::list(project.as_deref());
    let Some(agent) = agents.iter().find(|a| a.name == wanted).or_else(|| agents.iter().find(|a| a.name.rsplit(':').next() == Some(wanted))) else {
        return ToolOutput::err(format!("No agent named '{wanted}'."));
    };
    if task.trim().is_empty() {
        return ToolOutput::err("Give the agent a task.");
    }
    let settings = settings::load();
    let skills: Vec<Skill> = crate::skills::list(project.as_deref(), &settings.disabled_skills).into_iter().filter(|s| s.enabled && s.model_invocable).collect();
    let mut system = match exec.root {
        Some(root) => system_prompt(root),
        None => chat_prompt(),
    };
    system.push_str(&extensions_prompt(&skills, &[], &[]));
    system.push_str(&format!(
        "\nYou are working as the \"{}\" agent on one task for the main assistant. It only sees your final reply, so put your findings and what you changed there.\n\n{}",
        agent.name, agent.prompt
    ));
    let mut specs = if exec.root.is_some() { tools::specs() } else { tools::specs().into_iter().filter(|t| t.name == "use_skill").collect() };
    specs.extend(exec.mcp.specs());
    specs.retain(|t| agent.allows(&t.name));

    let sub_sid = format!("{}:{card}", exec.sid);
    let provider_id = args.provider.clone();
    let keys = tokio::task::spawn_blocking(move || crate::keys::list(&provider_id)).await.unwrap_or_default();
    let mut messages = vec![Message::user_text(task)];
    let mut steps: Vec<String> = vec![];
    let mut report = String::new();
    // The start of a report that is being continued after an output limit.
    let mut report_so_far = String::new();
    let mut limit_hits = 0;
    let mut failed = None;
    for round in 0.. {
        if exec.cancel.is_cancelled() {
            failed = Some("Stopped by the user.".to_string());
            break;
        }
        if round == MAX_AGENT_STEPS {
            report.push_str("\n\n(The agent reached its step limit before finishing.)");
            break;
        }
        let wired = wire_messages(&messages);
        let req = TurnRequest {
            provider: &args.provider,
            model: &args.model,
            system: &system,
            messages: &wired,
            tools: &specs,
            api_key: None,
            base_url: crate::providers::base_url(&args.provider, &settings),
            thinking: &settings.thinking,
            session_id: &sub_sid,
            saving: crate::providers::Saving::from_settings(&settings),
        };
        let mut ignore = |_: StreamDelta| {};
        let mut switched = |_: crate::providers::failover::Switch| {};
        let turn = tokio::select! {
            r = providers::failover::stream_turn_with_keys(http, req, &keys, &mut ignore, &mut switched) => r,
            _ = exec.cancel.cancelled() => Err(anyhow!("Stopped by the user.")),
        };
        let mut turn = match turn {
            Ok(t) => t,
            Err(e) => {
                failed = Some(format!("The agent stopped: {}", crate::net::describe(&e)));
                break;
            }
        };
        match crate::pricing::cost(&args.provider, &args.model, &turn.usage) {
            Some((usd, peak)) => {
                turn.usage.cost_usd = usd;
                turn.usage.peak_turns = u32::from(peak);
            }
            None => turn.usage.unpriced = true,
        }
        usage.push(turn.usage.clone());
        let text: Vec<&str> = turn.content.iter().filter_map(|b| if let Block::Text { text } = b { Some(text.as_str()) } else { None }).collect();
        if !text.is_empty() {
            report = format!("{report_so_far}{}", text.join("\n"));
        }
        let hit_limit = turn.stop == StopReason::MaxTokens;
        limit_hits = if hit_limit { limit_hits + 1 } else { 0 };
        let uses: Vec<(String, String, Value)> = turn.content.iter().filter_map(|b| match b {
            Block::ToolUse { id, name, input, .. } => Some((id.clone(), name.clone(), input.clone())),
            _ => None,
        }).collect();
        if uses.is_empty() {
            if !hit_limit {
                break;
            }
            let blank = is_blank(&turn.content);
            if !may_continue(limit_hits, blank) {
                report.push_str("\n\n(The agent's reply was cut off at the model's output limit.)");
                break;
            }
            if blank {
                messages.push(Message::user_text(NO_OUTPUT));
                continue;
            }
            if !text.is_empty() {
                report_so_far = format!("{report}\n");
            }
            messages.push(Message { role: Role::Assistant, content: turn.content.clone() });
            messages.push(Message { role: Role::User, content: vec![Block::OutputLimit { continued: true }] });
            continue;
        }
        report_so_far.clear();
        messages.push(Message { role: Role::Assistant, content: turn.content.clone() });
        let mut results = vec![];
        let cut_call = cut_call(&turn);
        for (id, name, input) in uses {
            let out = if cut_call.as_deref() == Some(id.as_str()) {
                ToolOutput::err(CUT_CALL)
            } else if !specs.iter().any(|t| t.name == name) {
                ToolOutput::err(format!("This agent can't use {name}."))
            } else {
                let what = ["path", "command", "pattern", "name", "query", "uri"].iter().find_map(|k| input[*k].as_str()).unwrap_or_default();
                steps.push(format!("{name} {}", what.chars().take(120).collect::<String>()).trim().to_string());
                exec.call(card, &name, &input).await
            };
            results.push(Block::ToolResult { tool_use_id: id, content: out.content, is_error: out.is_error, meta: None });
        }
        if hit_limit {
            results.push(Block::OutputLimit { continued: true });
        }
        messages.push(Message { role: Role::User, content: results });
    }
    crate::providers::anthropic::forget(&sub_sid);
    let meta = Some(json!({"kind": "agent", "agent": agent.name, "steps": steps}));
    match failed {
        Some(why) => ToolOutput { content: format!("{why}\n{report}").trim().to_string(), is_error: true, meta },
        None => ToolOutput { content: if report.trim().is_empty() { "The agent finished without a report.".into() } else { report }, is_error: false, meta },
    }
}

/// Model turns an agent may take on one task.
const MAX_AGENT_STEPS: usize = 40;

/// Output limits a run may hit in a row before it stops and waits for the
/// user, so a model that never finishes can't spend without end.
const MAX_AUTO_CONTINUES: usize = 10;

/// The same, for replies that used the whole limit without writing anything:
/// there is nothing to go on from, so more tries rarely help.
const MAX_BLANK_CONTINUES: usize = 2;

const CUT_CALL: &str = "You reached your output limit before this call was finished, so it did not run. Send it again in smaller pieces: for example, write a long file in several calls.";

const NO_OUTPUT: &str = "You used your whole output limit on reasoning before writing anything, and that reasoning is gone. Reason briefly this time, then answer or act right away.";

/// Whether a reply that hit the output limit (for the `hits`th time in a row)
/// is continued without asking. Reads the setting afresh, so switching it off
/// during a long reply works for that reply.
fn may_continue(hits: usize, blank: bool) -> bool {
    hits <= if blank { MAX_BLANK_CONTINUES } else { MAX_AUTO_CONTINUES } && settings::load().auto_continue
}

fn limit_notice(hits: usize, blank: bool) -> String {
    if blank {
        "The model used its whole output limit on thinking and wrote nothing. Try a lower thinking level or a smaller task.".into()
    } else if hits > MAX_AUTO_CONTINUES {
        format!("The model reached its output limit {hits} times in a row, so Casylum stopped. Send a message to let it continue.")
    } else {
        "The reply reached the model's output limit and was cut off. Ask it to continue.".into()
    }
}

/// Nothing the user or the model could make use of.
fn is_blank(content: &[Block]) -> bool {
    content.iter().all(|b| match b {
        Block::Text { text: t } | Block::Thinking { thinking: t, .. } => t.trim().is_empty(),
        Block::RedactedThinking { .. } => true,
        _ => false,
    })
}

/// The tool call the output limit cut off, by id. Blocks arrive in order, so
/// only the last one can be unfinished; calls before it are complete.
fn cut_call(turn: &Turn) -> Option<String> {
    match turn.content.last() {
        Some(Block::ToolUse { id, .. }) if turn.stop == StopReason::MaxTokens => Some(id.clone()),
        _ => None,
    }
}

const BAD_CALL: &str = "Your last tool call could not be read. Call the tool again using the tool-calling format, with arguments as a single valid JSON object that matches the tool's schema.";

const NO_FOLDER: &str = "No project folder is open in this chat, so file and shell tools are unavailable. Ask the user to open a folder.";

fn chat_prompt() -> String {
    let os = std::env::consts::OS;
    let date = chrono::Utc::now().format("%Y-%m-%d");
    format!(
        "You are Casylum, an expert software engineer and helpful assistant.\n\
         OS: {os}\nDate: {date}\n\n\
         No folder is chosen for this chat, so you cannot read files, edit code or run commands. \
         Answer questions, explain, and write code in your replies. If the user asks for something that needs their files, \
         tell them to either choose a folder for this chat (folder button at the top of the sidebar, or Ctrl+O), \
         or switch the mode under the message box to Full auto, which gives you their whole computer.\n\
         Be concise.\n"
    )
}

/// Providers want roles to alternate, but a chat can hold user messages in a
/// row (after an error, or when the user deletes a reply). Join them for the
/// request; storage keeps them apart.
fn wire_messages(messages: &[Message]) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::with_capacity(messages.len());
    for m in &with_notes(messages) {
        match out.last_mut() {
            Some(last) if last.role == Role::User && m.role == Role::User => {
                let mut all = std::mem::take(&mut last.content);
                all.extend(m.content.iter().cloned());
                // Tool results must lead a user message.
                let (mut results, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|b| matches!(b, Block::ToolResult { .. }));
                results.extend(rest);
                last.content = results;
            }
            _ => out.push(m.clone()),
        }
    }
    out
}

/// How much cut-off reasoning is handed back to the model. The end matters
/// most: it is what the model was doing when the run stopped.
const MAX_CUT_THINKING: usize = 24_000;

/// Replace each `Interrupted` and `OutputLimit` marker with a note to the
/// model. Providers refuse or ignore reasoning that isn't signed or complete,
/// so what the model was thinking when it was cut off has to go back as plain
/// text.
fn with_notes(messages: &[Message]) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::with_capacity(messages.len());
    for (i, m) in messages.iter().enumerate() {
        if let Some(continued) = limit_marker(m) {
            let mut content: Vec<Block> = m.content.iter().filter(|b| !matches!(b, Block::OutputLimit { .. })).cloned().collect();
            // After a cut-off tool call its result already says what to do.
            if !content.iter().any(|b| matches!(b, Block::ToolResult { .. })) {
                let reply = i.checked_sub(1).map(|p| &messages[p]).filter(|p| p.role == Role::Assistant);
                // The user may have written something since, if going on failed.
                let go_on = continued && !messages.get(i + 1).is_some_and(|n| n.role == Role::User);
                content.push(Block::Text { text: limit_note(go_on, reply.map_or(&[], |r| &r.content)) });
            }
            out.push(Message { role: Role::User, content });
            continue;
        }
        if m.role == Role::Assistant && messages.get(i + 1).and_then(limit_marker).is_some() {
            // Anthropic refuses a reply that ends in reasoning; the note has it.
            let content = m.content[..replayable(&m.content)].to_vec();
            if !content.is_empty() {
                out.push(Message { role: Role::Assistant, content });
            }
            continue;
        }
        let Some((by_user, tool)) = m.content.iter().find_map(|b| match b {
            Block::Interrupted { by_user, tool } => Some((*by_user, tool.as_deref())),
            _ => None,
        }) else {
            out.push(m.clone());
            continue;
        };
        // Stopped mid-reply, the reasoning is in this message. Stopped while
        // tools ran, it is in the reply that called them.
        let source = if m.role == Role::Assistant { Some(m) } else { i.checked_sub(1).map(|p| &messages[p]).filter(|p| p.role == Role::Assistant) };
        let note = Block::Text { text: interruption_note(by_user, tool, source.map_or(&[], |s| &s.content)) };
        let mut content: Vec<Block> = m.content.iter().filter(|b| !matches!(b, Block::Interrupted { .. })).cloned().collect();
        if m.role == Role::User {
            content.push(note);
            out.push(Message { role: Role::User, content });
            continue;
        }
        // Only the reply's text can be replayed as the model's own words.
        content.retain(|b| matches!(b, Block::Text { text } if !text.trim().is_empty()));
        if !content.is_empty() {
            out.push(Message { role: Role::Assistant, content });
        }
        out.push(Message { role: Role::User, content: vec![note] });
    }
    out
}

/// Whether a message marks an output limit, and if so whether the model went
/// on by itself.
fn limit_marker(m: &Message) -> Option<bool> {
    m.content.iter().find_map(|b| match b {
        Block::OutputLimit { continued } => Some(*continued),
        _ => None,
    })
}

/// How many of a cut-off reply's blocks can go back as they are: all but the
/// reasoning (or blank text) at its end.
fn replayable(content: &[Block]) -> usize {
    content
        .iter()
        .rposition(|b| match b {
            Block::Text { text } => !text.trim().is_empty(),
            Block::Thinking { .. } | Block::RedactedThinking { .. } => false,
            _ => true,
        })
        .map_or(0, |i| i + 1)
}

/// The hidden "continue" after a reply that hit the output limit.
fn limit_note(go_on: bool, reply: &[Block]) -> String {
    let kept = replayable(reply);
    let mut s = String::from("<output_limit>\nYour last reply reached the output limit and was cut off.");
    s.push_str(&thinking_so_far(reply.iter().enumerate().filter_map(|(i, b)| match b {
        Block::Thinking { thinking, signature } if i >= kept || signature.as_deref().unwrap_or("").is_empty() => Some(thinking.as_str()),
        _ => None,
    })));
    s.push_str("\nThis note is from the app, not the user. ");
    s.push_str(match (go_on, kept > 0) {
        (true, true) => "Continue from exactly where the reply stopped. Don't repeat or recap what you already wrote, and don't mention the cut. If it stopped inside a code block, open the block again first.",
        (true, false) => "Continue from there: don't start the reasoning over, bring it to a decision, then answer or act.",
        (false, _) => "Follow the user's next message. If it continues this work, pick up from here instead of starting over.",
    });
    s.push_str("\n</output_limit>");
    s
}

/// The end of the model's unfinished reasoning, for a note; empty without any.
fn thinking_so_far<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let thinking = parts.map(str::trim).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    if thinking.is_empty() {
        return String::new();
    }
    let skip = thinking.chars().count().saturating_sub(MAX_CUT_THINKING);
    let tail: String = thinking.chars().skip(skip).collect();
    format!("\nYour thinking up to that point:\n<thinking_so_far>\n{}{tail}\n</thinking_so_far>", if skip > 0 { "…" } else { "" })
}

fn interruption_note(by_user: bool, tool: Option<&str>, content: &[Block]) -> String {
    let mut s = String::from("<interrupted>\n");
    s.push_str(if by_user {
        "The user pressed Stop while you were working, so your last step was cut off."
    } else {
        "An error cut off your last step before you finished."
    });
    if let Some(t) = tool {
        s.push_str(&format!(" You were writing a call to {t}; it did not run."));
    }
    // Signed reasoning is replayed by the adapter itself.
    s.push_str(&thinking_so_far(content.iter().filter_map(|b| match b {
        Block::Thinking { thinking, signature } if signature.as_deref().unwrap_or("").is_empty() => Some(thinking.as_str()),
        _ => None,
    })));
    s.push_str("\nThis note is from the app, not the user. Follow the user's next message. If it continues this work, pick up from here instead of starting over.\n</interrupted>");
    s
}

/// What a reply has streamed so far, kept so that stopping it or losing the
/// connection doesn't throw it away.
#[derive(Default)]
struct CutOff {
    thinking: String,
    text: String,
    tool: Option<String>,
}

impl CutOff {
    fn add(&mut self, d: &StreamDelta) {
        match d {
            StreamDelta::Text(t) => self.text.push_str(t),
            StreamDelta::Thinking(t) => self.thinking.push_str(t),
            StreamDelta::ToolStarted { name } => self.tool = Some(name.clone()),
        }
    }

    /// The unfinished reply as a message, or `None` if nothing had arrived.
    fn into_message(self, by_user: bool) -> Option<Message> {
        let mut content = vec![];
        if !self.thinking.trim().is_empty() {
            // No signature: it only arrives with a finished block, and the
            // reasoning goes back to the model in the note instead.
            content.push(Block::Thinking { thinking: self.thinking, signature: None });
        }
        if !self.text.trim().is_empty() {
            content.push(Block::Text { text: self.text });
        }
        if content.is_empty() && self.tool.is_none() {
            return None;
        }
        content.push(Block::Interrupted { by_user, tool: self.tool });
        Some(Message { role: Role::Assistant, content })
    }
}

fn pc_prompt(home: &Path) -> String {
    let os = std::env::consts::OS;
    let date = chrono::Utc::now().format("%Y-%m-%d");
    format!(
        "You are Casylum, an expert software engineer working on the user's computer.\n\
         OS: {os}\nDate: {date}\nHome folder: {home}\n\n\
         The user turned on Full auto without choosing a folder, so you have access to their whole computer: \
         you can read, write and edit files anywhere and run commands without asking. \
         Relative paths and commands start in the home folder; use absolute paths (or ~/...) for anything else. \
         To run a command somewhere else, cd there inside the command.\n\n\
         How to work:\n\
         - Explore before changing: use list_dir, search and read_file.\n\
         - For multi-step tasks, call update_plan first and keep it current.\n\
         - Be careful: never delete or overwrite files the user didn't ask you to touch, and avoid system folders unless asked.\n\
         - Be concise. When done, summarize what changed and where.\n",
        home = home.display()
    )
}

pub struct SendArgs {
    pub session_id: String,
    pub text: String,
    /// Images and files attached to this message.
    pub attachments: Vec<Block>,
    pub provider: String,
    pub model: String,
}

pub async fn run_agent(app: AppHandle, state: Arc<AgentState>, http: reqwest::Client, mcp: Arc<Manager>, args: SendArgs) {
    let sid = args.session_id.clone();
    let cancel = CancellationToken::new();
    {
        let mut running = state.running.lock();
        if running.contains_key(&sid) {
            emit(&app, AgentEvent::Error { session_id: sid, message: "This chat is already running.".into() });
            return;
        }
        running.insert(sid.clone(), cancel.clone());
    }
    let run_id = uuid::Uuid::new_v4().to_string();
    emit(&app, AgentEvent::Started { session_id: sid.clone(), run_id: run_id.clone() });

    let result = drive(&app, &state, &http, &mcp, &args, &run_id, &cancel).await;
    let (files_changed, err) = match result {
        Ok(n) => (n, None),
        Err(e) => (0, Some(crate::net::describe(&e))),
    };
    if let Some(message) = err {
        emit(&app, AgentEvent::Error { session_id: sid.clone(), message });
    }
    state.running.lock().remove(&sid);
    keep_cache_warm(&state, &http, &args.provider, &sid);
    emit(&app, AgentEvent::Done { session_id: sid, run_id, files_changed, stopped: cancel.is_cancelled() });
}

/// After a reply, keep the chat's prompt cache alive for a while so a reply
/// that comes a few minutes later reads the conversation instead of paying to
/// write it again. Stops when the chat sends a new request, when the time is
/// up, or when a refresh finds nothing to read.
fn keep_cache_warm(state: &Arc<AgentState>, http: &reqwest::Client, provider: &str, sid: &str) {
    use crate::providers::anthropic;
    let s = settings::load();
    let anthropic_api = crate::providers::info_in(provider, &s).map(|p| p.kind == crate::providers::Kind::Anthropic).unwrap_or(false);
    if !anthropic_api || !s.prompt_cache || s.cache_keepalive_min == 0 {
        anthropic::forget(sid);
        return;
    }
    let Some(gen) = anthropic::warm_gen(sid) else { return };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(u64::from(s.cache_keepalive_min) * 60);
    let (state, http, sid) = (state.clone(), http.clone(), sid.to_string());
    tauri::async_runtime::spawn(async move {
        while let Some(wait) = anthropic::next_refresh(&sid, gen) {
            if std::time::Instant::now() + wait > deadline {
                break;
            }
            tokio::time::sleep(wait).await;
            if state.running.lock().contains_key(&sid) {
                break;
            }
            match anthropic::keep_warm(&http, &sid, gen).await {
                Ok(true) => {}
                _ => break,
            }
        }
    });
}

async fn drive(
    app: &AppHandle,
    state: &Arc<AgentState>,
    http: &reqwest::Client,
    mcp: &Arc<Manager>,
    args: &SendArgs,
    run_id: &str,
    cancel: &CancellationToken,
) -> Result<usize> {
    let sid = &args.session_id;
    let mut session = load_session(sid)?;
    // A chat with a folder works inside it. Without one, Full auto gets the
    // whole computer (starting in the home folder); other modes just chat.
    let whole_pc = session.project.is_empty() && settings::load().permission_mode == PermissionMode::FullAuto;
    let root = if !session.project.is_empty() {
        Some(PathBuf::from(&session.project))
    } else if whole_pc {
        Some(dirs::home_dir().unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" })))
    } else {
        None
    };
    if let Some(root) = &root {
        if !root.is_dir() {
            return Err(anyhow!("Project folder not found: {}", root.display()));
        }
    }
    session.provider = args.provider.clone();
    session.model = args.model.clone();
    if session.messages.is_empty() {
        let first_file = args.attachments.iter().find_map(|b| match b {
            Block::Image { name, .. } | Block::File { name, .. } => Some(name.as_str()),
            _ => None,
        });
        session.title = title_from(if args.text.trim().is_empty() { first_file.unwrap_or("") } else { &args.text });
    }
    let mut content = vec![];
    if !args.text.trim().is_empty() {
        content.push(Block::Text { text: args.text.clone() });
    }
    // A command's instructions are named "/name", which no real file can be.
    // Retrying a message brings the old ones back; they are read afresh.
    content.extend(args.attachments.iter().filter(|b| b.is_attachment() && !matches!(b, Block::File { name, .. } if name.starts_with('/'))).cloned());
    if content.is_empty() {
        return Err(anyhow!("Nothing to send."));
    }
    content.extend(expand_command(&args.text, &session.project, mcp).await?);

    let hooks = crate::hooks::load();
    let mut checkpoint: Checkpoint = HashMap::new();
    let mut always: HashSet<String> = HashSet::new();
    let mut session_context = state.session_context.lock().get(sid).cloned();
    if !hooks.is_empty() {
        let exec = Exec { app, state, mcp, sid, root: root.as_deref(), whole_pc, cancel, checkpoint: &mut checkpoint, always: &mut always, hooks: &hooks };
        if session_context.is_none() {
            let source = if session.messages.is_empty() { "startup" } else { "resume" };
            let started = exec.hook("SessionStart", None, json!({"source": source})).await.context.join("\n\n");
            state.session_context.lock().insert(sid.clone(), started.clone());
            session_context = Some(started);
        }
        let submitted = exec.hook("UserPromptSubmit", None, json!({"prompt": args.text})).await;
        if let Some(why) = submitted.block {
            return Err(anyhow!("A plugin hook blocked this message: {why}"));
        }
        if !submitted.context.is_empty() {
            content.push(Block::File { name: "hook context".into(), text: submitted.context.join("\n\n") });
        }
    }
    // Kept as its own message so it can be edited or deleted on its own;
    // `wire_messages` joins it with a trailing user message for the provider.
    session.messages.push(Message { role: Role::User, content });
    session.updated_at = now();
    save_session(&session)?;
    emit(app, AgentEvent::Message { session_id: sid.clone(), message: session.messages.last().unwrap().clone() });

    let group = session.project_id.as_deref().and_then(crate::projects::get);
    tokio::select! {
        _ = mcp.wait_ready(std::time::Duration::from_secs(15)) => {}
        _ = cancel.cancelled() => {}
    }
    // Prices for the usage meter: loaded from disk, refreshed once a day.
    {
        let http = http.clone();
        tauri::async_runtime::spawn(async move { crate::pricing::ensure(&http).await });
    }

    let finish = |session: &mut Session, checkpoint: &Checkpoint| -> Result<usize> {
        if !checkpoint.is_empty() {
            session.runs.push(Run::new(run_id, checkpoint));
        }
        session.updated_at = now();
        save_session(session)?;
        Ok(checkpoint.len())
    };

    let keep_partial = |session: &mut Session, partial: &Mutex<CutOff>, by_user: bool| {
        if let Some(m) = std::mem::take(&mut *partial.lock()).into_message(by_user) {
            session.messages.push(m.clone());
            emit(app, AgentEvent::Message { session_id: sid.clone(), message: m });
        }
    };

    // Set when the model's tool call couldn't be read; sent once with the
    // next request (not saved) so the model tries again.
    let mut nudge: Option<&str> = None;
    let mut retries = 0;
    let mut limit_hits = 0;
    let mut steps = 0;
    let mut stop_hook_used = false;
    loop {
        if steps == MAX_STEPS {
            emit(app, AgentEvent::Notice { session_id: sid.clone(), message: format!("Stopped after {MAX_STEPS} steps. Send a message to let it continue.") });
            break;
        }
        steps += 1;
        if cancel.is_cancelled() {
            return finish(&mut session, &checkpoint);
        }
        let settings = settings::load();
        let base_url = crate::providers::base_url(&args.provider, &settings);
        let mut system = match &root {
            Some(home) if whole_pc => pc_prompt(home),
            Some(root) => system_prompt(root),
            None => chat_prompt(),
        };
        if let Some(g) = &group {
            system.push_str(&crate::projects::prompt_section(g));
        }
        let project = root.as_ref().map(|r| r.to_string_lossy().to_string());
        let skills: Vec<Skill> = crate::skills::list(project.as_deref(), &settings.disabled_skills).into_iter().filter(|s| s.enabled && s.model_invocable).collect();
        let agents = crate::subagents::list(project.as_deref());
        system.push_str(&extensions_prompt(&skills, &agents, &crate::plugins::Store::default().loaded()));
        if let Some(c) = session_context.as_deref().filter(|c| !c.is_empty()) {
            system.push_str(&format!("\n<session_context>\n{c}\n</session_context>\n"));
        }
        system.push_str(&mcp.prompt_section());
        // MCP tools, skills and agents work with or without a folder. Re-read
        // each step so a server that connects mid-run is picked up.
        let mut specs = tools::specs();
        if root.is_none() {
            specs.retain(|t| t.name == "use_skill" && !skills.is_empty());
        }
        if !agents.is_empty() {
            specs.push(run_agent_spec());
        }
        specs.extend(mcp.specs());
        let mut history = session.messages.clone();
        if let Some(n) = nudge.take() {
            history.push(Message::user_text(n));
        }
        let wired = wire_messages(&history);
        let req = TurnRequest {
            provider: &args.provider,
            model: &args.model,
            system: &system,
            messages: &wired,
            tools: &specs,
            api_key: None,
            base_url,
            thinking: &settings.thinking,
            session_id: sid,
            saving: crate::providers::Saving::from_settings(&settings),
        };
        let app2 = app.clone();
        let sid2 = sid.clone();
        let partial = Arc::new(Mutex::new(CutOff::default()));
        let partial2 = partial.clone();
        let mut on_delta = move |d: StreamDelta| {
            partial2.lock().add(&d);
            let ev = match d {
                StreamDelta::Text(text) => AgentEvent::TextDelta { session_id: sid2.clone(), text },
                StreamDelta::Thinking(text) => AgentEvent::ThinkingDelta { session_id: sid2.clone(), text },
                StreamDelta::ToolStarted { name } => AgentEvent::ToolStarted { session_id: sid2.clone(), name },
            };
            emit(&app2, ev);
        };
        let provider_name = crate::providers::info_in(&args.provider, &settings).map(|p| p.name).unwrap_or_else(|| args.provider.clone());
        let app3 = app.clone();
        let sid3 = sid.clone();
        let mut on_switch = move |sw: crate::providers::failover::Switch| {
            let message = format!("{provider_name} key {} {}; trying key {} of {}.", sw.from, sw.why, sw.to, sw.total);
            emit(&app3, AgentEvent::Notice { session_id: sid3.clone(), message });
        };
        let provider_id = args.provider.clone();
        let keys = tokio::task::spawn_blocking(move || crate::keys::list(&provider_id)).await.unwrap_or_default();
        let turn = tokio::select! {
            r = providers::failover::stream_turn_with_keys(http, req, &keys, &mut on_delta, &mut on_switch) => r,
            _ = cancel.cancelled() => {
                keep_partial(&mut session, &partial, true);
                return finish(&mut session, &checkpoint);
            }
        };
        let turn = match turn {
            Ok(t) => t,
            Err(e) => {
                keep_partial(&mut session, &partial, false);
                finish(&mut session, &checkpoint)?;
                return Err(e);
            }
        };

        let mut turn = turn;
        match crate::pricing::cost(&args.provider, &args.model, &turn.usage) {
            Some((usd, peak)) => {
                turn.usage.cost_usd = usd;
                turn.usage.peak_turns = u32::from(peak);
            }
            None => turn.usage.unpriced = true,
        }
        session.usage.add(&args.model, &turn.usage);
        // The next request carries this one's prompt plus its reply.
        session.usage.context_tokens = turn.usage.input_tokens + turn.usage.output_tokens;
        session.usage.context_window = crate::pricing::context_window(&args.provider, &args.model).unwrap_or(0);
        emit(app, AgentEvent::Usage { session_id: sid.clone(), turn: turn.usage.clone(), total: session.usage.clone() });

        let has_calls = turn.content.iter().any(|b| matches!(b, Block::ToolUse { .. }));
        if turn.stop == StopReason::BadToolCall && !has_calls {
            if retries < 2 {
                retries += 1;
                nudge = Some(BAD_CALL);
                if turn.content.iter().any(|b| matches!(b, Block::Text { .. })) {
                    let assistant = Message { role: Role::Assistant, content: turn.content.clone() };
                    session.messages.push(assistant.clone());
                    emit(app, AgentEvent::Message { session_id: sid.clone(), message: assistant });
                }
                continue;
            }
            finish(&mut session, &checkpoint)?;
            return Err(anyhow!("The model kept sending tool calls that couldn't be read. Try again, or pick a model with better tool support."));
        }
        let hit_limit = turn.stop == StopReason::MaxTokens;
        limit_hits = if hit_limit { limit_hits + 1 } else { 0 };
        if hit_limit && is_blank(&turn.content) {
            if may_continue(limit_hits, true) {
                nudge = Some(NO_OUTPUT);
                continue;
            }
            emit(app, AgentEvent::Notice { session_id: sid.clone(), message: limit_notice(limit_hits, true) });
            break;
        }
        let go_on = hit_limit && may_continue(limit_hits, false);
        if turn.content.is_empty() {
            if turn.stop == StopReason::Refusal {
                finish(&mut session, &checkpoint)?;
                return Err(anyhow!("The model declined this request."));
            }
            break;
        }
        let assistant = Message { role: Role::Assistant, content: turn.content.clone() };
        session.messages.push(assistant.clone());
        emit(app, AgentEvent::Message { session_id: sid.clone(), message: assistant });

        let uses: Vec<(String, String, Value)> = turn
            .content
            .iter()
            .filter_map(|b| match b {
                Block::ToolUse { id, name, input, .. } => Some((id.clone(), name.clone(), input.clone())),
                _ => None,
            })
            .collect();
        if uses.is_empty() {
            if turn.stop == StopReason::Refusal {
                finish(&mut session, &checkpoint)?;
                return Err(anyhow!("The model declined this request."));
            }
            if hit_limit {
                let msg = Message { role: Role::User, content: vec![Block::OutputLimit { continued: go_on }] };
                session.messages.push(msg.clone());
                session.updated_at = now();
                save_session(&session)?;
                emit(app, AgentEvent::Message { session_id: sid.clone(), message: msg });
                if go_on {
                    continue;
                }
                emit(app, AgentEvent::Notice { session_id: sid.clone(), message: limit_notice(limit_hits, false) });
            }
            // A Stop hook may send the model back to work, once per message.
            if !stop_hook_used && !hooks.is_empty() {
                stop_hook_used = true;
                let exec = Exec { app, state, mcp, sid, root: root.as_deref(), whole_pc, cancel, checkpoint: &mut checkpoint, always: &mut always, hooks: &hooks };
                if let Some(why) = exec.hook("Stop", None, json!({"stop_hook_active": false})).await.block {
                    let msg = Message { role: Role::User, content: vec![Block::File { name: "stop hook".into(), text: why }] };
                    session.messages.push(msg.clone());
                    emit(app, AgentEvent::Message { session_id: sid.clone(), message: msg });
                    continue;
                }
            }
            break;
        }

        let mut results = vec![];
        let cut_call = cut_call(&turn);
        for (id, name, input) in uses {
            if cancel.is_cancelled() || cut_call.as_deref() == Some(id.as_str()) {
                let why = if cancel.is_cancelled() { "Stopped by the user." } else { CUT_CALL };
                results.push(Block::ToolResult { tool_use_id: id, content: why.into(), is_error: true, meta: None });
                continue;
            }
            let mut exec = Exec { app, state, mcp, sid, root: root.as_deref(), whole_pc, cancel, checkpoint: &mut checkpoint, always: &mut always, hooks: &hooks };
            let out = if name == "run_agent" {
                let mut spent = vec![];
                emit(app, AgentEvent::ToolRunning { session_id: sid.clone(), tool_use_id: id.clone() });
                let out = run_subagent(&mut exec, http, args, &id, &input, &mut spent).await;
                for u in &spent {
                    session.usage.add(&args.model, u);
                    emit(app, AgentEvent::Usage { session_id: sid.clone(), turn: u.clone(), total: session.usage.clone() });
                }
                out
            } else {
                exec.call(&id, &name, &input).await
            };
            let block = Block::ToolResult { tool_use_id: id, content: out.content, is_error: out.is_error, meta: out.meta };
            emit(app, AgentEvent::ToolResult { session_id: sid.clone(), block: block.clone() });
            results.push(block);
        }
        if cancel.is_cancelled() {
            results.push(Block::Interrupted { by_user: true, tool: None });
        } else if hit_limit {
            results.push(Block::OutputLimit { continued: go_on });
        }
        let msg = Message { role: Role::User, content: results };
        session.messages.push(msg.clone());
        session.updated_at = now();
        save_session(&session)?;
        emit(app, AgentEvent::Message { session_id: sid.clone(), message: msg });
        if hit_limit && !go_on && !cancel.is_cancelled() {
            emit(app, AgentEvent::Notice { session_id: sid.clone(), message: limit_notice(limit_hits, false) });
            break;
        }
    }
    finish(&mut session, &checkpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_user_runs_with_tool_results_first() {
        let msgs = vec![
            Message::user_text("one"),
            Message { role: Role::Assistant, content: vec![Block::ToolUse { id: "t".into(), name: "x".into(), input: json!({}), provider_meta: None }] },
            Message { role: Role::User, content: vec![Block::ToolResult { tool_use_id: "t".into(), content: "ok".into(), is_error: false, meta: None }] },
            Message::user_text("two"),
            Message::user_text("three"),
        ];
        let w = wire_messages(&msgs);
        assert_eq!(w.len(), 3);
        assert!(matches!(&w[2].content[0], Block::ToolResult { .. }));
        assert!(matches!(&w[2].content[2], Block::Text { text } if text == "three"));
    }

    fn text_of(b: &Block) -> &str {
        match b {
            Block::Text { text } => text,
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn stopping_mid_reply_keeps_text_and_thinking() {
        let mut cut = CutOff::default();
        cut.add(&StreamDelta::Thinking("The bug is in ".into()));
        cut.add(&StreamDelta::Thinking("parse_date.".into()));
        cut.add(&StreamDelta::Text("I found it".into()));
        cut.add(&StreamDelta::ToolStarted { name: "edit_file".into() });
        let saved = cut.into_message(true).unwrap();
        // It must survive being written to disk and read back.
        let saved: Message = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        let w = wire_messages(&[Message::user_text("fix it"), saved, Message::user_text("go on")]);
        assert_eq!(w.len(), 3);
        assert_eq!(w[1].role, Role::Assistant);
        assert_eq!(w[1].content.len(), 1);
        assert_eq!(text_of(&w[1].content[0]), "I found it");
        let note = text_of(&w[2].content[0]);
        assert!(note.contains("The bug is in parse_date.") && note.contains("edit_file") && note.contains("pressed Stop"), "{note}");
        assert_eq!(text_of(&w[2].content[1]), "go on");
    }

    #[test]
    fn stopping_while_only_thinking_keeps_roles_alternating() {
        let mut cut = CutOff::default();
        cut.add(&StreamDelta::Thinking("plan A".into()));
        let w = wire_messages(&[Message::user_text("fix it"), cut.into_message(false).unwrap(), Message::user_text("go on")]);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].content.len(), 3);
        assert!(text_of(&w[0].content[1]).contains("plan A"));
        assert!(CutOff::default().into_message(true).is_none());
    }

    #[test]
    fn stopping_a_tool_hands_back_unsigned_thinking_only() {
        let chat = |signature: Option<String>| {
            vec![
                Message::user_text("fix it"),
                Message {
                    role: Role::Assistant,
                    content: vec![
                        Block::Thinking { thinking: "run the tests".into(), signature },
                        Block::ToolUse { id: "t".into(), name: "x".into(), input: json!({}), provider_meta: None },
                    ],
                },
                Message {
                    role: Role::User,
                    content: vec![
                        Block::ToolResult { tool_use_id: "t".into(), content: "Stopped by the user.".into(), is_error: true, meta: None },
                        Block::Interrupted { by_user: true, tool: None },
                    ],
                },
                Message::user_text("go on"),
            ]
        };
        let w = wire_messages(&chat(None));
        assert_eq!(w.len(), 3);
        assert!(matches!(&w[2].content[0], Block::ToolResult { .. }));
        assert!(text_of(&w[2].content[1]).contains("run the tests"));
        assert_eq!(text_of(&w[2].content[2]), "go on");
        // Signed reasoning is replayed as is, so the note doesn't repeat it.
        let w = wire_messages(&chat(Some("SIG".into())));
        assert!(!text_of(&w[2].content[1]).contains("run the tests"));
        assert!(matches!(&w[1].content[0], Block::Thinking { signature: Some(_), .. }));
    }

    fn reply(content: Vec<Block>) -> Message {
        Message { role: Role::Assistant, content }
    }

    fn limit(continued: bool) -> Message {
        // Through JSON, as it is stored.
        let m = Message { role: Role::User, content: vec![Block::OutputLimit { continued }] };
        serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap()
    }

    fn thought(t: &str, signature: Option<&str>) -> Block {
        Block::Thinking { thinking: t.into(), signature: signature.map(Into::into) }
    }

    #[test]
    fn a_cut_off_answer_is_continued_by_a_hidden_message() {
        let w = wire_messages(&[
            Message::user_text("write it"),
            reply(vec![thought("the plan", Some("SIG")), Block::Text { text: "part one".into() }]),
            limit(true),
            reply(vec![Block::Text { text: "part two".into() }]),
            Message::user_text("thanks"),
        ]);
        assert_eq!(w.iter().map(|m| m.role).collect::<Vec<_>>(), [Role::User, Role::Assistant, Role::User, Role::Assistant, Role::User]);
        assert_eq!(w[1].content.len(), 2);
        let note = text_of(&w[2].content[0]);
        assert!(note.contains("Continue from exactly where the reply stopped"), "{note}");
        // Signed reasoning went back with the reply.
        assert!(!note.contains("the plan"));
    }

    #[test]
    fn hitting_the_limit_while_thinking_hands_the_thinking_back() {
        // Signed or not, a reply can't end in reasoning.
        for sig in [None, Some(""), Some("SIG")] {
            let w = wire_messages(&[
                Message::user_text("build it"),
                reply(vec![thought("use WebGL2", sig)]),
                limit(true),
                reply(vec![thought("noise for the waves", sig)]),
                limit(true),
            ]);
            assert_eq!(w.len(), 1, "{sig:?}");
            assert_eq!(w[0].content.len(), 3);
            assert!(text_of(&w[0].content[1]).contains("use WebGL2"));
            let last = text_of(&w[0].content[2]);
            assert!(last.contains("noise for the waves") && last.contains("don't start the reasoning over"), "{last}");
        }
    }

    #[test]
    fn a_stop_at_the_limit_waits_for_the_user() {
        // Auto continue off, or on but the next request failed.
        for continued in [false, true] {
            let w = wire_messages(&[Message::user_text("a"), reply(vec![Block::Text { text: "part".into() }]), limit(continued), Message::user_text("b")]);
            assert_eq!(w.len(), 3);
            assert!(text_of(&w[2].content[0]).contains("Follow the user's next message"));
            assert_eq!(text_of(&w[2].content[1]), "b");
        }
    }

    #[test]
    fn only_the_last_call_is_cut_off() {
        let call = |id: &str| Block::ToolUse { id: id.into(), name: "x".into(), input: json!({}), provider_meta: None };
        let turn = |content, stop| Turn { content, stop, usage: Usage::default() };
        assert_eq!(cut_call(&turn(vec![call("a"), call("b")], StopReason::MaxTokens)).as_deref(), Some("b"));
        assert_eq!(cut_call(&turn(vec![call("a"), call("b")], StopReason::ToolUse)), None);
        assert_eq!(cut_call(&turn(vec![call("a"), Block::Text { text: "and".into() }], StopReason::MaxTokens)), None);
        // Its result carries the instructions, with no text after the results.
        let w = wire_messages(&[
            Message::user_text("a"),
            reply(vec![call("a")]),
            Message { role: Role::User, content: vec![Block::ToolResult { tool_use_id: "a".into(), content: CUT_CALL.into(), is_error: true, meta: None }, Block::OutputLimit { continued: true }] },
        ]);
        assert_eq!(w.len(), 3);
        assert_eq!(w[2].content.len(), 1);
    }

    #[test]
    fn a_reply_without_output_is_blank() {
        assert!(is_blank(&[]));
        assert!(is_blank(&[thought(" ", Some("SIG"))]));
        assert!(!is_blank(&[thought("hm", None)]));
        assert!(!is_blank(&[Block::ToolUse { id: "a".into(), name: "x".into(), input: json!({}), provider_meta: None }]));
    }

    #[test]
    fn long_cut_off_thinking_keeps_its_end() {
        let mut cut = CutOff::default();
        cut.add(&StreamDelta::Thinking(format!("START{}END", "ü".repeat(MAX_CUT_THINKING))));
        let w = wire_messages(&[cut.into_message(true).unwrap()]);
        let note = text_of(&w[0].content[0]);
        assert!(note.contains("END\n") && !note.contains("START"));
    }
}

pub fn revert_run(session_id: &str, run_id: &str) -> Result<Vec<String>> {
    let mut s = load_session(session_id)?;
    let run = s.runs.iter_mut().find(|r| r.id == run_id).ok_or_else(|| anyhow!("Nothing to undo for that run"))?;
    if run.reverted {
        return Err(anyhow!("That run was already undone"));
    }
    let restored = tools::restore(&run.checkpoint());
    run.reverted = true;
    save_session(&s)?;
    Ok(restored)
}

pub fn runs_summary(s: &Session) -> Value {
    json!(s.runs.iter().map(|r| json!({"id": r.id, "files": r.paths(), "reverted": r.reverted})).collect::<Vec<_>>())
}
