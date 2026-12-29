//! What is inside a plugin. Reads the layouts of Claude Code, Codex, Cursor,
//! Gemini CLI, the portable Agent Plugins format and MCP bundles (.mcpb).

use super::fetch::inside;
use crate::frontmatter;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Manifest {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub description: String,
    /// "claude" | "codex" | "cursor" | "gemini" | "mcpb" | "agent-plugin" | "skills"
    pub format: String,
    pub raw: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandDef {
    pub name: String,
    pub description: String,
    pub hint: String,
    #[serde(skip)]
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentDef {
    pub name: String,
    pub description: String,
    #[serde(skip)]
    pub prompt: String,
    /// Tool names as written; `None` gives the agent every tool.
    #[serde(skip)]
    pub tools: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HookDef {
    /// "SessionStart" | "UserPromptSubmit" | "PreToolUse" | "PostToolUse" | "Stop"
    pub event: String,
    pub matcher: String,
    pub command: String,
    #[serde(skip)]
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ConfigField {
    pub key: String,
    pub title: String,
    pub description: String,
    pub sensitive: bool,
    pub required: bool,
    pub default: String,
    /// Environment variable the value is passed to servers and hooks as.
    #[serde(skip)]
    pub env: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Components {
    pub skills: Vec<PathBuf>,
    pub commands: Vec<CommandDef>,
    pub agents: Vec<AgentDef>,
    /// Server name to its config, before variables are filled in.
    pub servers: BTreeMap<String, Value>,
    pub hooks: Vec<HookDef>,
    /// Instructions the plugin wants in every chat.
    pub context: Vec<(String, String)>,
    pub fields: Vec<ConfigField>,
    /// Parts Casylum can't use, named so the user isn't left guessing.
    pub unsupported: Vec<String>,
}

fn read_json(p: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn str_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string()
}

pub fn read_manifest(dir: &Path, entry: &Value) -> Manifest {
    let mut found: Option<(&str, Value)> = None;
    for (format, file) in [
        ("claude", ".claude-plugin/plugin.json"),
        ("codex", ".codex-plugin/plugin.json"),
        ("cursor", ".cursor-plugin/plugin.json"),
        ("agent-plugin", "plugin.json"),
        ("gemini", "gemini-extension.json"),
        ("mcpb", "manifest.json"),
    ] {
        if let Some(v) = read_json(&dir.join(file)) {
            // Many projects have a manifest.json of their own.
            if format == "mcpb" && v.pointer("/server/mcp_config").is_none() {
                continue;
            }
            found = Some((format, v));
            break;
        }
    }
    let (format, raw) = found.unwrap_or(("skills", json!({})));
    let pick = |key: &str| Some(str_of(&raw, key)).filter(|s| !s.is_empty()).unwrap_or_else(|| str_of(entry, key));
    let name = pick("name");
    let display = [str_of(&raw, "displayName"), str_of(&raw, "display_name"), raw.pointer("/interface/displayName").and_then(Value::as_str).unwrap_or_default().to_string(), str_of(entry, "displayName")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| name.clone());
    Manifest { display_name: display, version: pick("version"), description: pick("description"), name, format: format.to_string(), raw }
}

/// The one plugin folder inside a package that isn't a plugin itself, such as a
/// zip that keeps the plugin beside a readme or a loose copy of its skill.
pub fn nested_plugin(root: &Path) -> Option<PathBuf> {
    let plugin = |d: &Path| [".claude-plugin/plugin.json", ".codex-plugin/plugin.json", ".cursor-plugin/plugin.json", "gemini-extension.json"].iter().any(|f| d.join(f).is_file());
    let own = [".claude-plugin", ".codex-plugin", ".cursor-plugin", "plugin.json", "gemini-extension.json", "manifest.json", "skills", "commands", "agents", "hooks", ".mcp.json", "SKILL.md"];
    if own.iter().any(|f| root.join(f).exists()) {
        return None;
    }
    let mut found = vec![];
    let mut level = vec![root.to_path_buf()];
    for _ in 0..3 {
        let mut next = vec![];
        for dir in level {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !e.file_type().is_ok_and(|t| t.is_dir()) || name.starts_with('.') || name == "node_modules" {
                    continue;
                }
                if plugin(&e.path()) {
                    found.push(e.path());
                } else {
                    next.push(e.path());
                }
            }
        }
        level = next;
    }
    // With several there is no telling which one was meant.
    (found.len() == 1).then(|| found.remove(0))
}

/// The values of a manifest key that may be a string, an array or a mix.
fn list_of(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Null) | None => vec![],
        Some(v) => vec![v.clone()],
    }
}

/// A key from the manifest, then the same key from the marketplace entry.
fn both(m: &Manifest, entry: &Value, key: &str) -> Vec<Value> {
    let mut out = list_of(m.raw.get(key));
    out.extend(list_of(entry.get(key)));
    out
}

fn paths(values: &[Value], root: &Path) -> Vec<PathBuf> {
    values.iter().filter_map(Value::as_str).filter_map(|s| inside(root, s).ok()).filter(|p| p.exists()).collect()
}

/// Files with one of `exts` under `dir`, with their `sub:name` names.
pub fn named_files(dir: &Path, exts: &[&str]) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    if dir.is_file() {
        let stem = dir.file_stem().unwrap_or_default().to_string_lossy().to_string();
        return vec![(stem, dir.to_path_buf())];
    }
    let mut stack = vec![(dir.to_path_buf(), String::new(), 0)];
    while let Some((d, prefix, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for p in rd.flatten().map(|e| e.path()) {
            let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            if p.is_dir() && depth < 3 {
                stack.push((p, format!("{prefix}{stem}:"), depth + 1));
            } else if p.extension().is_some_and(|x| exts.iter().any(|e| x.eq_ignore_ascii_case(e))) && !stem.eq_ignore_ascii_case("README") {
                out.push((format!("{prefix}{stem}"), p));
            }
        }
    }
    out.sort();
    out
}

/// A command from a Markdown file (Claude, Codex, Cursor) or TOML (Gemini).
pub fn read_command(name: &str, path: &Path) -> Option<CommandDef> {
    let text = std::fs::read_to_string(path).ok()?;
    if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml")) {
        let t: toml::Table = text.parse().ok()?;
        let body = t.get("prompt")?.as_str()?.to_string();
        let description = t.get("description").and_then(|d| d.as_str()).unwrap_or_default().to_string();
        return Some(CommandDef { name: name.into(), description, hint: String::new(), body });
    }
    let (front, body) = frontmatter::split(&text);
    let description = front.get("description").cloned().filter(|d| !d.is_empty()).unwrap_or_else(|| {
        let first = body.lines().map(|l| l.trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or_default();
        first.chars().take(160).collect()
    });
    let hint = front.get("argument-hint").cloned().unwrap_or_default();
    Some(CommandDef { name: name.into(), description, hint, body })
}

pub fn read_agent(path: &Path) -> Option<AgentDef> {
    let text = std::fs::read_to_string(path).ok()?;
    let (front, body) = frontmatter::split(&text);
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let tools = front.get("tools").map(|t| t.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s != "*").collect::<Vec<_>>()).filter(|t| !t.is_empty());
    Some(AgentDef {
        name: front.get("name").cloned().filter(|n| !n.is_empty()).unwrap_or(stem),
        description: front.get("description").cloned().unwrap_or_default(),
        prompt: body,
        tools,
    })
}

/// Hook event names of the other apps, in Claude Code's terms. Returns the
/// event and a matcher the name itself implies.
fn event_of(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "SessionStart" | "sessionStart" => ("SessionStart", ""),
        "UserPromptSubmit" | "BeforeAgent" | "beforeSubmitPrompt" => ("UserPromptSubmit", ""),
        "PreToolUse" | "BeforeTool" | "preToolUse" => ("PreToolUse", ""),
        "PostToolUse" | "AfterTool" | "postToolUse" => ("PostToolUse", ""),
        "Stop" | "AfterAgent" | "stop" => ("Stop", ""),
        "beforeShellExecution" => ("PreToolUse", "Bash"),
        "afterShellExecution" => ("PostToolUse", "Bash"),
        "beforeReadFile" => ("PreToolUse", "Read"),
        "afterFileEdit" => ("PostToolUse", "Edit|Write"),
        _ => return None,
    })
}

/// Read one hooks object: `{"hooks": {Event: [...]}}` or the event map itself.
fn read_hooks(v: &Value, c: &mut Components) {
    let map = v.get("hooks").unwrap_or(v);
    let Some(map) = map.as_object() else { return };
    for (name, groups) in map {
        let Some((event, implied)) = event_of(name) else {
            note(c, format!("{name} hooks"));
            continue;
        };
        for group in groups.as_array().into_iter().flatten() {
            let matcher = group.get("matcher").and_then(Value::as_str).filter(|m| !m.is_empty()).unwrap_or(implied).to_string();
            // Claude nests the commands under "hooks"; Cursor lists them flat.
            let inner = group.get("hooks").and_then(Value::as_array).cloned().unwrap_or_else(|| vec![group.clone()]);
            for h in inner {
                let kind = h.get("type").and_then(Value::as_str).unwrap_or("command");
                let Some(command) = h.get("command").and_then(Value::as_str).filter(|_| kind == "command") else {
                    note(c, format!("{kind} hooks"));
                    continue;
                };
                let mut command = command.to_string();
                // The argument-array form: quote each one for the shell.
                for a in h.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                    command.push_str(&format!(" \"{}\"", a.replace('"', "\\\"")));
                }
                // Gemini counts milliseconds, everyone else seconds.
                let t = h.get("timeout").and_then(Value::as_u64).unwrap_or(60);
                let timeout_secs = if t > 1000 { t / 1000 } else { t }.clamp(1, 600);
                let def = HookDef { event: event.into(), matcher: matcher.clone(), command, timeout_secs };
                if !c.hooks.contains(&def) {
                    c.hooks.push(def);
                }
            }
        }
    }
}

fn note(c: &mut Components, what: String) {
    if !c.unsupported.contains(&what) {
        c.unsupported.push(what);
    }
}

fn read_servers(v: &Value, c: &mut Components) {
    let map = v.get("mcpServers").or_else(|| v.get("mcp_servers")).or_else(|| v.get("servers")).unwrap_or(v);
    let Some(map) = map.as_object() else { return };
    for (name, s) in map {
        if s.get("command").is_some() || s.get("url").is_some() || s.get("httpUrl").is_some() || s.get("serverUrl").is_some() {
            c.servers.insert(name.clone(), s.clone());
        }
    }
}

fn field(key: &str, v: &Value) -> ConfigField {
    let default = match v.get("default") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    };
    ConfigField {
        key: key.to_string(),
        title: Some(str_of(v, "title")).filter(|t| !t.is_empty()).unwrap_or_else(|| key.to_string()),
        description: str_of(v, "description"),
        sensitive: v.get("sensitive").and_then(Value::as_bool).unwrap_or(false),
        required: v.get("required").and_then(Value::as_bool).unwrap_or(false),
        default,
        env: None,
    }
}

/// `${NAME}` references in server configs that nothing else fills in, such as
/// an access token. Asking at install beats a server that fails to start.
fn env_fields(c: &mut Components) {
    let re = regex::Regex::new(r"\$\{(?:env:)?([A-Z][A-Z0-9_]*)(:-[^}]*)?\}").expect("valid");
    let own = ["CLAUDE_PLUGIN_ROOT", "CLAUDE_PLUGIN_DATA", "CLAUDE_PROJECT_DIR", "PLUGIN_ROOT", "PLUGIN_DATA", "CURSOR_PLUGIN_ROOT", "HOME", "DESKTOP", "DOCUMENTS", "DOWNLOADS"];
    let text = serde_json::to_string(&c.servers).unwrap_or_default();
    for m in re.captures_iter(&text) {
        let name = &m[1];
        if own.contains(&name) || m.get(2).is_some() || c.fields.iter().any(|f| f.key == name) || std::env::var(name).is_ok_and(|v| !v.is_empty()) {
            continue;
        }
        let secret = ["TOKEN", "KEY", "SECRET", "PASSWORD", "PAT"].iter().any(|w| name.contains(w));
        c.fields.push(ConfigField { key: name.into(), title: name.into(), description: "Used by this plugin's MCP server.".into(), sensitive: secret, required: false, default: String::new(), env: Some(name.into()) });
    }
}

fn skills(root: &Path, m: &Manifest, entry: &Value) -> Vec<PathBuf> {
    let listed = paths(&both(m, entry, "skills"), root);
    // A marketplace entry at the repository root that lists skills gets only those.
    let only_listed = entry.get("_atRoot").and_then(Value::as_bool).unwrap_or(false) && entry.get("skills").is_some();
    let mut dirs = if only_listed { vec![] } else { vec![root.join("skills")] };
    dirs.extend(listed);
    let mut out = vec![];
    for d in dirs {
        if d.join("SKILL.md").is_file() {
            out.push(d);
        } else {
            out.extend(crate::skills::skill_dirs(&d, 3));
        }
    }
    if out.is_empty() && !only_listed {
        if root.join("SKILL.md").is_file() {
            out.push(root.to_path_buf());
        } else if m.format == "skills" {
            // A plain collection of skills, laid out any way.
            out = crate::skills::skill_dirs(root, 4);
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn collect(root: &Path, m: &Manifest, entry: &Value) -> Components {
    let mut c = Components { skills: skills(root, m, entry), ..Default::default() };

    // Commands and agents: listing them in the manifest replaces the folder.
    let listed = both(m, entry, "commands");
    let mut command_files = vec![];
    if let Some(Value::Object(map)) = m.raw.get("commands") {
        for (name, v) in map {
            if let Some(body) = v.get("content").and_then(Value::as_str) {
                c.commands.push(CommandDef { name: name.clone(), description: str_of(v, "description"), hint: str_of(v, "argumentHint"), body: body.into() });
            } else if let Some(p) = v.get("source").and_then(Value::as_str).and_then(|s| inside(root, s).ok()) {
                command_files.push((name.clone(), p));
            }
        }
    } else if listed.is_empty() {
        command_files = named_files(&root.join("commands"), &["md", "toml"]);
    } else {
        command_files = paths(&listed, root).iter().flat_map(|p| named_files(p, &["md", "toml"])).collect();
    }
    c.commands.extend(command_files.iter().filter_map(|(n, p)| read_command(n, p)));

    let listed = both(m, entry, "agents");
    let agent_paths = if listed.is_empty() { vec![root.join("agents")] } else { paths(&listed, root) };
    c.agents = agent_paths.iter().flat_map(|p| named_files(p, &["md"])).filter_map(|(_, p)| read_agent(&p)).collect();

    // MCP servers: the default files, then what the manifest declares.
    for file in [".mcp.json", "mcp.json"] {
        if let Some(v) = read_json(&root.join(file)) {
            read_servers(&v, &mut c);
        }
    }
    for v in both(m, entry, "mcpServers") {
        match v {
            Value::String(s) if s.ends_with(".json") => {
                if let Some(v) = inside(root, &s).ok().and_then(|p| read_json(&p)) {
                    read_servers(&v, &mut c);
                }
            }
            Value::String(_) => note(&mut c, "bundled .mcpb servers".into()),
            v => read_servers(&v, &mut c),
        }
    }
    if m.format == "mcpb" {
        if let Some(cfg) = m.raw.pointer("/server/mcp_config") {
            let mut cfg = cfg.clone();
            let os = match std::env::consts::OS {
                "windows" => "win32",
                "macos" => "darwin",
                other => other,
            };
            if let Some(over) = cfg.pointer(&format!("/platform_overrides/{os}")).and_then(Value::as_object).cloned() {
                for (k, v) in over {
                    cfg[k] = v;
                }
            }
            if let Some(o) = cfg.as_object_mut() {
                o.remove("platform_overrides");
            }
            let name = if m.name.is_empty() { "server".to_string() } else { m.name.clone() };
            c.servers.insert(name, cfg);
        }
    }

    // Hooks: hooks/hooks.json and anything the manifest adds.
    if let Some(v) = read_json(&root.join("hooks/hooks.json")) {
        read_hooks(&v, &mut c);
    }
    let mut hook_values = both(m, entry, "hooks");
    hook_values.extend(list_of(m.raw.pointer("/extensions/com.openai/hooks")));
    for v in hook_values {
        match v {
            Value::String(s) => {
                if let Some(v) = inside(root, &s).ok().and_then(|p| read_json(&p)) {
                    read_hooks(&v, &mut c);
                }
            }
            v => read_hooks(&v, &mut c),
        }
    }

    // Always-on instructions: a Gemini context file, Cursor's alwaysApply rules.
    if m.format == "gemini" {
        let names = list_of(m.raw.get("contextFileName"));
        let names: Vec<String> = if names.is_empty() { vec!["GEMINI.md".into()] } else { names.iter().filter_map(|v| v.as_str().map(str::to_string)).collect() };
        for n in names {
            if let Some(text) = inside(root, &n).ok().and_then(|p| std::fs::read_to_string(p).ok()) {
                c.context.push((n, text.chars().take(20_000).collect()));
            }
        }
    }
    if m.format == "cursor" {
        for (name, p) in named_files(&root.join("rules"), &["md", "mdc"]) {
            let Ok(text) = std::fs::read_to_string(p) else { continue };
            let (front, body) = frontmatter::split(&text);
            if frontmatter::flag(&front, "alwaysApply") == Some(true) {
                c.context.push((name, body.chars().take(10_000).collect()));
            }
        }
    }

    // Values the user has to give.
    let mut user_config: Map<String, Value> = Map::new();
    for source in [entry.get("userConfig"), m.raw.get("userConfig"), m.raw.get("user_config")].into_iter().flatten() {
        if let Some(o) = source.as_object() {
            user_config.extend(o.clone());
        }
    }
    c.fields = user_config.iter().map(|(k, v)| field(k, v)).collect();
    if m.format == "gemini" {
        for s in list_of(m.raw.get("settings")) {
            let env = str_of(&s, "envVar");
            if env.is_empty() {
                continue;
            }
            let mut f = field(&env, &s);
            f.title = Some(str_of(&s, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| env.clone());
            f.env = Some(env);
            c.fields.push(f);
        }
    }
    env_fields(&mut c);

    for (key, file, label) in [("lspServers", ".lsp.json", "language servers"), ("outputStyles", "output-styles", "output styles"), ("themes", "themes", "themes"), ("monitors", "monitors", "background monitors"), ("workflows", "workflows", "workflows"), ("apps", ".app.json", "ChatGPT apps")] {
        let declared = m.raw.get(key).is_some() || m.raw.pointer(&format!("/experimental/{key}")).is_some();
        let has_file = if file == ".app.json" { read_json(&root.join(file)).is_some_and(|v| v["apps"].as_object().is_some_and(|a| !a.is_empty())) } else { root.join(file).exists() };
        if declared || has_file {
            note(&mut c, label.into());
        }
    }
    c
}
