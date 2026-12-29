//! MCP (Model Context Protocol) support: connect the servers in `mcp.json`,
//! keep their tool lists, and expose those tools to the agent as
//! `mcp__<server>__<tool>` for every provider.

pub mod client;
pub mod config;
pub mod google;
pub mod oauth;

use crate::types::ToolSpec;
use client::{Client, Logs};
use config::{ServerConfig, Transport};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize)]
pub struct McpTool {
    pub name: String,
    pub description: String,
    #[serde(skip)]
    pub schema: Value,
    pub read_only: bool,
}

/// A prompt a server offers; the user runs it as `/server:prompt`.
#[derive(Debug, Clone, Serialize)]
pub struct McpPrompt {
    pub name: String,
    pub description: String,
    pub args: Vec<String>,
}

/// What a finished connection learned about its server.
struct Connected {
    client: Arc<Client>,
    tools: Vec<McpTool>,
    prompts: Vec<McpPrompt>,
    resources: bool,
    instructions: Option<String>,
    info: Option<(String, String)>,
}

/// Tools for reading what servers publish as resources. They have no
/// `mcp__` prefix because they belong to no single server.
const LIST_RESOURCES: &str = "list_mcp_resources";
const READ_RESOURCE: &str = "read_mcp_resource";

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Disabled,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerStatus {
    pub name: String,
    /// "stdio" | "http" | "sse"
    pub transport: String,
    /// Command line or URL, for display.
    pub target: String,
    pub status: Status,
    pub error: Option<String>,
    pub tools: Vec<McpTool>,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub auto_approve_all: bool,
    /// A remote server refused access and offers sign-in.
    pub needs_auth: bool,
    /// Casylum holds a sign-in token for this remote server.
    pub signed_in: bool,
    /// The installed plugin that ships this server.
    pub plugin: Option<String>,
    pub prompts: Vec<McpPrompt>,
    /// It publishes resources the agent can read.
    pub resources: bool,
}

struct Server {
    config: ServerConfig,
    status: Status,
    error: Option<String>,
    tools: Vec<McpTool>,
    prompts: Vec<McpPrompt>,
    resources: bool,
    plugin: Option<String>,
    instructions: Option<String>,
    info: Option<(String, String)>,
    client: Option<Arc<Client>>,
    logs: Logs,
    /// Bumped on every (re)connect so stale tasks can tell they lost.
    generation: u64,
    needs_auth: bool,
}

pub struct Manager {
    servers: Mutex<BTreeMap<String, Server>>,
    http: reqwest::Client,
    app: Mutex<Option<AppHandle>>,
    next_gen: Mutex<u64>,
    me: Mutex<std::sync::Weak<Manager>>,
}

/// `mcp__<server>__<tool>`, limited to what every provider accepts
/// (letters, digits, `_` and `-`, at most 64 characters).
pub fn tool_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect::<String>();
    let full = format!("mcp__{}__{}", clean(server), clean(tool));
    if full.len() <= 64 {
        return full;
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    full.hash(&mut h);
    format!("{}_{:08x}", &full[..55], h.finish() as u32)
}

fn remote_url(t: &Transport) -> Option<&str> {
    match t {
        Transport::Http { url, .. } | Transport::Sse { url, .. } => Some(url),
        Transport::Stdio { .. } => None,
    }
}

/// The config sets its own Authorization header, so sign-in stays out of it.
fn has_auth_header(t: &Transport) -> bool {
    match t {
        Transport::Http { headers, .. } | Transport::Sse { headers, .. } => headers.keys().any(|k| k.eq_ignore_ascii_case("authorization")),
        Transport::Stdio { .. } => false,
    }
}

pub fn is_mcp_tool(name: &str) -> bool {
    name.starts_with("mcp__") || name == LIST_RESOURCES || name == READ_RESOURCE
}

fn describe(t: &Transport) -> (String, String) {
    match t {
        Transport::Stdio { command, args, .. } => ("stdio".into(), format!("{} {}", command, args.join(" ")).trim().to_string()),
        Transport::Http { url, .. } => ("http".into(), url.clone()),
        Transport::Sse { url, .. } => ("sse".into(), url.clone()),
    }
}

/// Providers want an object schema with properties.
fn normalise_schema(s: Option<&Value>) -> Value {
    let mut s = s.cloned().filter(|v| v.is_object()).unwrap_or_else(|| json!({"type": "object"}));
    if s.get("type").is_none() {
        s["type"] = json!("object");
    }
    if s.get("properties").map_or(true, |p| !p.is_object()) {
        s["properties"] = json!({});
    }
    s
}

fn parse_tools(list: Vec<Value>) -> Vec<McpTool> {
    list.into_iter()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?.to_string();
            let mut description = t.get("description").and_then(|d| d.as_str()).unwrap_or("").trim().to_string();
            if description.is_empty() {
                description = t.get("title").and_then(|d| d.as_str()).unwrap_or(&name).to_string();
            }
            if description.chars().count() > 1024 {
                description = description.chars().take(1020).collect::<String>() + "…";
            }
            let read_only = t.pointer("/annotations/readOnlyHint").and_then(|v| v.as_bool()).unwrap_or(false);
            Some(McpTool { name, description, schema: normalise_schema(t.get("inputSchema")), read_only })
        })
        .collect()
}

fn parse_prompts(r: &Value) -> Vec<McpPrompt> {
    r["prompts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(McpPrompt {
                name: p["name"].as_str()?.to_string(),
                description: p["description"].as_str().unwrap_or_default().chars().take(300).collect(),
                args: p["arguments"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str().map(str::to_string)).collect(),
            })
        })
        .collect()
}

/// The text of a `prompts/get` result.
fn prompt_text(r: &Value) -> String {
    let mut out = vec![];
    for m in r["messages"].as_array().into_iter().flatten() {
        let content = &m["content"];
        let text = content["text"].as_str().or_else(|| content.pointer("/resource/text").and_then(Value::as_str));
        if let Some(t) = text {
            out.push(if m["role"] == "assistant" { format!("Assistant: {t}") } else { t.to_string() });
        }
    }
    out.join("\n\n")
}

fn cap_output(mut text: String) -> String {
    if text.len() > 30_000 {
        let cut = text.char_indices().nth(30_000).map(|(i, _)| i).unwrap_or(text.len());
        text.truncate(cut);
        text.push_str("\n… (output truncated)");
    }
    text
}

impl Manager {
    pub fn new(http: reqwest::Client) -> Arc<Self> {
        Arc::new_cyclic(|me| Self { servers: Mutex::new(BTreeMap::new()), http, app: Mutex::new(None), next_gen: Mutex::new(0), me: Mutex::new(me.clone()) })
    }

    pub fn set_app(&self, app: AppHandle) {
        *self.app.lock() = Some(app);
    }

    fn changed(&self) {
        if let Some(app) = self.app.lock().as_ref() {
            let _ = app.emit("mcp", ());
        }
    }

    /// Bring running servers in line with `mcp.json`: start new or changed
    /// ones, stop removed or disabled ones. Returns a config error, if any.
    pub fn sync(self: &Arc<Self>) -> Option<String> {
        config::migrate_plugins();
        let parsed = config::parse_all(&config::read_text());
        let (mut wanted, err) = match parsed {
            Ok(w) => (w, None),
            // Keep what's running rather than tearing everything down over a typo.
            Err(e) => (self.servers.lock().iter().filter(|(_, s)| s.plugin.is_none()).map(|(n, s)| (n.clone(), s.config.clone())).collect(), Some(e.to_string())),
        };
        // Servers that installed plugins bring. One the user configured wins.
        let mut from_plugin = BTreeMap::new();
        for p in crate::plugins::Store::default().servers() {
            if wanted.contains_key(&p.name) {
                continue;
            }
            match config::parse_server(&p.name, &p.config) {
                Ok(cfg) => {
                    wanted.insert(p.name.clone(), cfg);
                    from_plugin.insert(p.name, p.plugin);
                }
                Err(e) => eprintln!("plugin {}: {e}", p.plugin),
            }
        }
        let mut to_start = vec![];
        {
            let mut servers = self.servers.lock();
            servers.retain(|name, s| {
                let keep = wanted.get(name).is_some_and(|c| *c == s.config);
                if !keep {
                    if let Some(c) = s.client.take() {
                        c.shutdown();
                    }
                }
                keep
            });
            for (name, cfg) in wanted {
                if servers.contains_key(&name) {
                    continue;
                }
                let disabled = cfg.disabled;
                servers.insert(
                    name.clone(),
                    Server {
                        config: cfg,
                        status: if disabled { Status::Disabled } else { Status::Connecting },
                        error: None,
                        tools: vec![],
                        prompts: vec![],
                        resources: false,
                        plugin: from_plugin.get(&name).cloned(),
                        instructions: None,
                        info: None,
                        client: None,
                        logs: Arc::new(Mutex::new(VecDeque::new())),
                        generation: 0,
                        needs_auth: false,
                    },
                );
                if !disabled {
                    to_start.push(name);
                }
            }
        }
        for name in to_start {
            self.start(&name);
        }
        self.changed();
        err
    }

    /// (Re)connect one server in the background.
    pub fn start(self: &Arc<Self>, name: &str) {
        let gen = {
            let mut g = self.next_gen.lock();
            *g += 1;
            *g
        };
        let (cfg, logs) = {
            let mut servers = self.servers.lock();
            let Some(s) = servers.get_mut(name) else { return };
            if s.config.disabled {
                return;
            }
            if let Some(c) = s.client.take() {
                c.shutdown();
            }
            s.status = Status::Connecting;
            s.error = None;
            s.needs_auth = false;
            s.generation = gen;
            (s.config.clone(), s.logs.clone())
        };
        self.changed();
        let me = self.clone();
        let name = name.to_string();
        tauri::async_runtime::spawn(async move {
            let res = me.connect(&name, &cfg, logs.clone(), gen).await;
            let mut servers = me.servers.lock();
            let Some(s) = servers.get_mut(&name) else { return };
            if s.generation != gen {
                return;
            }
            match res {
                Ok(c) => {
                    s.client = Some(c.client);
                    s.tools = c.tools;
                    s.prompts = c.prompts;
                    s.resources = c.resources;
                    s.instructions = c.instructions;
                    s.info = c.info;
                    s.status = Status::Connected;
                    s.error = None;
                    s.needs_auth = false;
                }
                Err(e) => {
                    s.client = None;
                    s.tools.clear();
                    s.prompts.clear();
                    s.resources = false;
                    s.status = Status::Error;
                    let mut msg = crate::net::describe(&e);
                    // The last stderr lines usually say what went wrong.
                    let tail: Vec<String> = logs.lock().iter().rev().take(4).cloned().collect::<Vec<_>>().into_iter().rev().collect();
                    if matches!(cfg.transport, Transport::Stdio { .. }) && !tail.is_empty() {
                        msg = format!("{msg}\n{}", tail.join("\n"));
                    }
                    client::log(&logs, format!("Error: {e}"));
                    if remote_url(&cfg.transport).is_some() && !has_auth_header(&cfg.transport) && e.downcast_ref::<client::HttpError>().is_some_and(|h| h.status == 401) {
                        s.needs_auth = true;
                        msg = "This server needs you to sign in.".into();
                    }
                    s.error = Some(msg);
                }
            }
            drop(servers);
            me.changed();
        });
    }

    async fn connect(
        self: &Arc<Self>,
        name: &str,
        cfg: &ServerConfig,
        logs: Logs,
        gen: u64,
    ) -> anyhow::Result<Connected> {
        let weak = Arc::downgrade(self);
        let server = name.to_string();
        let make_cb = move || -> Box<dyn Fn() + Send + Sync> {
            let weak = weak.clone();
            let server = server.clone();
            Box::new(move || {
                if let Some(m) = weak.upgrade() {
                    let s = server.clone();
                    tauri::async_runtime::spawn(async move { m.refresh_tools(&s, gen).await });
                }
            })
        };
        // npx/uvx may download the package on first run, so allow time.
        let init_timeout = Duration::from_secs(if matches!(cfg.transport, Transport::Stdio { .. }) { 120 } else { 45 });
        let original = cfg.transport.clone();
        let transport = self.with_sign_in(&cfg.transport, &logs).await;
        let used_token = has_auth_header(&transport) && !has_auth_header(&original);
        let cfg = &ServerConfig { transport, ..cfg.clone() };
        let client = Client::connect(&cfg.transport, self.http.clone(), logs.clone(), make_cb()).await?;
        let init = match client.initialize(init_timeout).await {
            Ok(r) => r,
            // A server that only speaks the older HTTP+SSE transport.
            Err(e) if matches!(&cfg.transport, Transport::Http { .. }) && e.downcast_ref::<client::HttpError>().is_some_and(|h| matches!(h.status, 400 | 404 | 405)) => {
                let Transport::Http { url, headers } = &cfg.transport else { unreachable!() };
                client::log(&logs, format!("Streamable HTTP failed ({e}); trying SSE"));
                let sse = Client::connect(&Transport::Sse { url: url.clone(), headers: headers.clone() }, self.http.clone(), logs.clone(), make_cb()).await?;
                let r = sse.initialize(init_timeout).await?;
                return self.finish_connect(sse, r).await;
            }
            Err(e) => {
                client.shutdown();
                let Some(h) = e.downcast_ref::<client::HttpError>().filter(|h| h.status == 401) else { return Err(e) };
                client::log(&logs, format!("401 from the server · WWW-Authenticate: {} · {}", h.www_auth.as_deref().unwrap_or("none"), h.body.trim()));
                if !used_token {
                    return Err(e);
                }
                // We sent a saved sign-in and it was refused: refresh once and retry.
                let url = remote_url(&original).unwrap_or_default().to_string();
                let detail = format!("{} {}", h.www_auth.as_deref().unwrap_or(""), h.body.trim()).trim().to_string();
                match oauth::refresh(&self.http, &url).await {
                    Ok(_) => {
                        client::log(&logs, "Refreshed the sign-in; trying again");
                        let t = self.with_sign_in(&original, &logs).await;
                        let retry = Client::connect(&t, self.http.clone(), logs.clone(), make_cb()).await?;
                        match retry.initialize(init_timeout).await {
                            Ok(r) => return self.finish_connect(retry, r).await,
                            Err(e2) => {
                                retry.shutdown();
                                if e2.downcast_ref::<client::HttpError>().is_some_and(|h| h.status == 401) {
                                    return Err(anyhow::anyhow!("Signed in, but the server still refused access. Sign out and sign in again. {detail}"));
                                }
                                return Err(e2);
                            }
                        }
                    }
                    Err(r) => {
                        client::log(&logs, format!("Couldn't refresh the sign-in: {r}"));
                        return Err(anyhow::anyhow!("Signed in, but the server refused the saved sign-in. Sign out and sign in again. {detail}"));
                    }
                }
            }
        };
        self.finish_connect(client, init).await
    }

    /// Add a line to a server's logs.
    pub fn log_to(&self, name: &str, line: String) {
        if let Some(s) = self.servers.lock().get(name) {
            client::log(&s.logs, line);
        }
    }

    /// Add the stored sign-in token, refreshing it first if needed.
    async fn with_sign_in(&self, t: &Transport, logs: &Logs) -> Transport {
        let Some(url) = remote_url(t) else { return t.clone() };
        if has_auth_header(t) || !oauth::has_token(url) {
            return t.clone();
        }
        let Some(token) = oauth::access_token(&self.http, url).await else {
            client::log(logs, "The saved sign-in couldn't be refreshed; sign in again.");
            return t.clone();
        };
        let add = |h: &BTreeMap<String, String>| {
            let mut h = h.clone();
            h.insert("Authorization".into(), format!("Bearer {token}"));
            h
        };
        match t {
            Transport::Http { url, headers } => Transport::Http { url: url.clone(), headers: add(headers) },
            Transport::Sse { url, headers } => Transport::Sse { url: url.clone(), headers: add(headers) },
            other => other.clone(),
        }
    }

    /// Run a local server's own sign-in command (its command line plus
    /// `extra`, for example `--login`), which opens the browser itself.
    pub async fn run_login(&self, name: &str, extra: &[String]) -> anyhow::Result<()> {
        let (cfg, logs) = {
            let servers = self.servers.lock();
            let s = servers.get(name).ok_or_else(|| anyhow::anyhow!("No server named {name}"))?;
            (s.config.clone(), s.logs.clone())
        };
        let Transport::Stdio { command, args, env, cwd } = &cfg.transport else {
            return Err(anyhow::anyhow!("{name} isn't a local server."));
        };
        let mut all = args.clone();
        all.extend(extra.iter().cloned());
        client::log(&logs, format!("$ {} {}", command, all.join(" ")));
        let mut cmd = client::stdio_command(command, &all, env, cwd.as_deref());
        cmd.stdin(std::process::Stdio::null());
        let child = cmd.spawn().map_err(|e| anyhow::anyhow!("Couldn't start \"{command}\": {e}. Check that Node.js is installed."))?;
        let out = tokio::time::timeout(Duration::from_secs(360), child.wait_with_output())
            .await
            .map_err(|_| anyhow::anyhow!("Sign-in timed out. Try again."))??;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        for l in text.lines().filter(|l| !l.trim().is_empty()) {
            client::log(&logs, l.to_string());
        }
        if !out.status.success() {
            let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect();
            return Err(anyhow::anyhow!("Sign-in didn't finish. {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")));
        }
        Ok(())
    }

    /// The URL of a remote server, for sign-in.
    pub fn url_of(&self, name: &str) -> Option<String> {
        self.servers.lock().get(name).and_then(|s| remote_url(&s.config.transport).map(str::to_string))
    }

    async fn finish_connect(
        &self,
        client: Arc<Client>,
        init: Value,
    ) -> anyhow::Result<Connected> {
        let has_tools = init.pointer("/capabilities/tools").is_some();
        let tools = if has_tools { parse_tools(client.list_tools().await?) } else { client.list_tools().await.map(parse_tools).unwrap_or_default() };
        let instructions = init.get("instructions").and_then(|i| i.as_str()).filter(|i| !i.trim().is_empty()).map(|i| i.chars().take(4000).collect());
        let info = init.get("serverInfo").map(|i| (i["name"].as_str().unwrap_or("").to_string(), i["version"].as_str().unwrap_or("").to_string()));
        let capabilities = &init["capabilities"];
        let prompts = if capabilities.get("prompts").is_some() {
            // A failing prompt list shouldn't cost the server its tools.
            client.request("prompts/list", json!({}), Duration::from_secs(30)).await.map(|r| parse_prompts(&r)).unwrap_or_default()
        } else {
            vec![]
        };
        let resources = capabilities.get("resources").is_some();
        Ok(Connected { client, tools, prompts, resources, instructions, info })
    }

    async fn refresh_tools(self: &Arc<Self>, name: &str, gen: u64) {
        let client = {
            let servers = self.servers.lock();
            match servers.get(name) {
                Some(s) if s.generation == gen => s.client.clone(),
                _ => None,
            }
        };
        let Some(client) = client else { return };
        if let Ok(list) = client.list_tools().await {
            if let Some(s) = self.servers.lock().get_mut(name) {
                if s.generation == gen {
                    s.tools = parse_tools(list);
                }
            }
            self.changed();
        }
    }

    pub fn statuses(&self) -> Vec<ServerStatus> {
        self.servers
            .lock()
            .iter()
            .map(|(name, s)| {
                let (transport, target) = describe(&s.config.transport);
                ServerStatus {
                    name: name.clone(),
                    transport,
                    target,
                    status: s.status,
                    error: s.error.clone(),
                    tools: s.tools.clone(),
                    server_name: s.info.as_ref().map(|i| i.0.clone()).filter(|n| !n.is_empty()),
                    server_version: s.info.as_ref().map(|i| i.1.clone()).filter(|n| !n.is_empty()),
                    auto_approve_all: s.config.auto_approve == config::AutoApprove::All,
                    needs_auth: s.needs_auth,
                    plugin: s.plugin.clone(),
                    prompts: s.prompts.clone(),
                    resources: s.resources,
                    signed_in: remote_url(&s.config.transport).is_some_and(oauth::has_token),
                }
            })
            .collect()
    }

    pub fn logs(&self, name: &str) -> Vec<String> {
        self.servers.lock().get(name).map(|s| s.logs.lock().iter().cloned().collect()).unwrap_or_default()
    }

    /// Tool definitions for every connected server.
    pub fn specs(&self) -> Vec<ToolSpec> {
        let servers = self.servers.lock();
        let mut out = vec![];
        for (name, s) in servers.iter() {
            if s.status != Status::Connected {
                continue;
            }
            for t in &s.tools {
                out.push(ToolSpec {
                    name: tool_name(name, &t.name),
                    description: format!("[MCP server: {name}] {}", t.description),
                    schema: t.schema.clone(),
                });
            }
        }
        if servers.values().any(|s| s.status == Status::Connected && s.resources) {
            out.push(ToolSpec {
                name: LIST_RESOURCES.into(),
                description: "List the resources (files, records, documents) that connected MCP servers publish.".into(),
                schema: json!({"type": "object", "properties": {"server": {"type": "string", "description": "Only this server"}}}),
            });
            out.push(ToolSpec {
                name: READ_RESOURCE.into(),
                description: "Read one MCP resource by its URI.".into(),
                schema: json!({"type": "object", "properties": {"server": {"type": "string"}, "uri": {"type": "string"}}, "required": ["server", "uri"]}),
            });
        }
        out
    }

    /// The server a plugin ships, as (plugin, the server's name in it).
    pub fn plugin_of(&self, name: &str) -> Option<(String, String)> {
        let plugin = self.servers.lock().get(name)?.plugin.clone()?;
        let key = name.strip_prefix(&format!("{plugin}:")).unwrap_or(name).to_string();
        Some((plugin, key))
    }

    /// Prompts of connected servers, by server.
    pub fn prompts(&self) -> Vec<(String, McpPrompt)> {
        self.servers.lock().iter().filter(|(_, s)| s.status == Status::Connected).flat_map(|(n, s)| s.prompts.iter().map(move |p| (n.clone(), p.clone()))).collect()
    }

    fn client_of(&self, server: &str) -> anyhow::Result<Arc<Client>> {
        self.servers
            .lock()
            .get(server)
            .filter(|s| s.status == Status::Connected)
            .and_then(|s| s.client.clone())
            .ok_or_else(|| anyhow::anyhow!("The MCP server {server} isn't connected."))
    }

    pub async fn get_prompt(&self, server: &str, prompt: &str, args: &[(String, String)]) -> anyhow::Result<String> {
        let args: serde_json::Map<String, Value> = args.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let r = self.client_of(server)?.request("prompts/get", json!({"name": prompt, "arguments": args}), Duration::from_secs(60)).await?;
        let text = prompt_text(&r);
        if text.is_empty() {
            return Err(anyhow::anyhow!("The server returned an empty prompt."));
        }
        Ok(cap_output(text))
    }

    async fn resources(&self, name: &str, input: &Value) -> anyhow::Result<String> {
        if name == READ_RESOURCE {
            let server = input["server"].as_str().unwrap_or_default();
            let uri = input["uri"].as_str().unwrap_or_default();
            let r = self.client_of(server)?.request("resources/read", json!({"uri": uri}), Duration::from_secs(120)).await?;
            let parts: Vec<String> = r["contents"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| match c["text"].as_str() {
                    Some(t) => t.to_string(),
                    None => format!("[binary content, {}]", c["mimeType"].as_str().unwrap_or("unknown type")),
                })
                .collect();
            return Ok(cap_output(parts.join("\n\n")));
        }
        let only = input["server"].as_str().filter(|s| !s.is_empty());
        let servers: Vec<String> = self.servers.lock().iter().filter(|(n, s)| s.status == Status::Connected && s.resources && only.is_none_or(|o| o == n.as_str())).map(|(n, _)| n.clone()).collect();
        let mut out = String::new();
        for server in servers {
            let client = self.client_of(&server)?;
            match client.request("resources/list", json!({}), Duration::from_secs(60)).await {
                Ok(r) => {
                    for res in r["resources"].as_array().into_iter().flatten() {
                        out.push_str(&format!("{server}\t{}\t{}\n", res["uri"].as_str().unwrap_or_default(), res["name"].as_str().unwrap_or_default()));
                    }
                }
                Err(e) => out.push_str(&format!("{server}\t(couldn't list: {e})\n")),
            }
        }
        Ok(if out.is_empty() { "No resources.".into() } else { cap_output(out) })
    }

    /// Lines for the system prompt: connected servers and their instructions.
    pub fn prompt_section(&self) -> String {
        let servers = self.servers.lock();
        let live: Vec<_> = servers.iter().filter(|(_, s)| s.status == Status::Connected && !s.tools.is_empty()).collect();
        if live.is_empty() {
            return String::new();
        }
        let mut out = String::from("\nConnected MCP servers. Their tools are named mcp__<server>__<tool>; use them when they fit the task:\n");
        for (name, s) in live {
            out.push_str(&format!("- {name} ({} tools)\n", s.tools.len()));
            if let Some(i) = &s.instructions {
                out.push_str(&format!("  <server_instructions server=\"{name}\">\n  {}\n  </server_instructions>\n", i.replace('\n', "\n  ")));
            }
        }
        out
    }

    fn find(&self, full: &str) -> Option<(String, String, Arc<Client>, ServerConfig, bool)> {
        let servers = self.servers.lock();
        for (name, s) in servers.iter() {
            if s.status != Status::Connected {
                continue;
            }
            if let Some(t) = s.tools.iter().find(|t| tool_name(name, &t.name) == full) {
                return Some((name.clone(), t.name.clone(), s.client.clone()?, s.config.clone(), t.read_only));
            }
        }
        None
    }

    /// Whether a tool may run without asking: the server marks it read-only,
    /// or the user auto-approved it.
    pub fn is_safe(&self, full: &str) -> bool {
        if full == LIST_RESOURCES || full == READ_RESOURCE {
            return true;
        }
        self.find(full).is_some_and(|(_, tool, _, cfg, ro)| ro || cfg.auto_approve.allows(&tool))
    }

    pub async fn call(&self, full: &str, input: &Value) -> crate::tools::ToolOutput {
        if full == LIST_RESOURCES || full == READ_RESOURCE {
            return match self.resources(full, input).await {
                Ok(t) => crate::tools::ToolOutput::ok(t),
                Err(e) => crate::tools::ToolOutput::err(e.to_string()),
            };
        }
        let Some((server, tool, client, cfg, _)) = self.find(full) else {
            return crate::tools::ToolOutput::err(format!("The MCP tool {full} isn't available. Its server may have disconnected."));
        };
        let meta = Some(json!({"kind": "mcp", "server": server, "tool": tool}));
        match client.call_tool(&tool, input.clone(), Duration::from_secs(cfg.timeout_secs)).await {
            Ok(r) => {
                let mut text = client::result_text(&r);
                if text.len() > 30_000 {
                    let cut = text.char_indices().nth(30_000).map(|(i, _)| i).unwrap_or(text.len());
                    text.truncate(cut);
                    text.push_str("\n… (output truncated)");
                }
                let is_error = r.get("isError").and_then(|e| e.as_bool()).unwrap_or(false);
                crate::tools::ToolOutput { content: text, is_error, meta }
            }
            Err(e) => {
                // An expired sign-in: reconnect, which refreshes the token.
                if e.downcast_ref::<client::HttpError>().is_some_and(|h| h.status == 401) {
                    if let Some(me) = self.me.lock().upgrade() {
                        me.start(&server);
                    }
                }
                crate::tools::ToolOutput { content: format!("MCP server {server} failed: {e}"), is_error: true, meta }
            }
        }
    }

    /// Give servers that are still starting a moment, so the first message
    /// of a session can use their tools.
    pub async fn wait_ready(&self, max: Duration) {
        let start = std::time::Instant::now();
        while start.elapsed() < max && self.servers.lock().values().any(|s| s.status == Status::Connecting) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Restart a server (after it crashed, or to pick up a new version).
    pub fn restart(self: &Arc<Self>, name: &str) {
        self.start(name);
    }

    pub fn shutdown_all(&self) {
        for s in self.servers.lock().values_mut() {
            if let Some(c) = s.client.take() {
                c.shutdown();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny stdio MCP server in Python, to test the client end to end.
    const FAKE_SERVER: &str = r#"
import json, sys
print("starting up (not JSON)", flush=True)
for line in sys.stdin:
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if method == "initialize":
        # Ask the client something first, as real servers may.
        print(json.dumps({"jsonrpc": "2.0", "id": "srv-1", "method": "ping"}), flush=True)
        res = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1.0"}, "instructions": "Be nice."}
    elif method == "tools/list":
        if msg.get("params", {}).get("cursor") == "p2":
            res = {"tools": [{"name": "echo", "description": "Echo text", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}}]}
        else:
            res = {"tools": [{"name": "now", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": True}}], "nextCursor": "p2"}
    elif method == "tools/call":
        a = msg["params"]["arguments"]
        if msg["params"]["name"] == "echo":
            res = {"content": [{"type": "text", "text": "echo: " + a.get("text", "")}]}
        else:
            res = {"content": [{"type": "text", "text": "boom"}], "isError": True}
    elif mid is None:
        continue
    elif method is None:
        sys.stderr.write("client answered: " + line)
        sys.stderr.flush()
        continue
    else:
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "nope"}}), flush=True)
        continue
    print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": res}), flush=True)
"#;

    #[tokio::test]
    async fn talks_to_a_stdio_server() {
        let dir = std::env::temp_dir().join(format!("casylum-mcp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("server.py");
        std::fs::write(&script, FAKE_SERVER).unwrap();
        let python = if cfg!(windows) { "python" } else { "python3" };
        let t = Transport::Stdio { command: python.into(), args: vec![script.to_string_lossy().to_string()], env: Default::default(), cwd: None };
        let logs: Logs = Arc::new(Mutex::new(VecDeque::new()));
        let c = Client::connect(&t, reqwest::Client::new(), logs.clone(), Box::new(|| {})).await.unwrap();
        let init = c.initialize(Duration::from_secs(20)).await.unwrap();
        assert_eq!(init["serverInfo"]["name"], "fake");
        let tools = parse_tools(c.list_tools().await.unwrap());
        assert_eq!(tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["now", "echo"]);
        assert!(tools[0].read_only);
        let r = c.call_tool("echo", json!({"text": "hi"}), Duration::from_secs(10)).await.unwrap();
        assert_eq!(client::result_text(&r), "echo: hi");
        let r = c.call_tool("now", json!(null), Duration::from_secs(10)).await.unwrap();
        assert_eq!(r["isError"], true);
        // The client answered the server's ping, and the stray stdout line was logged.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let l: Vec<String> = logs.lock().iter().cloned().collect();
        assert!(l.iter().any(|x| x.contains("starting up")), "{l:?}");
        assert!(l.iter().any(|x| x.contains("client answered") && x.contains("srv-1")), "{l:?}");
        c.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn talks_to_http_and_sse_servers() {
        use tokio::io::AsyncBufReadExt;
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/mcp/fake_http_server.py");
        let python = if cfg!(windows) { "python" } else { "python3" };
        let mut child = tokio::process::Command::new(python).arg(script).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let mut out = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
        let port = out.next_line().await.unwrap().unwrap();
        let base = format!("http://127.0.0.1:{port}");
        let m = Manager::new(reqwest::Client::builder().no_proxy().build().unwrap());
        // Streamable HTTP, with a session id and SSE-framed replies.
        let cfg = config::parse_server("h", &json!({"type": "http", "url": format!("{base}/mcp")})).unwrap();
        let logs: Logs = Arc::new(Mutex::new(VecDeque::new()));
        let Connected { client: c, tools, info, .. } = m.connect("h", &cfg, logs.clone(), 1).await.unwrap();
        assert_eq!(info.unwrap().0, "fake-http");
        assert_eq!(tools[0].name, "echo");
        let r = c.call_tool("echo", json!({"message": "over http"}), Duration::from_secs(10)).await.unwrap();
        assert_eq!(client::result_text(&r), "echo: over http");
        assert!(logs.lock().iter().any(|l| l.contains("working")));
        // An SSE-only server reached with a plain url falls back to SSE.
        let cfg = config::parse_server("s", &json!({"url": format!("{base}/sse")})).unwrap();
        let Connected { client: c, tools, .. } = m.connect("s", &cfg, logs.clone(), 2).await.unwrap();
        assert_eq!(tools.len(), 1);
        let r = c.call_tool("echo", json!({"message": "over sse"}), Duration::from_secs(10)).await.unwrap();
        assert_eq!(client::result_text(&r), "echo: over sse");
        c.shutdown();
    }

    /// Run against a real remote server: CASYLUM_MCP_URL=http://localhost:3001/mcp cargo test remote -- --ignored
    #[tokio::test]
    #[ignore]
    async fn remote_server() {
        let url = std::env::var("CASYLUM_MCP_URL").unwrap();
        let sse = url.ends_with("/sse");
        let t = if sse { Transport::Sse { url, headers: Default::default() } } else { Transport::Http { url, headers: Default::default() } };
        let logs: Logs = Arc::new(Mutex::new(VecDeque::new()));
        let c = Client::connect(&t, reqwest::Client::new(), logs.clone(), Box::new(|| {})).await.unwrap();
        let init = c.initialize(Duration::from_secs(20)).await.unwrap();
        println!("init: {init}");
        let tools = parse_tools(c.list_tools().await.unwrap());
        println!("tools: {:?}", tools.iter().map(|t| &t.name).collect::<Vec<_>>());
        let r = c.call_tool("echo", json!({"message": "hello"}), Duration::from_secs(10)).await.unwrap();
        println!("echo: {}", client::result_text(&r));
        assert!(client::result_text(&r).contains("hello"));
    }

    #[test]
    fn tool_names_fit_every_provider() {
        assert_eq!(tool_name("github", "create_issue"), "mcp__github__create_issue");
        assert_eq!(tool_name("my server", "do.thing"), "mcp__my_server__do_thing");
        let long = tool_name("a-very-long-server-name-indeed", "and_an_even_longer_tool_name_that_goes_on");
        assert!(long.len() <= 64 && long.starts_with("mcp__a-very-long"));
        assert_eq!(long, tool_name("a-very-long-server-name-indeed", "and_an_even_longer_tool_name_that_goes_on"));
    }

    #[test]
    fn normalises_schemas_and_reads_hints() {
        let tools = parse_tools(vec![
            json!({"name": "a", "inputSchema": {"type": "object"}, "annotations": {"readOnlyHint": true}}),
            json!({"name": "b", "description": "B"}),
        ]);
        assert!(tools[0].read_only && tools[0].schema["properties"].is_object());
        assert_eq!(tools[1].schema["type"], "object");
        assert_eq!(tools[1].description, "B");
        assert_eq!(tools[0].description, "a");
    }
}
