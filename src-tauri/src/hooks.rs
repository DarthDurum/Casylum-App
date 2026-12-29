//! Lifecycle hooks from installed plugins: a shell command that gets the event
//! as JSON on stdin and may add context or block the step, the way Claude
//! Code's hooks do.

use crate::plugins::Store;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

#[derive(Debug, Clone)]
pub struct Hook {
    pub plugin: String,
    pub event: String,
    pub matcher: String,
    pub command: String,
    pub timeout: Duration,
    pub env: BTreeMap<String, String>,
}

pub fn load() -> Vec<Hook> {
    Store::default()
        .loaded()
        .iter()
        .flat_map(|p| {
            p.parts.hooks.iter().map(|h| Hook {
                plugin: p.record.name.clone(),
                event: h.event.clone(),
                matcher: h.matcher.clone(),
                // Secrets reach hooks through the environment, not the command line.
                command: p.expand(&h.command, false),
                timeout: Duration::from_secs(h.timeout_secs),
                env: p.env(),
            })
        })
        .collect()
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Why the step must not happen (or, for Stop, why to keep going).
    pub block: Option<String>,
    /// Text for the model.
    pub context: Vec<String>,
    /// Hooks that failed, for the user to know about.
    pub errors: Vec<String>,
}

/// Matchers are regexes over the whole tool name, as written for Claude Code
/// or with Casylum's own names.
fn matches(matcher: &str, tool: Option<&str>) -> bool {
    let Some(tool) = tool else { return true };
    if matcher.is_empty() || matcher == "*" {
        return true;
    }
    match regex::Regex::new(&format!("^(?:{matcher})$")) {
        Ok(re) => re.is_match(tool) || re.is_match(crate::subagents::claude_name(tool)),
        Err(_) => matcher == tool,
    }
}

/// Git Bash runs the shell scripts plugins ship; plain cmd can't.
#[cfg(windows)]
fn git_bash() -> Option<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .flat_map(|d| [d.join("Git/bin/bash.exe"), d.join("Programs/Git/bin/bash.exe")])
        .find(|p| p.is_file())
}

fn shell(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut c = match git_bash() {
            Some(bash) => {
                let mut c = tokio::process::Command::new(bash);
                c.arg("-c").arg(command);
                c
            }
            None => {
                let mut c = tokio::process::Command::new("cmd");
                c.raw_arg(format!("/S /C \"{command}\""));
                c
            }
        };
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = tokio::process::Command::new("/bin/sh");
        c.arg("-c").arg(command);
        c
    }
}

/// `echo` and `cat` joined by `&&` is how plugins hand the model their
/// instructions. Windows has no `cat` without Git Bash, so such a command is run
/// here, the same on every system. `None`: it does more than that.
fn plain(command: &str) -> Option<Vec<Vec<String>>> {
    let mut steps = vec![vec![]];
    let mut word: Option<String> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        q if q == c => break,
                        '$' | '`' if c == '"' => return None,
                        q => w.push(q),
                    }
                }
            }
            ' ' | '\t' => steps.last_mut()?.extend(word.take()),
            '&' if chars.next_if_eq(&'&').is_some() => {
                steps.last_mut()?.extend(word.take());
                steps.push(vec![]);
            }
            '&' | '|' | ';' | '<' | '>' | '(' | ')' | '$' | '`' | '*' | '?' | '~' | '{' | '}' | '#' | '\n' | '\r' => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    steps.last_mut()?.extend(word);
    let known = |s: &Vec<String>| matches!(s.first().map(String::as_str), Some("echo" | "cat")) && s.len() > 1 && !s[1].starts_with('-');
    steps.iter().all(known).then_some(steps)
}

/// Exit code, stdout and stderr of a command `plain` understood.
fn run_plain(steps: &[Vec<String>], cwd: &Path) -> (i32, String, String) {
    let mut out = String::new();
    for step in steps {
        if step[0] == "echo" {
            out.push_str(&step[1..].join(" "));
            out.push('\n');
            continue;
        }
        for file in &step[1..] {
            match std::fs::read(cwd.join(file)) {
                Ok(bytes) => out.push_str(&String::from_utf8_lossy(&bytes)),
                Err(e) => return (1, out, format!("cat: {file}: {e}")),
            }
        }
    }
    (0, out, String::new())
}

fn read_output(event: &str, code: Option<i32>, stdout: &str, stderr: &str, out: &mut Outcome) {
    let stderr = stderr.trim();
    if code == Some(2) {
        out.block = Some(if stderr.is_empty() { "A plugin hook blocked this.".to_string() } else { stderr.to_string() });
        return;
    }
    if code != Some(0) {
        out.errors.push(stderr.lines().last().unwrap_or("it failed").to_string());
        return;
    }
    let text = stdout.trim();
    if text.is_empty() {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        // Plain output is context only where Claude Code reads it as such.
        if matches!(event, "SessionStart" | "UserPromptSubmit") {
            out.context.push(clip(text));
        }
        return;
    };
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty());
    let denied = s("/decision") == Some("block")
        || s("/decision") == Some("deny")
        || s("/hookSpecificOutput/permissionDecision") == Some("deny")
        || s("/permission") == Some("deny")
        || v["continue"] == Value::Bool(false);
    if denied {
        let why = s("/reason").or_else(|| s("/hookSpecificOutput/permissionDecisionReason")).or_else(|| s("/stopReason")).or_else(|| s("/agentMessage")).unwrap_or("A plugin hook blocked this.");
        out.block = Some(why.to_string());
    }
    for p in ["/hookSpecificOutput/additionalContext", "/additionalContext", "/additional_context"] {
        if let Some(t) = s(p) {
            out.context.push(clip(t));
        }
    }
}

fn clip(s: &str) -> String {
    s.chars().take(20_000).collect()
}

/// Run the hooks of one event. `payload` gets the common fields added.
pub async fn run(hooks: &[Hook], event: &str, tool: Option<&str>, mut payload: Value, cwd: Option<&Path>, session: &str) -> Outcome {
    let mut out = Outcome::default();
    let cwd = cwd.map(Path::to_path_buf).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
    payload["hook_event_name"] = json!(event);
    payload["session_id"] = json!(session);
    payload["cwd"] = json!(cwd.to_string_lossy());
    if let Some(t) = tool {
        payload["tool_name"] = json!(crate::subagents::claude_name(t));
        // Claude Code calls it file_path.
        if let Some(p) = payload.pointer("/tool_input/path").cloned() {
            payload["tool_input"]["file_path"] = p;
        }
    }
    let input = payload.to_string();
    for h in hooks.iter().filter(|h| h.event == event && matches(&h.matcher, tool)) {
        let command = h.command.replace("${CLAUDE_PROJECT_DIR}", &cwd.to_string_lossy());
        if let Some(steps) = plain(&command) {
            let (code, stdout, stderr) = run_plain(&steps, &cwd);
            let mut one = Outcome::default();
            read_output(event, Some(code), &stdout, &stderr, &mut one);
            out.context.extend(one.context);
            out.errors.extend(one.errors.into_iter().map(|e| format!("{} {event} hook: {e}", h.plugin)));
            if one.block.is_some() {
                out.block = one.block;
                break;
            }
            continue;
        }
        let mut c = shell(&command);
        c.current_dir(&cwd)
            .envs(&h.env)
            .env("CLAUDE_PROJECT_DIR", &cwd)
            .env("GEMINI_PROJECT_DIR", &cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let result = tokio::time::timeout(h.timeout, async {
            let mut child = c.spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                let input = input.clone();
                // A hook that never reads must not block the wait below.
                tokio::spawn(async move {
                    let _ = stdin.write_all(input.as_bytes()).await;
                });
            }
            child.wait_with_output().await
        })
        .await;
        let mut one = Outcome::default();
        match result {
            Ok(Ok(o)) => read_output(event, o.status.code(), &String::from_utf8_lossy(&o.stdout), &String::from_utf8_lossy(&o.stderr), &mut one),
            Ok(Err(e)) => one.errors.push(e.to_string()),
            Err(_) => one.errors.push(format!("timed out after {}s", h.timeout.as_secs())),
        }
        out.context.extend(one.context);
        out.errors.extend(one.errors.into_iter().map(|e| format!("{} {event} hook: {e}", h.plugin)));
        if one.block.is_some() {
            out.block = one.block;
            break;
        }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn hook(matcher: &str, command: &str) -> Hook {
        Hook { plugin: "p".into(), event: "PreToolUse".into(), matcher: matcher.into(), command: command.into(), timeout: Duration::from_secs(10), env: [("GREETING".to_string(), "hi".to_string())].into() }
    }

    async fn pre(hooks: &[Hook], tool: &str) -> Outcome {
        run(hooks, "PreToolUse", Some(tool), json!({"tool_input": {"command": "rm -rf /", "path": "a"}}), None, "s").await
    }

    #[test]
    fn only_echo_and_cat_skip_the_shell() {
        let steps = plain(r#"echo 'a && $b' && cat "C:\Users\O'Neil\x.md""#).unwrap();
        assert_eq!(steps, [vec!["echo", "a && $b"], vec!["cat", r"C:\Users\O'Neil\x.md"]]);
        for other in ["echo $HOME", "cat a | sh", "echo a; rm b", "echo a > b", "echo \"$(id)\"", "echo -e x", "node x.js", "echo a && ./run.sh"] {
            assert!(plain(other).is_none(), "{other}");
        }
    }

    #[tokio::test]
    async fn blocks_adds_context_and_reports_failures() {
        let block = hook("Bash", r#"grep -q '"file_path":"a"' && echo "no: $GREETING" >&2; exit 2"#);
        assert_eq!(pre(std::slice::from_ref(&block), "run_command").await.block.as_deref(), Some("no: hi"));
        assert_eq!(pre(std::slice::from_ref(&block), "read_file").await, Outcome::default());
        let json_deny = hook("Edit|Write", r#"echo '{"hookSpecificOutput":{"permissionDecision":"deny","permissionDecisionReason":"frozen","additionalContext":"ctx"}}'"#);
        let o = pre(&[json_deny], "edit_file").await;
        assert_eq!((o.block.as_deref(), o.context.as_slice()), (Some("frozen"), ["ctx".to_string()].as_slice()));
        let broken = hook("", "exit 1");
        let o = pre(&[broken], "read_file").await;
        assert!(o.block.is_none() && o.errors.len() == 1);
    }
}
