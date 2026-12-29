//! Agent definitions: Markdown files with a name, a description and a system
//! prompt, from the project, the home folder (Casylum's and Claude Code's) and
//! installed plugins. The main agent hands tasks to them with `run_agent`.

use crate::plugins::{components, Store};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Agent {
    pub name: String,
    pub description: String,
    pub prompt: String,
    pub tools: Option<Vec<String>>,
}

pub fn list(project: Option<&str>) -> Vec<Agent> {
    let mut out: Vec<Agent> = vec![];
    let bases: Vec<PathBuf> = project.filter(|p| !p.is_empty()).map(PathBuf::from).into_iter().chain(dirs::home_dir()).collect();
    for base in bases {
        for dir in [".casylum/agents", ".claude/agents"] {
            for (_, path) in components::named_files(&base.join(dir), &["md"]) {
                if let Some(a) = components::read_agent(&path) {
                    out.push(Agent { name: a.name, description: a.description, prompt: a.prompt, tools: a.tools });
                }
            }
        }
    }
    for p in Store::default().loaded() {
        for a in &p.parts.agents {
            out.push(Agent { name: format!("{}:{}", p.record.name, a.name), description: a.description.clone(), prompt: p.expand(&a.prompt, false), tools: a.tools.clone() });
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|a| seen.insert(a.name.clone()));
    out
}

/// Claude Code's tool names for Casylum's tools. Agent files and hook matchers
/// are written with them.
pub fn claude_name(tool: &str) -> &str {
    match tool {
        "read_file" => "Read",
        "write_file" => "Write",
        "edit_file" => "Edit",
        "list_dir" => "LS",
        "search" => "Grep",
        "run_command" => "Bash",
        "use_skill" => "Skill",
        "update_plan" => "TodoWrite",
        "run_agent" => "Task",
        other => other,
    }
}

impl Agent {
    /// Whether this agent's `tools` line lets it use `tool`.
    pub fn allows(&self, tool: &str) -> bool {
        let Some(list) = &self.tools else { return true };
        // Loading a skill changes nothing, and a plan is only for show.
        if matches!(tool, "use_skill" | "update_plan") {
            return true;
        }
        list.iter().any(|t| {
            // "Bash(git:*)" limits arguments; the tool itself is what counts.
            let t = t.split('(').next().unwrap_or(t).trim();
            let alias = match t {
                "Glob" => "list_dir",
                "MultiEdit" => "edit_file",
                "Shell" | "run_shell_command" => "run_command",
                "read_many_files" => "read_file",
                "grep_search" | "search_file_content" => "search",
                "replace" => "edit_file",
                "list_directory" => "list_dir",
                other => other,
            };
            alias.eq_ignore_ascii_case(tool)
                || alias.eq_ignore_ascii_case(claude_name(tool))
                // "mcp__server" or "mcp__server__*" allows the whole server.
                || (tool.starts_with("mcp__") && tool.starts_with(t.trim_end_matches('*').trim_end_matches('_')) && t.starts_with("mcp__"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_tool_names() {
        let a = Agent { name: "r".into(), description: String::new(), prompt: String::new(), tools: Some(vec!["Read".into(), "Grep".into(), "Bash(git:*)".into(), "mcp__gh".into()]) };
        assert!(a.allows("read_file") && a.allows("search") && a.allows("run_command") && a.allows("mcp__gh__list"));
        assert!(!a.allows("write_file") && !a.allows("mcp__other__x"));
        assert!(Agent { tools: None, ..a }.allows("write_file"));
    }
}
