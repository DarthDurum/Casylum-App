//! Installed plugins and marketplaces.
//!
//! ~/.config/casylum/extensions/
//!   registry.json           what is installed and switched on
//!   plugins/<name>/         each plugin's files
//!   data/<name>/            ${CLAUDE_PLUGIN_DATA}
//!   marketplaces/<name>/    saved marketplace catalogs
//!   staging/<id>/           a fetched plugin waiting for the user's yes

pub mod components;
pub mod fetch;

use anyhow::{anyhow, bail, Result};
use components::{Components, ConfigField, Manifest};
use fetch::Source;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Installed {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub description: String,
    pub format: String,
    /// What to fetch again to update it.
    pub source: String,
    /// The marketplace it was picked from, if any.
    pub marketplace: Option<String>,
    pub enabled: bool,
    /// The marketplace entry, which may declare components of its own.
    pub entry: Value,
    pub config: BTreeMap<String, String>,
    pub disabled_servers: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Marketplace {
    pub name: String,
    pub description: String,
    pub source: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Registry {
    plugins: Vec<Installed>,
    marketplaces: Vec<Marketplace>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Staged {
    root: PathBuf,
    name: String,
    source: String,
    marketplace: Option<String>,
    entry: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerPreview {
    pub name: String,
    /// The command line it runs, or the address it connects to.
    pub target: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Named {
    pub name: String,
    pub description: String,
}

/// Everything a plugin would add, shown before it is installed and after.
#[derive(Debug, Clone, Serialize)]
pub struct Contents {
    pub skills: Vec<Named>,
    pub commands: Vec<Named>,
    pub agents: Vec<Named>,
    pub servers: Vec<ServerPreview>,
    pub hooks: Vec<components::HookDef>,
    pub context: Vec<String>,
    pub unsupported: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Preview {
    pub staging_id: String,
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub description: String,
    pub format: String,
    pub source: String,
    pub contents: Contents,
    pub fields: Vec<ConfigField>,
    pub config: BTreeMap<String, String>,
    /// The installed version, when this would replace one.
    pub replaces: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub name: String,
    pub description: String,
    pub category: String,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Catalog {
    pub name: String,
    pub description: String,
    pub source: String,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Inspection {
    Plugin { preview: Preview },
    Marketplace { catalog: Catalog },
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginInfo {
    #[serde(flatten)]
    pub record: InstalledView,
    pub contents: Contents,
    pub fields: Vec<ConfigField>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstalledView {
    pub name: String,
    pub display_name: String,
    pub version: String,
    pub description: String,
    pub format: String,
    pub source: String,
    pub marketplace: Option<String>,
    pub enabled: bool,
    pub config: BTreeMap<String, String>,
    pub dir: String,
}

/// An installed, switched-on plugin with its parts read from disk.
pub struct Loaded {
    pub record: Installed,
    pub root: PathBuf,
    pub data: PathBuf,
    pub parts: Components,
}

const MARKETPLACE_FILES: [&str; 4] = [".claude-plugin/marketplace.json", ".agents/plugins/marketplace.json", ".cursor-plugin/marketplace.json", "marketplace.json"];

/// A folder-safe name: lower case, letters, digits and dashes.
pub fn safe_name(raw: &str) -> String {
    let mut s: String = raw.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '.' { c.to_ascii_lowercase() } else { '-' }).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    s.trim_matches(['-', '.']).chars().take(64).collect()
}

pub struct Store {
    pub base: PathBuf,
}

impl Default for Store {
    fn default() -> Self {
        Self { base: crate::settings::data_dir().join("extensions") }
    }
}

/// Serialises changes to registry.json within the app.
static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

impl Store {
    fn registry(&self) -> Registry {
        std::fs::read_to_string(self.base.join("registry.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn change<T>(&self, f: impl FnOnce(&mut Registry) -> Result<T>) -> Result<T> {
        let _guard = LOCK.lock();
        std::fs::create_dir_all(&self.base)?;
        let path = self.base.join("registry.json");
        // A damaged file must not be overwritten with an empty one.
        let mut reg: Registry = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| anyhow!("{} is damaged: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Registry::default(),
            Err(e) => return Err(e.into()),
        };
        let out = f(&mut reg)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&reg)?)?;
        std::fs::rename(tmp, path)?;
        Ok(out)
    }

    fn plugin_dir(&self, name: &str) -> PathBuf {
        self.base.join("plugins").join(name)
    }

    fn data_dir(&self, name: &str) -> PathBuf {
        self.base.join("data").join(name)
    }

    fn parts_of(&self, root: &Path, entry: &Value) -> (Manifest, Components) {
        let m = components::read_manifest(root, entry);
        let c = components::collect(root, &m, entry);
        (m, c)
    }

    /// Every switched-on plugin with its components.
    pub fn loaded(&self) -> Vec<Loaded> {
        self.registry()
            .plugins
            .into_iter()
            .filter(|p| p.enabled)
            .filter_map(|record| {
                let root = self.plugin_dir(&record.name);
                if !root.is_dir() {
                    return None;
                }
                let (_, parts) = self.parts_of(&root, &record.entry);
                Some(Loaded { data: self.data_dir(&record.name), record, root, parts })
            })
            .collect()
    }

    fn contents(&self, c: &Components, root: &Path) -> Contents {
        let named = |name: &str, description: &str| Named { name: name.into(), description: description.into() };
        Contents {
            skills: c.skills.iter().filter_map(|d| crate::skills::read_skill(d, "plugin", "")).map(|s| named(&s.name, &s.description)).collect(),
            commands: c.commands.iter().map(|x| named(&x.name, &x.description)).collect(),
            agents: c.agents.iter().map(|x| named(&x.name, &x.description)).collect(),
            servers: c
                .servers
                .iter()
                .map(|(name, cfg)| {
                    let url = ["url", "httpUrl", "serverUrl"].iter().find_map(|k| cfg.get(*k).and_then(Value::as_str));
                    let target = match url {
                        Some(u) => u.to_string(),
                        None => {
                            let mut line = cfg["command"].as_str().unwrap_or_default().to_string();
                            for a in cfg["args"].as_array().into_iter().flatten() {
                                line.push(' ');
                                line.push_str(a.as_str().unwrap_or_default());
                            }
                            line.replace(&*root.to_string_lossy(), ".")
                        }
                    };
                    ServerPreview { name: name.clone(), target }
                })
                .collect(),
            hooks: c.hooks.clone(),
            context: c.context.iter().map(|(n, _)| n.clone()).collect(),
            unsupported: c.unsupported.clone(),
        }
    }

    pub fn list(&self) -> Vec<PluginInfo> {
        self.registry()
            .plugins
            .into_iter()
            .map(|p| {
                let root = self.plugin_dir(&p.name);
                let (_, c) = self.parts_of(&root, &p.entry);
                PluginInfo {
                    contents: self.contents(&c, &root),
                    fields: c.fields,
                    record: InstalledView {
                        dir: root.to_string_lossy().to_string(),
                        name: p.name,
                        display_name: p.display_name,
                        version: p.version,
                        description: p.description,
                        format: p.format,
                        source: p.source,
                        marketplace: p.marketplace,
                        enabled: p.enabled,
                        config: p.config,
                    },
                }
            })
            .collect()
    }

    fn staging(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            bail!("That install is no longer waiting. Start again.");
        }
        Ok(self.base.join("staging").join(id))
    }

    pub fn discard(&self, id: &str) {
        if let Ok(dir) = self.staging(id) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn preview(&self, id: &str, staged: &Staged) -> Result<Preview> {
        let (m, c) = self.parts_of(&staged.root, &staged.entry);
        if c.skills.is_empty() && c.commands.is_empty() && c.agents.is_empty() && c.servers.is_empty() && c.hooks.is_empty() && c.context.is_empty() {
            let why = if c.unsupported.is_empty() { String::new() } else { format!(" It only has {}, which Casylum can't use.", c.unsupported.join(", ")) };
            bail!("Nothing to install: no skills, commands, agents, MCP servers or hooks were found.{why}");
        }
        let old = self.registry().plugins.into_iter().find(|p| p.name == staged.name);
        Ok(Preview {
            staging_id: id.to_string(),
            name: staged.name.clone(),
            display_name: Some(m.display_name).filter(|s| !s.is_empty()).unwrap_or_else(|| staged.name.clone()),
            version: m.version,
            description: m.description,
            format: m.format,
            source: staged.source.clone(),
            contents: self.contents(&c, &staged.root),
            config: old.as_ref().map(|o| o.config.clone()).unwrap_or_default(),
            replaces: old.map(|o| o.version),
            fields: c.fields,
        })
    }

    fn stage(&self, id: &str, staged: Staged) -> Result<Preview> {
        let dir = self.staging(id)?;
        let preview = self.preview(id, &staged);
        match preview {
            Ok(p) => {
                std::fs::write(dir.join("staged.json"), serde_json::to_vec(&staged)?)?;
                Ok(p)
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(dir);
                Err(e)
            }
        }
    }

    /// Fetch whatever the user pointed at and say what it is: one plugin ready
    /// to install, or a marketplace to pick from.
    pub async fn inspect(&self, http: &reqwest::Client, input: &str) -> Result<Inspection> {
        let source = fetch::parse(input)?;
        let _ = std::fs::remove_dir_all(self.base.join("staging"));
        let id = uuid::Uuid::new_v4().to_string();
        let work = self.staging(&id)?;
        let mut root = match fetch::fetch(http, &source, &work).await {
            Ok(r) => r,
            Err(e) => {
                self.discard(&id);
                return Err(e);
            }
        };
        let fallback = match &source {
            Source::Local(p) => p.file_stem().map(|s| s.to_string_lossy().to_string()),
            Source::GitHub { repo, path, .. } => path.as_deref().unwrap_or(repo).rsplit('/').next().map(str::to_string),
            Source::Git { url, .. } | Source::Archive(url) => url.trim_end_matches('/').rsplit('/').next().map(|s| s.trim_end_matches(".git").trim_end_matches(".zip").to_string()),
            Source::Npm { package, .. } => package.rsplit('/').next().map(str::to_string),
        }
        .unwrap_or_else(|| "plugin".into());

        let mut entry = Value::Null;
        if let Some(market) = read_marketplace(&root) {
            let plugins = market["plugins"].as_array().cloned().unwrap_or_default();
            // A repository that is its own one-plugin marketplace installs directly.
            match plugins.as_slice() {
                [only] if at_root(only) => entry = marked(only),
                _ => {
                    let catalog = self.save_marketplace(&root, &market, input.trim(), &fallback);
                    self.discard(&id);
                    return Ok(Inspection::Marketplace { catalog: catalog? });
                }
            }
        }
        if entry.is_null() {
            root = components::nested_plugin(&root).unwrap_or(root);
        }
        let manifest = components::read_manifest(&root, &entry);
        let name = safe_name(if manifest.name.is_empty() { &fallback } else { &manifest.name });
        if name.is_empty() {
            self.discard(&id);
            bail!("Couldn't work out a name for this plugin.");
        }
        let staged = Staged { root, name, source: input.trim().to_string(), marketplace: None, entry };
        Ok(Inspection::Plugin { preview: self.stage(&id, staged)? })
    }

    fn save_marketplace(&self, root: &Path, market: &Value, source: &str, fallback: &str) -> Result<Catalog> {
        let name = safe_name(market["name"].as_str().unwrap_or(fallback));
        if name.is_empty() {
            bail!("The marketplace has no usable name.");
        }
        let description = market["description"].as_str().or_else(|| market.pointer("/metadata/description").and_then(Value::as_str)).or_else(|| market.pointer("/interface/displayName").and_then(Value::as_str)).unwrap_or_default().to_string();
        let dir = self.base.join("marketplaces").join(&name);
        let _ = std::fs::remove_dir_all(&dir);
        fetch::copy_dir(root, &dir)?;
        self.change(|r| {
            r.marketplaces.retain(|m| m.name != name);
            r.marketplaces.push(Marketplace { name: name.clone(), description, source: source.to_string() });
            Ok(())
        })?;
        self.catalog(&name)
    }

    pub fn catalog(&self, name: &str) -> Result<Catalog> {
        let reg = self.registry();
        let m = reg.marketplaces.iter().find(|m| m.name == name).ok_or_else(|| anyhow!("No marketplace named {name}"))?;
        let market = read_marketplace(&self.base.join("marketplaces").join(&m.name)).ok_or_else(|| anyhow!("The marketplace's list is missing. Refresh it."))?;
        let entries = market["plugins"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let name = e["name"].as_str()?.to_string();
                if e.pointer("/policy/installation").and_then(Value::as_str) == Some("NOT_AVAILABLE") {
                    return None;
                }
                Some(Entry {
                    description: e["description"].as_str().unwrap_or_default().to_string(),
                    category: e["category"].as_str().unwrap_or_default().to_string(),
                    installed: reg.plugins.iter().any(|p| p.marketplace.as_deref() == Some(m.name.as_str()) && p.name == safe_name(&name)),
                    name,
                })
            })
            .collect();
        Ok(Catalog { name: m.name.clone(), description: m.description.clone(), source: m.source.clone(), entries })
    }

    pub fn marketplaces(&self) -> Vec<Catalog> {
        self.registry().marketplaces.iter().filter_map(|m| self.catalog(&m.name).ok()).collect()
    }

    pub fn remove_marketplace(&self, name: &str) -> Result<()> {
        self.change(|r| {
            let before = r.marketplaces.len();
            r.marketplaces.retain(|m| m.name != name);
            if r.marketplaces.len() == before {
                bail!("No marketplace named {name}");
            }
            Ok(())
        })?;
        let _ = std::fs::remove_dir_all(self.base.join("marketplaces").join(safe_name(name)));
        Ok(())
    }

    /// Stage one plugin of a saved marketplace.
    pub async fn inspect_entry(&self, http: &reqwest::Client, market_name: &str, plugin: &str) -> Result<Preview> {
        let reg = self.registry();
        let m = reg.marketplaces.iter().find(|m| m.name == market_name).ok_or_else(|| anyhow!("No marketplace named {market_name}"))?;
        let market_dir = self.base.join("marketplaces").join(&m.name);
        let market = read_marketplace(&market_dir).ok_or_else(|| anyhow!("The marketplace's list is missing. Refresh it."))?;
        let entry = market["plugins"].as_array().and_then(|a| a.iter().find(|e| e["name"].as_str() == Some(plugin))).cloned().ok_or_else(|| anyhow!("{plugin} is no longer in {market_name}."))?;

        let _ = std::fs::remove_dir_all(self.base.join("staging"));
        let id = uuid::Uuid::new_v4().to_string();
        let work = self.staging(&id)?;
        let root = match self.fetch_entry(http, &market_dir, &market, &entry, &work).await {
            Ok(r) => r,
            Err(e) => {
                self.discard(&id);
                return Err(e);
            }
        };
        let name = safe_name(plugin);
        let entry = if at_root(&entry) { marked(&entry) } else { entry };
        self.stage(&id, Staged { root, name, source: format!("market:{market_name}/{plugin}"), marketplace: Some(market_name.to_string()), entry })
    }

    async fn fetch_entry(&self, http: &reqwest::Client, market_dir: &Path, market: &Value, entry: &Value, work: &Path) -> Result<PathBuf> {
        let src = &entry["source"];
        let get = |k: &str| src.get(k).and_then(Value::as_str).map(str::to_string);
        let kind = get("source").unwrap_or_default();
        let local = match src {
            Value::String(s) => Some(s.clone()),
            _ if kind == "local" => get("path"),
            _ => None,
        };
        if let Some(rel) = local {
            let base = market.pointer("/metadata/pluginRoot").and_then(Value::as_str).filter(|_| !rel.starts_with("./")).unwrap_or(".");
            let dir = fetch::inside(&fetch::inside(market_dir, base)?, &rel)?;
            if !dir.is_dir() {
                bail!("The marketplace points at {rel}, which isn't in it.");
            }
            let out = work.join("files");
            fetch::copy_dir(&dir, &out)?;
            return Ok(out);
        }
        let reference = get("sha").or_else(|| get("ref"));
        let path = get("path").filter(|p| !p.is_empty() && p != ".").map(|p| p.trim_start_matches("./").to_string());
        let source = match kind.as_str() {
            "github" => Source::GitHub { repo: get("repo").ok_or_else(|| anyhow!("The entry names no repository."))?, reference, path },
            "url" | "git-subdir" | "git" => {
                let url = get("url").ok_or_else(|| anyhow!("The entry has no address."))?;
                // GitHub addresses download without git installed.
                match fetch::parse(&url)? {
                    Source::GitHub { repo, reference: r, path: p } => Source::GitHub { repo, reference: reference.or(r), path: path.or(p) },
                    Source::Git { url, .. } => Source::Git { url, reference, path },
                    other => other,
                }
            }
            "npm" => Source::Npm { package: get("package").ok_or_else(|| anyhow!("The entry names no package."))?, version: get("version") },
            "archive" => Source::Archive(get("url").ok_or_else(|| anyhow!("The entry has no address."))?),
            // Running a marketplace's own command to get files isn't safe.
            other => bail!("This plugin is installed by a \"{other}\" step that Casylum doesn't run."),
        };
        if matches!(source, Source::Local(_)) {
            bail!("A marketplace entry may not point at files on this computer.");
        }
        fetch::fetch(http, &source, work).await
    }

    /// Move a staged plugin into place. Returns its name.
    pub fn install(&self, id: &str, config: BTreeMap<String, String>) -> Result<String> {
        let dir = self.staging(id)?;
        let staged: Staged = serde_json::from_slice(&std::fs::read(dir.join("staged.json")).map_err(|_| anyhow!("That install is no longer waiting. Start again."))?)?;
        let preview = self.preview(id, &staged)?;
        for f in &preview.fields {
            if f.required && f.default.is_empty() && config.get(&f.key).is_none_or(|v| v.trim().is_empty()) {
                bail!("{} is required.", f.title);
            }
        }
        let target = self.plugin_dir(&staged.name);
        std::fs::create_dir_all(target.parent().expect("has a parent"))?;
        // Keep the old copy until the new one is in place.
        let old = self.base.join("staging").join(format!("old-{id}"));
        if target.exists() {
            std::fs::rename(&target, &old)?;
        }
        if let Err(e) = std::fs::rename(&staged.root, &target) {
            let _ = std::fs::rename(&old, &target);
            return Err(e.into());
        }
        self.change(|r| {
            let previous = r.plugins.iter().position(|p| p.name == staged.name).map(|i| r.plugins.remove(i));
            r.plugins.push(Installed {
                name: staged.name.clone(),
                display_name: preview.display_name.clone(),
                version: preview.version.clone(),
                description: preview.description.clone(),
                format: preview.format.clone(),
                source: staged.source.clone(),
                marketplace: staged.marketplace.clone(),
                enabled: previous.as_ref().is_none_or(|p| p.enabled),
                entry: staged.entry.clone(),
                config,
                disabled_servers: previous.map(|p| p.disabled_servers).unwrap_or_default(),
            });
            r.plugins.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(())
        })?;
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(old);
        Ok(staged.name)
    }

    fn record(&self, name: &str, f: impl FnOnce(&mut Installed)) -> Result<()> {
        self.change(|r| {
            let p = r.plugins.iter_mut().find(|p| p.name == name).ok_or_else(|| anyhow!("No plugin named {name}"))?;
            f(p);
            Ok(())
        })
    }

    pub fn set_enabled(&self, name: &str, enabled: bool) -> Result<()> {
        self.record(name, |p| p.enabled = enabled)
    }

    pub fn set_config(&self, name: &str, config: BTreeMap<String, String>) -> Result<()> {
        self.record(name, |p| p.config = config)
    }

    pub fn set_server_enabled(&self, name: &str, server: &str, enabled: bool) -> Result<()> {
        self.record(name, |p| {
            p.disabled_servers.retain(|s| s != server);
            if !enabled {
                p.disabled_servers.push(server.to_string());
            }
        })
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.change(|r| {
            let before = r.plugins.len();
            r.plugins.retain(|p| p.name != name);
            if r.plugins.len() == before {
                bail!("No plugin named {name}");
            }
            Ok(())
        })?;
        let safe = safe_name(name);
        let _ = std::fs::remove_dir_all(self.plugin_dir(&safe));
        let _ = std::fs::remove_dir_all(self.data_dir(&safe));
        Ok(())
    }

    /// Where an installed plugin came from, to fetch it again. For a
    /// marketplace plugin the catalog is refreshed first.
    pub async fn inspect_update(&self, http: &reqwest::Client, name: &str) -> Result<Inspection> {
        let p = self.registry().plugins.into_iter().find(|p| p.name == name).ok_or_else(|| anyhow!("No plugin named {name}"))?;
        if let Some((market, plugin)) = p.source.strip_prefix("market:").and_then(|s| s.split_once('/')) {
            self.refresh_marketplace(http, market).await?;
            return Ok(Inspection::Plugin { preview: self.inspect_entry(http, market, plugin).await? });
        }
        self.inspect(http, &p.source).await
    }

    pub async fn refresh_marketplace(&self, http: &reqwest::Client, name: &str) -> Result<Catalog> {
        let source = self.registry().marketplaces.into_iter().find(|m| m.name == name).ok_or_else(|| anyhow!("The marketplace {name} was removed. Add it again to update."))?.source;
        match self.inspect(http, &source).await? {
            Inspection::Marketplace { catalog } => Ok(catalog),
            Inspection::Plugin { preview } => {
                self.discard(&preview.staging_id);
                bail!("{source} is no longer a marketplace.")
            }
        }
    }

    // ---------- what enabled plugins add ----------

    pub fn skills(&self) -> Vec<crate::skills::Skill> {
        let mut out = vec![];
        for p in self.loaded() {
            for dir in &p.parts.skills {
                if let Some(mut s) = crate::skills::read_skill(dir, "plugin", &p.record.name) {
                    s.name = format!("{}:{}", p.record.name, s.name);
                    out.push(s);
                }
            }
        }
        out
    }

    /// Fill a plugin's variables into its skill, command or agent text.
    pub fn expand_content(&self, skill: &crate::skills::Skill, body: &str) -> String {
        let plugin = if skill.scope == "plugin" { self.loaded().into_iter().find(|p| p.record.name == skill.source) } else { None };
        match plugin {
            Some(p) => p.expand(body, false),
            None => body.replace("${CLAUDE_SKILL_DIR}", &skill.dir),
        }
    }

    /// MCP servers of enabled plugins: (server name, config, plugin, key).
    pub fn servers(&self) -> Vec<PluginServer> {
        let mut out = vec![];
        for p in self.loaded() {
            for (key, raw) in &p.parts.servers {
                let name = if *key == p.record.name { key.clone() } else { format!("{}:{key}", p.record.name) };
                let mut config = p.server_config(raw);
                if p.record.disabled_servers.contains(key) {
                    config["disabled"] = json!(true);
                }
                out.push(PluginServer { name, config, plugin: p.record.name.clone() });
            }
        }
        out
    }

    /// Folders the agent may read besides the project: the files of its skills
    /// and plugins.
    pub fn read_roots(&self) -> Vec<PathBuf> {
        vec![self.base.join("plugins"), self.base.join("data")]
    }
}

pub struct PluginServer {
    pub name: String,
    pub config: Value,
    pub plugin: String,
}

impl Loaded {
    fn values(&self) -> impl Iterator<Item = (&ConfigField, String)> {
        self.parts.fields.iter().map(|f| {
            let v = self.record.config.get(&f.key).filter(|v| !v.is_empty()).cloned().unwrap_or_else(|| f.default.clone());
            (f, v)
        })
    }

    /// Environment variables its servers and hooks get.
    pub fn env(&self) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        let root = self.root.to_string_lossy().to_string();
        let data = self.data.to_string_lossy().to_string();
        for k in ["CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT", "CURSOR_PLUGIN_ROOT"] {
            env.insert(k.into(), root.clone());
        }
        for k in ["CLAUDE_PLUGIN_DATA", "PLUGIN_DATA"] {
            env.insert(k.into(), data.clone());
        }
        for (f, v) in self.values() {
            if v.is_empty() {
                continue;
            }
            if let Some(name) = &f.env {
                env.insert(name.clone(), v.clone());
            }
            env.insert(format!("CLAUDE_PLUGIN_OPTION_{}", f.key.to_uppercase()), v);
        }
        env
    }

    /// Replace `${…}` variables. Sensitive values stay out of text the model reads.
    pub fn expand(&self, text: &str, secrets: bool) -> String {
        if !text.contains("${") {
            return text.to_string();
        }
        let root = self.root.to_string_lossy().to_string();
        let data = self.data.to_string_lossy().to_string();
        let home = dirs::home_dir().unwrap_or_default();
        let folder = |d: Option<PathBuf>| d.unwrap_or_else(|| home.clone()).to_string_lossy().to_string();
        let mut out = text.to_string();
        for (name, value) in [
            ("CLAUDE_PLUGIN_ROOT", root.clone()),
            ("PLUGIN_ROOT", root.clone()),
            ("CURSOR_PLUGIN_ROOT", root.clone()),
            ("CLAUDE_SKILL_DIR", root.clone()),
            ("extensionPath", root.clone()),
            ("__dirname", root),
            ("CLAUDE_PLUGIN_DATA", data.clone()),
            ("PLUGIN_DATA", data),
            ("HOME", folder(dirs::home_dir())),
            ("DESKTOP", folder(dirs::desktop_dir())),
            ("DOCUMENTS", folder(dirs::document_dir())),
            ("DOWNLOADS", folder(dirs::download_dir())),
            ("/", std::path::MAIN_SEPARATOR.to_string()),
            ("pathSeparator", std::path::MAIN_SEPARATOR.to_string()),
        ] {
            out = out.replace(&format!("${{{name}}}"), &value);
        }
        for (f, v) in self.values() {
            let v = if f.sensitive && !secrets { "[hidden]".to_string() } else { v };
            out = out.replace(&format!("${{user_config.{}}}", f.key), &v);
            if f.env.as_deref() == Some(f.key.as_str()) && !v.is_empty() {
                out = out.replace(&format!("${{{}}}", f.key), &v).replace(&format!("${{env:{}}}", f.key), &v);
            }
        }
        out
    }

    fn expand_value(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.expand(s, true)),
            Value::Array(a) => {
                let mut out = vec![];
                for item in a {
                    let new = self.expand_value(item);
                    // A list setting (several folders) becomes several arguments.
                    match (item.as_str(), new.as_str()) {
                        (Some(raw), Some(s)) if raw.starts_with("${user_config.") && s.contains('\n') => out.extend(s.lines().filter(|l| !l.trim().is_empty()).map(|l| json!(l.trim()))),
                        _ => out.push(new),
                    }
                }
                Value::Array(out)
            }
            Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), self.expand_value(v))).collect()),
            other => other.clone(),
        }
    }

    pub fn server_config(&self, raw: &Value) -> Value {
        let mut cfg = self.expand_value(raw);
        if cfg.get("command").is_some() {
            let mut env: Map<String, Value> = self.env().into_iter().map(|(k, v)| (k, Value::String(v))).collect();
            // What the plugin set wins over the defaults above.
            if let Some(own) = cfg.get("env").and_then(Value::as_object) {
                env.extend(own.clone());
            }
            cfg["env"] = Value::Object(env);
            // Paths given relative to the plugin start there.
            let rel = |s: &str| s.starts_with("./").then(|| self.root.join(&s[2..]).to_string_lossy().to_string());
            if let Some(c) = cfg["command"].as_str().and_then(rel) {
                cfg["command"] = json!(c);
            }
            let cwd = match cfg["cwd"].as_str() {
                Some(c) if Path::new(c).is_absolute() => c.to_string(),
                Some(c) => self.root.join(c.trim_start_matches("./")).to_string_lossy().to_string(),
                None => self.root.to_string_lossy().to_string(),
            };
            cfg["cwd"] = json!(cwd);
        }
        cfg
    }
}

fn read_marketplace(root: &Path) -> Option<Value> {
    MARKETPLACE_FILES.iter().find_map(|f| {
        let v: Value = serde_json::from_str(std::fs::read_to_string(root.join(f)).ok()?.trim_start_matches('\u{feff}')).ok()?;
        v["plugins"].is_array().then_some(v)
    })
}

/// The entry's plugin is the marketplace repository itself.
fn at_root(entry: &Value) -> bool {
    let src = &entry["source"];
    let path = src.as_str().or_else(|| if src["source"] == "local" { src["path"].as_str() } else { None });
    matches!(path, Some("." | "./" | ""))
}

fn marked(entry: &Value) -> Value {
    let mut e = entry.clone();
    e["_atRoot"] = json!(true);
    e
}

#[cfg(test)]
mod tests;
