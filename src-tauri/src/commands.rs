//! Slash commands: `/name args` in the message box. They come from command
//! files (Casylum, Claude Code, Codex, Gemini), installed plugins, skills and
//! MCP server prompts.

use crate::plugins::{components, Store};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Command {
    pub name: String,
    pub description: String,
    pub hint: String,
    /// "command" | "skill" | "prompt"
    pub kind: String,
    /// "project", "global", a plugin's name or an MCP server's.
    pub source: String,
    #[serde(skip)]
    pub body: Body,
}

#[derive(Debug, Clone, Default)]
pub enum Body {
    #[default]
    None,
    Text(String),
    Skill(crate::skills::Skill),
}

fn folders(base: &Path) -> [PathBuf; 5] {
    [
        base.join(".casylum/commands"),
        base.join(".claude/commands"),
        base.join(".cursor/commands"),
        base.join(".gemini/commands"),
        base.join(".codex/prompts"),
    ]
}

/// Everything the user can type after "/". The first of a name wins.
pub fn list(project: Option<&str>, disabled_skills: &[String]) -> Vec<Command> {
    let mut out: Vec<Command> = vec![];
    let mut roots = vec![];
    if let Some(p) = project.filter(|p| !p.is_empty()) {
        roots.push(("project", PathBuf::from(p)));
    }
    if let Some(h) = dirs::home_dir() {
        if roots.first().is_none_or(|(_, r)| *r != h) {
            roots.push(("global", h));
        }
    }
    for (scope, base) in roots {
        for dir in folders(&base) {
            for (name, path) in components::named_files(&dir, &["md", "toml"]) {
                if let Some(c) = components::read_command(&name, &path) {
                    out.push(Command { name: c.name, description: c.description, hint: c.hint, kind: "command".into(), source: scope.into(), body: Body::Text(c.body) });
                }
            }
        }
    }
    for p in Store::default().loaded() {
        for c in &p.parts.commands {
            out.push(Command {
                name: format!("{}:{}", p.record.name, c.name),
                description: c.description.clone(),
                hint: c.hint.clone(),
                kind: "command".into(),
                source: p.record.name.clone(),
                body: Body::Text(p.expand(&c.body, false)),
            });
        }
    }
    for s in crate::skills::list(project, disabled_skills).into_iter().filter(|s| s.enabled && s.user_invocable) {
        let source = if s.scope == "plugin" { s.source.clone() } else { s.scope.clone() };
        out.push(Command { name: s.name.clone(), description: s.description.clone(), hint: String::new(), kind: "skill".into(), source, body: Body::Skill(s) });
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| seen.insert(c.name.clone()));
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// `/name the rest` → ("name", "the rest").
pub fn invocation(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let (name, args) = rest.split_at(end);
    // A path like /usr/bin or a comment like // is not a command.
    let ok = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "-_:.".contains(c));
    ok.then(|| (name, args.trim()))
}

/// Match a typed name: exactly, or by the part after "plugin:" when only one
/// command ends that way.
pub fn find<'a>(commands: &'a [Command], name: &str) -> Option<&'a Command> {
    if let Some(c) = commands.iter().find(|c| c.name == name) {
        return Some(c);
    }
    let mut ends = commands.iter().filter(|c| c.name.split_once(':').is_some_and(|(_, n)| n == name));
    match (ends.next(), ends.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// Split arguments on spaces, keeping "quoted parts" together.
pub fn split_args(args: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote = None;
    let mut started = false;
    for c in args.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            None => cur.push(c),
        }
    }
    if started || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Put the arguments where the command asks for them.
pub fn render(body: &str, args: &str) -> String {
    let parts = split_args(args);
    let re = regex::Regex::new(r"\$ARGUMENTS\[(\d+)\]|\$ARGUMENTS|\{\{args\}\}|\$(\d)").expect("valid");
    let mut used = false;
    let out = re
        .replace_all(body, |m: &regex::Captures| {
            used = true;
            if let Some(i) = m.get(1) {
                // $ARGUMENTS[0] counts from zero.
                i.as_str().parse::<usize>().ok().and_then(|i| parts.get(i).cloned()).unwrap_or_default()
            } else if let Some(i) = m.get(2) {
                // $1 counts from one.
                i.as_str().parse::<usize>().ok().and_then(|i| i.checked_sub(1)).and_then(|i| parts.get(i).cloned()).unwrap_or_default()
            } else {
                args.to_string()
            }
        })
        .to_string();
    if !used && !args.is_empty() {
        return format!("{out}\n\nArguments: {args}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_invocations_and_fills_arguments() {
        assert_eq!(invocation("/deploy prod now"), Some(("deploy", "prod now")));
        assert_eq!(invocation("/git:commit"), Some(("git:commit", "")));
        assert_eq!(invocation("/usr/bin/env"), None);
        assert_eq!(invocation("// note"), None);
        assert_eq!(invocation("hello /x"), None);
        assert_eq!(render("Ship $1 to $2 ($ARGUMENTS)", "app \"eu west\""), "Ship app to eu west (app \"eu west\")");
        assert_eq!(render("A {{args}} B $ARGUMENTS[0]", "x y"), "A x y B x");
        assert_eq!(render("Do it", "fast"), "Do it\n\nArguments: fast");
        assert_eq!(render("Costs $5.", ""), "Costs .");
    }
}
