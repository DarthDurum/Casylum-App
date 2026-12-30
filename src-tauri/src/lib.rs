mod agent;
mod keys;
mod mcp;
mod net;
mod projects;
mod providers;
mod settings;
mod skills;
mod commands;
mod frontmatter;
mod hooks;
mod plugins;
mod subagents;
mod pricing;
mod terminal;
mod tools;
mod types;

use agent::{AgentState, Decision, SendArgs};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};

struct App {
    agent: Arc<AgentState>,
    mcp: Arc<mcp::Manager>,
    http: reqwest::Client,
    terms: terminal::Terminals,
}

type Res<T> = Result<T, String>;

fn e<E: std::fmt::Display>(err: E) -> String {
    // `{:#}` keeps an anyhow chain's causes (e.g. the TLS or DNS error under
    // "error sending request").
    format!("{err:#}")
}

// ---------- settings & keys ----------

#[tauri::command]
fn get_settings() -> settings::Settings {
    settings::load()
}

#[tauri::command]
fn save_settings(settings: settings::Settings) -> Res<()> {
    // The UI sends its whole copy of the settings. Recent folders and
    // switched-off skills are changed by their own commands, so keep what is
    // on disk: a stale copy (after a skill toggle or a new project) must not
    // undo those changes.
    let mut settings = settings;
    let disk = settings::load();
    settings.recent_projects = disk.recent_projects;
    settings.disabled_skills = disk.disabled_skills;
    settings::save(&settings).map_err(e)
}

#[derive(Serialize)]
struct ProviderStatus {
    #[serde(flatten)]
    info: providers::ProviderInfo,
    has_key: bool,
    /// Hint for the first key.
    key_hint: Option<String>,
    /// Hints for every key, in the order they are tried.
    key_hints: Vec<String>,
}

#[tauri::command]
async fn list_providers() -> Vec<ProviderStatus> {
    // Keychain reads can block (unlock prompts), so keep them off the main thread.
    tauri::async_runtime::spawn_blocking(|| {
        providers::all(&settings::load())
            .into_iter()
            .map(|info| {
                let hints = keys::hints(&info.id);
                ProviderStatus { has_key: !hints.is_empty(), key_hint: hints.first().cloned(), key_hints: hints, info }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Run a keychain change off the main thread and drop the cached model list.
async fn change_keys(provider: String, f: impl FnOnce(&str) -> anyhow::Result<()> + Send + 'static) -> Res<()> {
    providers::models::invalidate(&provider);
    tauri::async_runtime::spawn_blocking(move || f(&provider)).await.map_err(e)?.map_err(e)
}

/// Replace the first key (or add one when there is none).
#[tauri::command]
async fn set_api_key(provider: String, key: String) -> Res<()> {
    change_keys(provider, move |p| keys::set(p, &key)).await
}

/// Add a fallback key at the end of the provider's list.
#[tauri::command]
async fn add_api_key(provider: String, key: String) -> Res<()> {
    change_keys(provider, move |p| keys::add(p, &key)).await
}

/// Remove one key, or every key when `index` is missing.
#[tauri::command]
async fn delete_api_key(provider: String, index: Option<usize>) -> Res<()> {
    change_keys(provider, move |p| match index {
        Some(i) => keys::remove(p, i),
        None => keys::delete(p),
    })
    .await
}

/// Move a key to another place in the order they are tried.
#[tauri::command]
async fn move_api_key(provider: String, from: usize, to: usize) -> Res<()> {
    change_keys(provider, move |p| keys::reorder(p, from, to)).await
}

/// Models the user's key can use, fetched from the provider (cached).
#[tauri::command]
async fn list_models(st: State<'_, App>, provider: String, refresh: Option<bool>) -> Res<providers::models::ModelList> {
    let p = provider.clone();
    let all = tauri::async_runtime::spawn_blocking(move || keys::list(&p)).await.map_err(e)?;
    let key = providers::failover::best_key(&provider, &all);
    let s = settings::load();
    let base = providers::base_url(&provider, &s);
    Ok(providers::models::list(&st.http, &provider, key, base, refresh.unwrap_or(false)).await)
}

// ---------- projects & sessions ----------

#[tauri::command]
fn add_recent_project(path: String) -> Res<settings::Settings> {
    let mut s = settings::load();
    s.recent_projects.retain(|p| p != &path);
    s.recent_projects.insert(0, path);
    s.recent_projects.truncate(20);
    settings::save(&s).map_err(e)?;
    Ok(s)
}

#[tauri::command]
fn remove_recent_project(path: String) -> Res<settings::Settings> {
    let mut s = settings::load();
    s.recent_projects.retain(|p| p != &path);
    settings::save(&s).map_err(e)?;
    Ok(s)
}

#[tauri::command]
fn list_sessions(project: Option<String>) -> Vec<agent::SessionSummary> {
    agent::list_sessions(project.as_deref())
}

#[tauri::command]
fn create_session(project: String, provider: String, model: String, project_id: Option<String>) -> Res<agent::Session> {
    let s = agent::new_session(&project, &provider, &model, project_id.filter(|p| !p.is_empty()));
    agent::save_session(&s).map_err(e)?;
    Ok(s)
}

#[tauri::command]
fn load_session(id: String) -> Res<Value> {
    let s = agent::load_session(&id).map_err(e)?;
    let runs = agent::runs_summary(&s);
    let mut v = serde_json::to_value(&s).map_err(e)?;
    v["runs"] = runs;
    Ok(v)
}

#[tauri::command]
fn delete_session(st: State<'_, App>, id: String) -> Res<()> {
    // Stop a run first, or its next save would bring the chat back.
    if st.agent.running.lock().contains_key(&id) {
        return Err("Stop this chat before deleting it.".into());
    }
    agent::delete_session(&id).map_err(e)
}

/// Each chat has its own folder; changing it never touches other chats.
#[tauri::command]
fn set_session_project(st: State<'_, App>, id: String, project: String) -> Res<()> {
    if st.agent.running.lock().contains_key(&id) {
        return Err("Wait for this chat to finish before changing its folder.".into());
    }
    let mut s = agent::load_session(&id).map_err(e)?;
    s.project = project;
    agent::save_session(&s).map_err(e)
}

/// Move a chat into a project (or out of one with `None`). A chat without a
/// folder takes the project's folder.
#[tauri::command]
fn set_session_group(st: State<'_, App>, id: String, project_id: Option<String>) -> Res<agent::Session> {
    if st.agent.running.lock().contains_key(&id) {
        return Err("Wait for this chat to finish first.".into());
    }
    let mut s = agent::load_session(&id).map_err(e)?;
    let group = match project_id.filter(|p| !p.is_empty()) {
        Some(pid) => Some(projects::get(&pid).ok_or("That project no longer exists.")?),
        None => None,
    };
    if let Some(g) = &group {
        if s.project.is_empty() && !g.folder.is_empty() {
            s.project = g.folder.clone();
        }
    }
    s.project_id = group.map(|g| g.id);
    agent::save_session(&s).map_err(e)?;
    Ok(s)
}

// ---------- projects (groups of chats) ----------

#[tauri::command]
fn projects_list() -> Vec<projects::Project> {
    projects::list()
}

#[tauri::command]
fn project_create(name: String, folder: String, instructions: String) -> Res<projects::Project> {
    let p = projects::create(&name, &folder, &instructions).map_err(e)?;
    if !p.folder.is_empty() {
        let _ = add_recent_project(p.folder.clone());
    }
    Ok(p)
}

#[tauri::command]
fn project_update(id: String, name: String, folder: String, instructions: String) -> Res<projects::Project> {
    projects::update(&id, &name, &folder, &instructions).map_err(e)
}

#[tauri::command]
fn project_delete(id: String) -> Res<()> {
    projects::delete(&id).map_err(e)
}

#[tauri::command]
fn rename_session(st: State<'_, App>, id: String, title: String) -> Res<()> {
    if st.agent.running.lock().contains_key(&id) {
        return Err("Wait for this chat to finish before renaming it.".into());
    }
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return Err("A chat needs a name.".into());
    }
    let mut s = agent::load_session(&id).map_err(e)?;
    s.title = title.chars().take(120).collect();
    agent::save_session(&s).map_err(e)
}

// ---------- agent ----------

/// Replace a chat's messages after the user deletes, edits or retries one.
#[tauri::command]
fn set_messages(st: State<'_, App>, id: String, messages: Vec<types::Message>) -> Res<()> {
    if st.agent.running.lock().contains_key(&id) {
        return Err("Wait for this chat to finish first.".into());
    }
    let mut s = agent::load_session(&id).map_err(e)?;
    s.messages = messages;
    agent::save_session(&s).map_err(e)
}

#[tauri::command]
fn agent_send(
    app: AppHandle,
    st: State<'_, App>,
    session_id: String,
    text: String,
    attachments: Option<Vec<types::Block>>,
    provider: String,
    model: String,
) -> Res<()> {
    if st.agent.running.lock().contains_key(&session_id) {
        return Err("This chat is already running.".into());
    }
    let state = st.agent.clone();
    let http = st.http.clone();
    let attachments = attachments.unwrap_or_default();
    let mcp = st.mcp.clone();
    tauri::async_runtime::spawn(agent::run_agent(app, state, http, mcp, SendArgs { session_id, text, attachments, provider, model }));
    Ok(())
}

#[tauri::command]
fn agent_stop(st: State<'_, App>, session_id: String) {
    if let Some(t) = st.agent.running.lock().get(&session_id) {
        t.cancel();
    }
}

#[tauri::command]
fn agent_running(st: State<'_, App>) -> Vec<String> {
    st.agent.running.lock().keys().cloned().collect()
}

#[tauri::command]
fn agent_decide(st: State<'_, App>, request_id: String, decision: Decision) {
    if let Some(tx) = st.agent.approvals.lock().remove(&request_id) {
        let _ = tx.send(decision);
    }
}

#[tauri::command]
fn revert_run(st: State<'_, App>, session_id: String, run_id: String) -> Res<Vec<String>> {
    // Undoing while the chat works would put files back under the agent's
    // feet, and its next save would forget that the run was undone.
    if st.agent.running.lock().contains_key(&session_id) {
        return Err("Wait for this chat to finish before undoing.".into());
    }
    agent::revert_run(&session_id, &run_id).map_err(e)
}

// ---------- files ----------

#[derive(Serialize)]
struct Entry {
    name: String,
    path: String,
    is_dir: bool,
}

#[tauri::command]
fn fs_list(root: String, rel: Option<String>) -> Res<Vec<Entry>> {
    let rootp = std::path::Path::new(&root);
    let dir = tools::resolve(rootp, rel.as_deref().unwrap_or(".")).map_err(e)?;
    let canon_root = rootp.canonicalize().map_err(e)?;
    let mut out: Vec<Entry> = ignore::WalkBuilder::new(&dir)
        .max_depth(Some(1))
        .hidden(false)
        .filter_entry(|x| x.file_name() != ".git")
        .build()
        .flatten()
        .filter(|x| x.depth() == 1)
        .map(|x| Entry {
            name: x.file_name().to_string_lossy().to_string(),
            path: x.path().strip_prefix(&canon_root).unwrap_or(x.path()).to_string_lossy().replace('\\', "/"),
            is_dir: x.file_type().is_some_and(|t| t.is_dir()),
        })
        .collect();
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

#[tauri::command]
fn fs_read(root: String, rel: String) -> Res<String> {
    let p = tools::resolve(std::path::Path::new(&root), &rel).map_err(e)?;
    let meta = std::fs::metadata(&p).map_err(e)?;
    if meta.len() > 5_000_000 {
        return Err("File is too large to preview".into());
    }
    let bytes = std::fs::read(&p).map_err(e)?;
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Err("Binary file".into());
    }
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

const MAX_IMAGE: u64 = 5 * 1024 * 1024;
const MAX_TEXT: u64 = 1024 * 1024;

/// Read a file the user picked or dropped so it can ride along with a message.
#[tauri::command]
async fn read_attachment(path: String) -> Res<types::Block> {
    use base64::Engine;
    tauri::async_runtime::spawn_blocking(move || {
        let p = std::path::Path::new(&path);
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
        let meta = std::fs::metadata(p).map_err(e)?;
        if meta.is_dir() {
            return Err(format!("{name} is a folder"));
        }
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        let image = match ext.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "gif" => Some("image/gif"),
            "webp" => Some("image/webp"),
            _ => None,
        };
        if let Some(media_type) = image {
            if meta.len() > MAX_IMAGE {
                return Err(format!("{name} is over 5 MB"));
            }
            let data = base64::engine::general_purpose::STANDARD.encode(std::fs::read(p).map_err(e)?);
            return Ok(types::Block::Image { name, media_type: media_type.into(), data });
        }
        if meta.len() > MAX_TEXT {
            return Err(format!("{name} is over 1 MB"));
        }
        let bytes = std::fs::read(p).map_err(e)?;
        if bytes.iter().take(8000).any(|b| *b == 0) {
            return Err(format!("{name} isn't a text file or image"));
        }
        Ok(types::Block::File { name, text: String::from_utf8_lossy(&bytes).to_string() })
    })
    .await
    .map_err(e)?
}

// ---------- skills ----------

#[tauri::command]
fn skills_list(project: Option<String>) -> Vec<skills::Skill> {
    skills::list(project.as_deref(), &settings::load().disabled_skills)
}

#[tauri::command]
fn skill_read(dir: String) -> Res<String> {
    skills::read(&dir).map_err(e)
}

#[tauri::command]
fn skill_save(scope: String, project: Option<String>, name: String, content: String) -> Res<String> {
    skills::save(&scope, project.as_deref(), &name, &content).map_err(e)
}

#[tauri::command]
fn skill_delete(dir: String) -> Res<()> {
    skills::delete(&dir).map_err(e)
}

#[tauri::command]
fn skill_toggle(scope: String, name: String, enabled: bool) -> Res<()> {
    skills_toggle(vec![skills::SkillRef { scope, name }], enabled)
}

/// Switch several skills on or off with one write to the settings file.
#[tauri::command]
fn skills_toggle(skills: Vec<skills::SkillRef>, enabled: bool) -> Res<()> {
    let mut s = settings::load();
    skills::set_enabled(&mut s.disabled_skills, &skills, enabled);
    settings::save(&s).map_err(e)
}

/// Delete several skills. One that can't be deleted doesn't stop the rest.
#[tauri::command]
async fn skills_delete(dirs: Vec<String>) -> Res<skills::DeleteReport> {
    tauri::async_runtime::spawn_blocking(move || skills::delete_many(&dirs)).await.map_err(e)
}

/// Install skills from a .zip or .skill file.
#[tauri::command]
async fn skill_import_zip(path: String, scope: String, project: Option<String>) -> Res<Vec<skills::Imported>> {
    tauri::async_runtime::spawn_blocking(move || skills::import_zip(&path, &scope, project.as_deref())).await.map_err(e)?.map_err(e)
}

/// Install skills from .md, .zip or .skill files.
#[tauri::command]
async fn skill_import_files(paths: Vec<String>, scope: String, project: Option<String>) -> Res<skills::ImportReport> {
    tauri::async_runtime::spawn_blocking(move || skills::import_files(&paths, &scope, project.as_deref())).await.map_err(e)?.map_err(e)
}

// ---------- MCP servers ----------

#[tauri::command]
fn mcp_status(st: State<'_, App>) -> Vec<mcp::ServerStatus> {
    st.mcp.statuses()
}

/// The raw config text and where it lives.
#[tauri::command]
fn mcp_config() -> Value {
    json!({ "path": mcp::config::path().to_string_lossy(), "text": mcp::config::read_text() })
}

/// Save the whole config (pasted or edited JSON) and reconnect.
#[tauri::command]
fn mcp_save_config(st: State<'_, App>, text: String) -> Res<()> {
    mcp::config::save_text(&text).map_err(e)?;
    match st.mcp.sync() {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Add or edit one server from the form.
#[tauri::command]
fn mcp_put_server(st: State<'_, App>, name: String, server: Value, previous: Option<String>) -> Res<()> {
    mcp::config::put_server(name.trim(), server, previous.as_deref()).map_err(e)?;
    st.mcp.sync();
    Ok(())
}

#[tauri::command]
fn mcp_remove_server(st: State<'_, App>, name: String) -> Res<()> {
    if let Some((plugin, _)) = st.mcp.plugin_of(&name) {
        return Err(format!("{name} comes with the plugin {plugin}. Remove the plugin instead."));
    }
    mcp::config::remove_server(&name).map_err(e)?;
    st.mcp.sync();
    Ok(())
}

#[tauri::command]
fn mcp_set_enabled(st: State<'_, App>, name: String, enabled: bool) -> Res<()> {
    match st.mcp.plugin_of(&name) {
        Some((plugin, key)) => plugins::Store::default().set_server_enabled(&plugin, &key, enabled).map_err(e)?,
        None => mcp::config::set_disabled(&name, !enabled).map_err(e)?,
    }
    st.mcp.sync();
    Ok(())
}

/// Bring in servers from Claude Desktop, Claude Code, Codex, Cursor and other
/// apps, and from the chat folder's own config files.
#[tauri::command]
fn mcp_import_apps(st: State<'_, App>, project: Option<String>) -> Res<mcp::config::ImportReport> {
    let r = mcp::config::import_from_apps(project.as_deref()).map_err(e)?;
    st.mcp.sync();
    Ok(r)
}

#[tauri::command]
fn mcp_restart(st: State<'_, App>, name: String) {
    st.mcp.restart(&name);
}

/// Sign in to a remote server in the browser, then reconnect it.
#[tauri::command]
async fn mcp_sign_in(st: State<'_, App>, name: String) -> Res<()> {
    let url = st.mcp.url_of(&name).ok_or_else(|| format!("{name} isn't a remote server, so it has no sign-in."))?;
    let http = st.http.clone();
    let mcp = st.mcp.clone();
    let log_name = name.clone();
    let res = mcp::oauth::authorize(
        &http,
        &url,
        |u| tauri_plugin_opener::open_url(u, None::<&str>).map_err(|e| anyhow::anyhow!("Couldn't open the browser: {e}")),
        move |l| mcp.log_to(&log_name, l),
    )
    .await;
    if let Err(err) = &res {
        st.mcp.log_to(&name, format!("Sign-in failed: {err}"));
    }
    res.map_err(e)?;
    st.mcp.restart(&name);
    Ok(())
}

#[tauri::command]
fn mcp_sign_out(st: State<'_, App>, name: String) -> Res<()> {
    if let Some(url) = st.mcp.url_of(&name) {
        mcp::oauth::forget(&url).map_err(e)?;
    }
    st.mcp.restart(&name);
    Ok(())
}

/// Run a local server's own browser sign-in, then reconnect it.
#[tauri::command]
async fn mcp_run_login(st: State<'_, App>, name: String, args: Vec<String>) -> Res<()> {
    st.mcp.run_login(&name, &args).await.map_err(e)?;
    st.mcp.restart(&name);
    Ok(())
}

/// Whether "Sign in with Google" is built in, and whether this plugin is signed in.
#[tauri::command]
fn google_status(plugin: String) -> Value {
    json!({ "available": mcp::google::available(), "signed_in": mcp::google::signed_in(&plugin) })
}

#[tauri::command]
async fn google_sign_in(st: State<'_, App>, name: String, plugin: String, scopes: Vec<String>) -> Res<()> {
    let http = st.http.clone();
    mcp::google::sign_in(&http, &plugin, &scopes, |u| tauri_plugin_opener::open_url(u, None::<&str>).map_err(|e| anyhow::anyhow!("Couldn't open the browser: {e}")))
        .await
        .map_err(e)?;
    st.mcp.restart(&name);
    Ok(())
}

#[tauri::command]
fn google_sign_out(st: State<'_, App>, name: String, plugin: String) -> Res<()> {
    mcp::google::sign_out(&plugin).map_err(e)?;
    st.mcp.restart(&name);
    Ok(())
}

#[tauri::command]
fn mcp_logs(st: State<'_, App>, name: String) -> Vec<String> {
    st.mcp.logs(&name)
}

#[tauri::command]
fn skills_paths(project: Option<String>) -> Value {
    json!({
        "global": skills::global_dir().to_string_lossy(),
        "project": project.filter(|p| !p.is_empty()).map(|p| skills::project_dir(&p).to_string_lossy().to_string()),
    })
}

// ---------- plugins ----------

#[tauri::command]
fn plugin_list() -> Vec<plugins::PluginInfo> {
    plugins::Store::default().list()
}

/// Fetch what the user pointed at: a plugin to confirm, or a marketplace.
#[tauri::command]
async fn plugin_inspect(st: State<'_, App>, source: String) -> Res<plugins::Inspection> {
    let http = st.http.clone();
    plugins::Store::default().inspect(&http, &source).await.map_err(|x| net::describe(&x))
}

#[tauri::command]
async fn plugin_inspect_entry(st: State<'_, App>, marketplace: String, plugin: String) -> Res<plugins::Preview> {
    let http = st.http.clone();
    plugins::Store::default().inspect_entry(&http, &marketplace, &plugin).await.map_err(|x| net::describe(&x))
}

#[tauri::command]
async fn plugin_inspect_update(st: State<'_, App>, name: String) -> Res<plugins::Inspection> {
    let http = st.http.clone();
    plugins::Store::default().inspect_update(&http, &name).await.map_err(|x| net::describe(&x))
}

/// Install what `plugin_inspect` staged, after the user saw what it contains.
#[tauri::command]
fn plugin_install(st: State<'_, App>, staging_id: String, config: std::collections::BTreeMap<String, String>) -> Res<String> {
    let name = plugins::Store::default().install(&staging_id, config).map_err(e)?;
    st.mcp.sync();
    st.agent.session_context.lock().clear();
    Ok(name)
}

#[tauri::command]
fn plugin_discard(staging_id: String) {
    plugins::Store::default().discard(&staging_id);
}

#[tauri::command]
fn plugin_remove(st: State<'_, App>, name: String) -> Res<()> {
    plugins::Store::default().remove(&name).map_err(e)?;
    st.mcp.sync();
    st.agent.session_context.lock().clear();
    Ok(())
}

#[tauri::command]
fn plugin_set_enabled(st: State<'_, App>, name: String, enabled: bool) -> Res<()> {
    plugins::Store::default().set_enabled(&name, enabled).map_err(e)?;
    st.mcp.sync();
    st.agent.session_context.lock().clear();
    Ok(())
}

#[tauri::command]
fn plugin_set_config(st: State<'_, App>, name: String, config: std::collections::BTreeMap<String, String>) -> Res<()> {
    plugins::Store::default().set_config(&name, config).map_err(e)?;
    st.mcp.sync();
    st.agent.session_context.lock().clear();
    Ok(())
}

#[tauri::command]
fn marketplace_list() -> Vec<plugins::Catalog> {
    plugins::Store::default().marketplaces()
}

#[tauri::command]
async fn marketplace_refresh(st: State<'_, App>, name: String) -> Res<plugins::Catalog> {
    let http = st.http.clone();
    plugins::Store::default().refresh_marketplace(&http, &name).await.map_err(|x| net::describe(&x))
}

#[tauri::command]
fn marketplace_remove(name: String) -> Res<()> {
    plugins::Store::default().remove_marketplace(&name).map_err(e)
}

/// What can be typed after "/".
#[tauri::command]
fn commands_list(st: State<'_, App>, project: Option<String>) -> Vec<commands::Command> {
    let mut out = commands::list(project.as_deref(), &settings::load().disabled_skills);
    for (server, p) in st.mcp.prompts() {
        out.push(commands::Command {
            name: format!("{server}:{}", p.name),
            description: p.description,
            hint: p.args.iter().map(|a| format!("[{a}]")).collect::<Vec<_>>().join(" "),
            kind: "prompt".into(),
            source: server,
            body: Default::default(),
        });
    }
    out
}

// ---------- terminal ----------

#[tauri::command]
fn pty_spawn(app: AppHandle, st: State<'_, App>, cwd: String, cols: u16, rows: u16) -> Res<String> {
    st.terms.spawn(app, &cwd, cols, rows).map_err(e)
}

#[tauri::command]
fn pty_write(st: State<'_, App>, id: String, data: String) -> Res<()> {
    st.terms.write(&id, &data).map_err(e)
}

#[tauri::command]
fn pty_resize(st: State<'_, App>, id: String, cols: u16, rows: u16) -> Res<()> {
    st.terms.resize(&id, cols, rows).map_err(e)
}

#[tauri::command]
fn pty_kill(st: State<'_, App>, id: String) {
    st.terms.kill(&id);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Plugin configs point at their own files with ${CASYLUM_DATA}/plugins/….
    std::env::set_var("CASYLUM_DATA", settings::data_dir());
    let http = net::client();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // Connect MCP servers in the background; chats work meanwhile.
            {
                let st = app.state::<App>();
                st.mcp.set_app(app.handle().clone());
                st.mcp.sync();
            }
            // In-app updates come from GitHub Releases (see plugins.updater in tauri.conf.json).
            #[cfg(desktop)]
            {
                app.handle().plugin(tauri_plugin_updater::Builder::new().build())?;
                app.handle().plugin(tauri_plugin_process::init())?;
            }
            Ok(())
        })
        .manage(App { agent: Arc::new(AgentState::default()), mcp: mcp::Manager::new(http.clone()), http, terms: Default::default() })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            list_providers,
            set_api_key,
            add_api_key,
            delete_api_key,
            move_api_key,
            list_models,
            add_recent_project,
            remove_recent_project,
            list_sessions,
            create_session,
            load_session,
            delete_session,
            rename_session,
            set_session_group,
            projects_list,
            project_create,
            project_update,
            project_delete,
            skill_import_zip,
            skill_import_files,
            mcp_status,
            mcp_config,
            mcp_save_config,
            mcp_put_server,
            mcp_remove_server,
            mcp_set_enabled,
            mcp_restart,
            mcp_sign_in,
            mcp_sign_out,
            mcp_run_login,
            google_status,
            google_sign_in,
            google_sign_out,
            mcp_import_apps,
            mcp_logs,
            set_messages,
            set_session_project,
            read_attachment,
            agent_send,
            agent_stop,
            agent_running,
            agent_decide,
            revert_run,
            fs_list,
            fs_read,
            skills_list,
            skill_read,
            skill_save,
            skill_delete,
            skill_toggle,
            skills_toggle,
            skills_delete,
            skills_paths,
            plugin_list,
            plugin_inspect,
            plugin_inspect_entry,
            plugin_inspect_update,
            plugin_install,
            plugin_discard,
            plugin_remove,
            plugin_set_enabled,
            plugin_set_config,
            marketplace_list,
            marketplace_refresh,
            marketplace_remove,
            commands_list,
            pty_spawn,
            pty_write,
            pty_resize,
            pty_kill,
        ])
        .build(tauri::generate_context!())
        .expect("error while running Casylum")
        .run(|app, ev| {
            // Stop MCP server processes when the app quits.
            if let tauri::RunEvent::Exit = ev {
                app.state::<App>().mcp.shutdown_all();
            }
        });
}
