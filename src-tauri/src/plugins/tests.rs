use super::*;

fn tmp() -> PathBuf {
    let p = std::env::temp_dir().join(format!("casylum-plug-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn store() -> (Store, PathBuf) {
    let t = tmp();
    (Store { base: t.join("store") }, t)
}

async fn preview(store: &Store, path: &Path) -> Preview {
    match store.inspect(&crate::net::client(), &path.to_string_lossy()).await.unwrap() {
        Inspection::Plugin { preview } => preview,
        other => panic!("expected a plugin, got {other:?}"),
    }
}

fn claude_plugin(dir: &Path) {
    write(dir, ".claude-plugin/plugin.json", r#"{"name":"Deploy Tools","version":"1.2.0","description":"Ship it",
        "userConfig":{"token":{"type":"string","title":"API token","sensitive":true,"required":true}},
        "mcpServers":{"api":{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/server.js"],"env":{"T":"${user_config.token}","U":"${ACME_URL}"}}},
        "lspServers":{}}"#);
    write(dir, "skills/deploy/SKILL.md", "---\nname: deploy\ndescription: Deploy safely\n---\nRun ${CLAUDE_PLUGIN_ROOT}/x with ${user_config.token}");
    write(dir, "commands/status.md", "---\ndescription: Show status\nargument-hint: [env]\n---\nStatus of $1");
    write(dir, "commands/git/sync.md", "Sync the branch");
    write(dir, "agents/reviewer.md", "---\nname: reviewer\ndescription: Reviews code\ntools: Read, Grep\n---\nYou review.");
    write(dir, "hooks/hooks.json", r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"${CLAUDE_PLUGIN_ROOT}/check.sh"},{"type":"prompt","prompt":"x"}]}]}}"#);
}

#[tokio::test]
async fn installs_a_claude_plugin_with_everything_in_it() {
    let (store, t) = store();
    let src = t.join("src");
    claude_plugin(&src);
    let p = preview(&store, &src).await;
    assert_eq!((p.name.as_str(), p.version.as_str(), p.format.as_str()), ("deploy-tools", "1.2.0", "claude"));
    assert_eq!(p.contents.skills[0].name, "deploy");
    assert_eq!(p.contents.commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["git:sync", "status"]);
    assert_eq!(p.contents.agents[0].name, "reviewer");
    assert_eq!(p.contents.hooks.len(), 1);
    assert_eq!(p.contents.servers[0].name, "api");
    assert!(p.contents.unsupported.iter().any(|u| u == "prompt hooks"));
    assert!(p.contents.unsupported.iter().any(|u| u == "language servers"));
    assert_eq!(p.fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(), ["token", "ACME_URL"]);

    assert!(store.install(&p.staging_id, BTreeMap::new()).unwrap_err().to_string().contains("required"));
    let config: BTreeMap<String, String> = [("token".to_string(), "s3cret".to_string()), ("ACME_URL".to_string(), "https://a".to_string())].into();
    let name = store.install(&p.staging_id, config).unwrap();

    let server = &store.servers()[0];
    assert_eq!(server.name, "deploy-tools:api");
    let root = store.base.join("plugins").join(&name);
    assert_eq!(server.config["args"][0], format!("{}/server.js", root.display()));
    assert_eq!(server.config["env"]["T"], "s3cret");
    assert_eq!(server.config["env"]["U"], "https://a");
    assert_eq!(server.config["env"]["CLAUDE_PLUGIN_ROOT"], root.to_string_lossy().as_ref());
    crate::mcp::config::parse_server(&server.name, &server.config).unwrap();

    let skill = &store.skills()[0];
    assert_eq!(skill.name, "deploy-tools:deploy");
    assert!(!skill.editable);
    let body = store.expand_content(skill, "Run ${CLAUDE_PLUGIN_ROOT}/x with ${user_config.token}");
    assert_eq!(body, format!("Run {}/x with [hidden]", root.display()));

    // Switched off, it adds nothing; updating keeps the switch and the values.
    store.set_server_enabled(&name, "api", false).unwrap();
    assert_eq!(store.servers()[0].config["disabled"], true);
    store.set_enabled(&name, false).unwrap();
    assert!(store.servers().is_empty() && store.skills().is_empty());
    let again = preview(&store, &src).await;
    assert_eq!(again.replaces.as_deref(), Some("1.2.0"));
    assert_eq!(again.config["token"], "s3cret");
    store.install(&again.staging_id, again.config.clone()).unwrap();
    assert!(!store.list()[0].record.enabled);
    store.remove(&name).unwrap();
    assert!(store.list().is_empty() && !root.exists());
    let _ = std::fs::remove_dir_all(t);
}

#[tokio::test]
async fn reads_marketplaces_and_their_entries() {
    let (store, t) = store();
    let src = t.join("market");
    write(&src, ".claude-plugin/marketplace.json", r#"{"name":"team","owner":{"name":"x"},"metadata":{"pluginRoot":"./plugins"},"plugins":[
        {"name":"a","source":"./plugins/a","description":"First"},
        {"name":"docs","source":"./","strict":false,"skills":["./skills/pdf"]},
        {"name":"odd","source":{"source":"command","command":"x"}},
        {"name":"escape","source":"../.."}]}"#);
    write(&src, "plugins/a/commands/hi.md", "Say hi");
    write(&src, "skills/pdf/SKILL.md", "---\nname: pdf\ndescription: PDFs\n---\nx");
    write(&src, "skills/xlsx/SKILL.md", "---\nname: xlsx\ndescription: Sheets\n---\nx");
    let http = crate::net::client();
    let Inspection::Marketplace { catalog } = store.inspect(&http, &src.to_string_lossy()).await.unwrap() else { panic!() };
    assert_eq!(catalog.name, "team");
    assert_eq!(catalog.entries.len(), 4);

    let a = store.inspect_entry(&http, "team", "a").await.unwrap();
    assert_eq!(a.contents.commands[0].name, "hi");
    store.install(&a.staging_id, BTreeMap::new()).unwrap();
    assert!(store.catalog("team").unwrap().entries[0].installed);

    // An entry at the repository root that lists skills gets only those.
    let docs = store.inspect_entry(&http, "team", "docs").await.unwrap();
    assert_eq!(docs.contents.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["pdf"]);
    store.install(&docs.staging_id, BTreeMap::new()).unwrap();
    assert_eq!(store.skills().len(), 1);

    assert!(store.inspect_entry(&http, "team", "odd").await.is_err());
    assert!(store.inspect_entry(&http, "team", "escape").await.is_err());
    store.remove_marketplace("team").unwrap();
    assert!(store.marketplaces().is_empty());
    let _ = std::fs::remove_dir_all(t);
}

#[tokio::test]
async fn reads_gemini_codex_cursor_bundles_and_loose_skills() {
    let (store, t) = store();

    let g = t.join("gem");
    write(&g, "gemini-extension.json", r#"{"name":"gem","version":"1","mcpServers":{"s":{"command":"node","args":["${extensionPath}${/}s.js"]},"r":{"httpUrl":"https://x.dev/mcp"}},"settings":[{"name":"Key","envVar":"GEM_KEY","sensitive":true}]}"#);
    write(&g, "GEMINI.md", "Always be kind.");
    write(&g, "commands/git/commit.toml", "description = \"Commit\"\nprompt = \"Commit: {{args}}\"");
    write(&g, "hooks/hooks.json", r#"{"hooks":{"BeforeTool":[{"matcher":"run_command","hooks":[{"type":"command","command":"x","timeout":5000}]}]}}"#);
    let p = preview(&store, &g).await;
    assert_eq!(p.format, "gemini");
    assert_eq!(p.contents.commands[0].name, "git:commit");
    assert_eq!(p.contents.context, ["GEMINI.md"]);
    assert_eq!(p.contents.hooks[0].event, "PreToolUse");
    assert_eq!(p.contents.hooks[0].timeout_secs, 5);
    assert_eq!(p.fields[0].title, "Key");

    let c = t.join("codex");
    write(&c, ".codex-plugin/plugin.json", r#"{"name":"cx","interface":{"displayName":"Codex thing"},"mcpServers":"./.mcp.json"}"#);
    write(&c, ".mcp.json", r#"{"linear":{"type":"http","url":"https://mcp.linear.app/mcp"}}"#);
    let p = preview(&store, &c).await;
    assert_eq!((p.display_name.as_str(), p.contents.servers.len()), ("Codex thing", 1));

    let u = t.join("cursor");
    write(&u, ".cursor-plugin/plugin.json", r#"{"name":"cur"}"#);
    write(&u, "rules/style.mdc", "---\nalwaysApply: true\n---\nUse tabs.");
    write(&u, "hooks/hooks.json", r#"{"version":1,"hooks":{"afterFileEdit":[{"command":"./fmt.sh"}]}}"#);
    let p = preview(&store, &u).await;
    assert_eq!(p.contents.context, ["style"]);
    assert_eq!((p.contents.hooks[0].event.as_str(), p.contents.hooks[0].matcher.as_str()), ("PostToolUse", "Edit|Write"));

    // A desktop extension, packed as .mcpb.
    let zp = t.join("files.mcpb");
    {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("manifest.json", o).unwrap();
        z.write_all(br#"{"manifest_version":"0.3","name":"files","version":"1.0.0","server":{"type":"node","entry_point":"i.js","mcp_config":{"command":"node","args":["${__dirname}/i.js","${user_config.dirs}"]}},"user_config":{"dirs":{"type":"directory","title":"Folders","multiple":true,"required":true}}}"#).unwrap();
        z.start_file("i.js", o).unwrap();
        z.finish().unwrap();
    }
    let p = preview(&store, &zp).await;
    assert_eq!(p.format, "mcpb");
    store.install(&p.staging_id, [("dirs".to_string(), "/a\n/b".to_string())].into()).unwrap();
    let server = store.servers().into_iter().find(|s| s.name == "files").unwrap();
    assert_eq!(server.config["args"].as_array().unwrap().len(), 3);

    // Just a pile of skills, no manifest.
    let l = t.join("loose");
    write(&l, "writing/blog/SKILL.md", "---\ndescription: Blog posts\n---\nx");
    write(&l, "notes/SKILL.md", "Take notes");
    let p = preview(&store, &l).await;
    assert_eq!(p.format, "skills");
    assert_eq!(p.contents.skills.len(), 2);

    let empty = t.join("empty");
    write(&empty, "README.md", "nothing");
    assert!(store.inspect(&crate::net::client(), &empty.to_string_lossy()).await.is_err());
    let _ = std::fs::remove_dir_all(t);
}

/// Real repositories, over the network: `cargo test -- --ignored live_`.
#[tokio::test]
#[ignore]
async fn live_marketplaces_install() {
    let (store, t) = store();
    let http = crate::net::client();
    for (source, want) in [("anthropics/skills", "document-skills"), ("anthropics/claude-plugins-official", "github"), ("openai/plugins", "linear"), ("anthropics/claude-code", "code-review"), ("obra/superpowers-marketplace", "superpowers")] {
        let catalog = match store.inspect(&http, source).await {
            Ok(Inspection::Marketplace { catalog }) => catalog,
            other => panic!("{source}: {other:?}"),
        };
        println!("{source}: {} with {} plugins", catalog.name, catalog.entries.len());
        match store.inspect_entry(&http, &catalog.name, want).await {
            Ok(p) => {
                let c = &p.contents;
                println!("  {want}: {} skills, {} commands, {} agents, {:?} servers, {} hooks, fields {:?}, unsupported {:?}", c.skills.len(), c.commands.len(), c.agents.len(), c.servers.iter().map(|s| &s.target).collect::<Vec<_>>(), c.hooks.len(), p.fields.iter().map(|f| &f.key).collect::<Vec<_>>(), c.unsupported);
            }
            Err(e) => println!("  {want}: {e}"),
        }
    }
    let _ = std::fs::remove_dir_all(t);
}

#[tokio::test]
async fn finds_the_plugin_inside_a_package_and_runs_its_instruction_hook() {
    let (store, t) = store();
    let src = t.join("pack");
    let skill = "---\nname: max\ndescription: Work to a high standard\n---\n# Standard";
    write(&src, "skill/max/SKILL.md", skill);
    write(&src, "system-prompt.txt", "x");
    write(&src, "plugin/max/.claude-plugin/plugin.json", r#"{"name":"max-work","version":"1.0.0"}"#);
    write(&src, "plugin/max/skills/max/SKILL.md", skill);
    write(&src, "plugin/max/hooks/hooks.json", r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo 'Apply this:' && cat \"${CLAUDE_PLUGIN_ROOT}/skills/max/SKILL.md\""}]}]}}"#);

    let p = preview(&store, &src).await;
    assert_eq!((p.name.as_str(), p.format.as_str(), p.contents.skills.len(), p.contents.hooks.len()), ("max-work", "claude", 1, 1));
    store.install(&p.staging_id, BTreeMap::new()).unwrap();

    let loaded = &store.loaded()[0];
    let hook = crate::hooks::Hook {
        plugin: "max-work".into(),
        event: "SessionStart".into(),
        matcher: String::new(),
        command: loaded.expand(&loaded.parts.hooks[0].command, false),
        timeout: std::time::Duration::from_secs(10),
        env: loaded.env(),
    };
    let out = crate::hooks::run(&[hook], "SessionStart", None, serde_json::json!({}), None, "s").await;
    assert_eq!((out.errors.len(), out.context.len()), (0, 1), "{out:?}");
    assert!(out.context[0].starts_with("Apply this:\n") && out.context[0].ends_with("# Standard"));
}
