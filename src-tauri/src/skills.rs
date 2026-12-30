//! Skills: folders containing a SKILL.md with `name` and `description` in
//! YAML-style frontmatter. Only descriptions go into the system prompt; the
//! agent loads a skill's full body on demand with the `use_skill` tool.
//!
//! Global skills: ~/.casylum/skills/<name>/SKILL.md
//! Project skills: <project>/.casylum/skills/<name>/SKILL.md
//! Also read: the same under .claude, .agents, .codex and .gemini, and the
//! skills that installed plugins ship.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub scope: String, // "global" | "project" | "plugin"
    pub dir: String,
    pub enabled: bool,
    /// Where it comes from: "casylum", "claude", "agents", "codex", "gemini",
    /// or the plugin that ships it.
    pub source: String,
    /// Only Casylum's own skills can be edited and deleted here.
    pub editable: bool,
    /// `disable-model-invocation: true` leaves it to the user's /command.
    pub model_invocable: bool,
    /// `user-invocable: false` leaves it to the model.
    pub user_invocable: bool,
}

/// Skill folders Casylum reads, its own first. The others are where Claude
/// Code, Codex, Gemini CLI and Antigravity keep theirs, so they just work.
const HOMES: [&str; 5] = ["casylum", "claude", "agents", "codex", "gemini"];

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn global_dir() -> PathBuf {
    home().join(".casylum").join("skills")
}

pub fn project_dir(root: &str) -> PathBuf {
    Path::new(root).join(".casylum").join("skills")
}

/// Parse `---\nkey: value\n---\nbody`. Returns (name, description, body).
pub fn parse(text: &str) -> (Option<String>, Option<String>, String) {
    let (mut front, body) = crate::frontmatter::split(text);
    (front.remove("name"), front.remove("description"), body)
}

/// Read the skill in `dir`, if there is one.
pub fn read_skill(dir: &Path, scope: &str, source: &str) -> Option<Skill> {
    let text = std::fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let (front, body) = crate::frontmatter::split(&text);
    let folder = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
    let name = front.get("name").filter(|n| !n.is_empty()).cloned().unwrap_or(folder);
    let description = front.get("description").filter(|d| !d.is_empty()).cloned().unwrap_or_else(|| guess_description(&body));
    Some(Skill {
        name,
        description,
        scope: scope.to_string(),
        dir: dir.to_string_lossy().to_string(),
        enabled: true,
        source: source.to_string(),
        editable: scope != "plugin" && source == "casylum",
        model_invocable: !crate::frontmatter::flag(&front, "disable-model-invocation").unwrap_or(false),
        user_invocable: crate::frontmatter::flag(&front, "user-invocable").unwrap_or(true),
    })
}

/// Every skill folder under `dir`: `<name>/SKILL.md`, or one level of
/// grouping (`<group>/<name>/SKILL.md`).
pub fn skill_dirs(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out = vec![];
    for p in rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        if p.join("SKILL.md").is_file() {
            out.push(p);
        } else if depth > 1 {
            out.extend(skill_dirs(&p, depth - 1));
        }
    }
    out.sort();
    out
}

pub fn list(project_root: Option<&str>, disabled: &[String]) -> Vec<Skill> {
    let mut found = vec![];
    let mut roots = vec![];
    if let Some(r) = project_root.filter(|r| !r.is_empty()) {
        roots.push(("project", PathBuf::from(r)));
    }
    // A chat whose folder is the home folder must not list everything twice.
    if roots.first().is_none_or(|(_, r)| *r != home()) {
        roots.push(("global", home()));
    }
    for (scope, base) in roots {
        for source in HOMES {
            for dir in skill_dirs(&base.join(format!(".{source}")).join("skills"), 2) {
                found.extend(read_skill(&dir, scope, source));
            }
        }
    }
    found.extend(crate::plugins::Store::default().skills());
    finish(found, disabled)
}

/// Drop duplicates (the first wins: project, then Casylum's own) and apply the
/// user's switches.
fn finish(found: Vec<Skill>, disabled: &[String]) -> Vec<Skill> {
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Skill> = found.into_iter().filter(|s| seen.insert((s.scope.clone(), s.name.clone()))).collect();
    for s in &mut out {
        s.enabled = !disabled.contains(&format!("{}:{}", s.scope, s.name));
    }
    out.sort_by(|a, b| a.scope.cmp(&b.scope).then(a.name.cmp(&b.name)));
    out
}

/// Full instructions for the agent, plus the other files it may read.
pub fn load(project_root: &str, disabled: &[String], name: &str) -> Result<String> {
    let all = list(Some(project_root), disabled);
    // Plugin skills are "plugin:skill"; accept the bare name when only one has it.
    let bare: Vec<&Skill> = all.iter().filter(|s| s.enabled && s.name.rsplit(':').next() == Some(name)).collect();
    let skill = all
        .iter()
        .find(|s| s.enabled && s.name == name)
        .or_else(|| if bare.len() == 1 { Some(bare[0]) } else { None })
        .ok_or_else(|| anyhow!("No enabled skill named '{name}'"))?;
    render(skill)
}

pub fn render(skill: &Skill) -> Result<String> {
    let text = std::fs::read_to_string(Path::new(&skill.dir).join("SKILL.md"))?;
    let (_, _, body) = parse(&text);
    let body = crate::plugins::Store::default().expand_content(skill, &body);
    let mut files = vec![];
    for e in ignore::WalkBuilder::new(&skill.dir).max_depth(Some(3)).build().flatten() {
        if e.file_type().is_some_and(|t| t.is_file()) && e.file_name() != "SKILL.md" {
            files.push(e.path().to_string_lossy().to_string());
        }
    }
    files.sort();
    let mut out = format!("# Skill: {}\nLocation: {}\n\n{}", skill.name, skill.dir, body);
    if !files.is_empty() {
        out.push_str("\n\nSupporting files in this skill (read them with read_file using the absolute path if needed):\n");
        for f in files.iter().take(50) {
            out.push_str(&format!("- {f}\n"));
        }
    }
    Ok(out)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn save(scope: &str, project_root: Option<&str>, name: &str, content: &str) -> Result<String> {
    if !valid_name(name) {
        return Err(anyhow!("Skill names may use letters, numbers, '-' and '_' (max 64)."));
    }
    let base = match scope {
        "project" => project_dir(project_root.filter(|r| !r.is_empty()).ok_or_else(|| anyhow!("Open a project first"))?),
        _ => global_dir(),
    };
    let dir = base.join(name);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("SKILL.md"), content)?;
    Ok(dir.to_string_lossy().to_string())
}

pub fn read(dir: &str) -> Result<String> {
    Ok(std::fs::read_to_string(Path::new(dir).join("SKILL.md"))?)
}

pub fn delete(dir: &str) -> Result<()> {
    let p = Path::new(dir);
    // Only ever delete folders that are actually skills.
    if !p.join("SKILL.md").is_file() {
        return Err(anyhow!("Not a skill folder"));
    }
    let parent_ok = p.parent().is_some_and(|par| par.ends_with(Path::new(".casylum").join("skills")));
    if !parent_ok {
        return Err(anyhow!("Refusing to delete outside a skills folder"));
    }
    std::fs::remove_dir_all(p)?;
    Ok(())
}

/// What the on/off switches are stored by.
#[derive(Debug, Clone, Deserialize)]
pub struct SkillRef {
    pub scope: String,
    pub name: String,
}

/// Add `skills` to the switched-off list, or take them out of it.
pub fn set_enabled(disabled: &mut Vec<String>, skills: &[SkillRef], enabled: bool) {
    let keys: std::collections::BTreeSet<String> = skills.iter().map(|s| format!("{}:{}", s.scope, s.name)).collect();
    disabled.retain(|k| !keys.contains(k));
    if !enabled {
        disabled.extend(keys);
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DeleteReport {
    /// Folders that were deleted.
    pub deleted: Vec<String>,
    pub errors: Vec<String>,
}

pub fn delete_many(dirs: &[String]) -> DeleteReport {
    let mut out = DeleteReport::default();
    for dir in dirs {
        match delete(dir) {
            Ok(()) => out.deleted.push(dir.clone()),
            Err(e) => {
                let name = Path::new(dir).file_name().unwrap_or_default().to_string_lossy().to_string();
                out.errors.push(format!("{name}: {e}"));
            }
        }
    }
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct Imported {
    pub name: String,
    pub dir: String,
    /// A skill with this name was already there and has been replaced.
    pub replaced: bool,
}

fn folder_name(raw: &str) -> String {
    let mut s: String = raw.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    let s = s.trim_matches('-').chars().take(64).collect::<String>();
    s
}

const MAX_ZIP_BYTES: u64 = 100 * 1024 * 1024;
const MAX_ZIP_FILES: usize = 5000;

/// Install skills from a .zip (or Claude's .skill, which is a zip). The
/// archive may hold one skill at its root, one skill folder, or several.
pub fn import_zip(zip_path: &str, scope: &str, project_root: Option<&str>) -> Result<Vec<Imported>> {
    use std::io::Read;
    let base = match scope {
        "project" => project_dir(project_root.filter(|r| !r.is_empty()).ok_or_else(|| anyhow!("Choose a folder for this chat first to add project skills."))?),
        _ => global_dir(),
    };
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| anyhow!("Not a valid zip file: {e}"))?;
    if zip.len() > MAX_ZIP_FILES {
        return Err(anyhow!("The zip has too many files ({}).", zip.len()));
    }
    // Every file, with a safe relative path.
    let mut entries: Vec<(usize, PathBuf)> = vec![];
    let mut total = 0u64;
    for i in 0..zip.len() {
        let f = zip.by_index(i)?;
        let Some(p) = f.enclosed_name() else { continue };
        if f.is_dir() || p.components().any(|c| c.as_os_str() == "__MACOSX") || p.file_name().is_some_and(|n| n == ".DS_Store") {
            continue;
        }
        total += f.size();
        if total > MAX_ZIP_BYTES {
            return Err(anyhow!("The zip is too large once unpacked (over 100 MB)."));
        }
        entries.push((i, p));
    }
    // Skill roots: folders holding a SKILL.md, shallowest first.
    let mut roots: Vec<(usize, PathBuf)> = entries
        .iter()
        .filter(|(_, p)| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("SKILL.md")))
        .map(|(i, p)| (*i, p.parent().map(Path::to_path_buf).unwrap_or_default()))
        .collect();
    roots.sort_by_key(|(_, p)| p.components().count());
    let mut kept: Vec<(usize, PathBuf)> = vec![];
    for r in roots {
        if !kept.iter().any(|(_, k)| r.1.starts_with(k)) {
            kept.push(r);
        }
    }
    if kept.is_empty() {
        return Err(anyhow!("No SKILL.md found in this file."));
    }
    let stem = Path::new(zip_path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "skill".into());
    let mut out = vec![];
    for (md_index, root) in kept {
        let mut text = String::new();
        zip.by_index(md_index)?.read_to_string(&mut text).map_err(|e| anyhow!("SKILL.md isn't readable text: {e}"))?;
        let (name, _, _) = parse(&text);
        let fallback = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| stem.clone());
        let folder = name.as_deref().map(folder_name).filter(|n| !n.is_empty()).unwrap_or_else(|| folder_name(&fallback));
        if !valid_name(&folder) {
            return Err(anyhow!("Couldn't work out a name for the skill in {}.", root.display()));
        }
        let dir = base.join(&folder);
        let replaced = dir.exists();
        if replaced {
            if !dir.join("SKILL.md").is_file() {
                return Err(anyhow!("{} exists and isn't a skill; not replacing it.", dir.display()));
            }
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::create_dir_all(&dir)?;
        for (i, p) in &entries {
            let Ok(rel) = p.strip_prefix(&root) else { continue };
            // Only files inside this skill (not a nested skill's own root).
            let target = dir.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut f = zip.by_index(*i)?;
            let mut w = std::fs::File::create(&target)?;
            std::io::copy(&mut f, &mut w)?;
        }
        // Keep the canonical file name even if the zip used another case.
        let md = dir.join("SKILL.md");
        if !md.is_file() {
            std::fs::write(&md, &text)?;
        }
        out.push(Imported { name: name.unwrap_or(folder), dir: dir.to_string_lossy().to_string(), replaced });
    }
    Ok(out)
}

const MAX_MD_BYTES: u64 = 1024 * 1024;

/// Text for a description when the file has none: the first line of prose,
/// else the first heading.
fn guess_description(body: &str) -> String {
    let mut heading = None;
    let mut in_code = false;
    for line in body.lines() {
        let l = line.trim();
        if l.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || l.is_empty() {
            continue;
        }
        if let Some(h) = l.strip_prefix('#') {
            heading.get_or_insert_with(|| h.trim_start_matches('#').trim().to_string());
            continue;
        }
        let l = l.trim_start_matches(['-', '*', '>', ' ']).trim();
        if !l.is_empty() {
            return clip(l, 200);
        }
    }
    heading.map(|h| clip(&h, 200)).unwrap_or_default()
}

fn clip(s: &str, max: usize) -> String {
    let s = s.replace(['\r', '\n'], " ");
    if s.chars().count() <= max {
        return s;
    }
    let mut t: String = s.chars().take(max - 1).collect();
    t.push('…');
    t
}

/// Install one Markdown file as a skill. A file with SKILL.md-style
/// frontmatter keeps it; any other .md gets a name from its file name and a
/// description from its first line of text.
pub fn import_md(md_path: &str, scope: &str, project_root: Option<&str>) -> Result<Imported> {
    let base = match scope {
        "project" => project_dir(project_root.filter(|r| !r.is_empty()).ok_or_else(|| anyhow!("Choose a folder for this chat first to add project skills."))?),
        _ => global_dir(),
    };
    let path = Path::new(md_path);
    if std::fs::metadata(path)?.len() > MAX_MD_BYTES {
        return Err(anyhow!("{} is too large for a skill (over 1 MB).", path.display()));
    }
    let raw = std::fs::read(path)?;
    let text = String::from_utf8(raw).map_err(|_| anyhow!("{} isn't UTF-8 text.", path.display()))?;
    let text = text.trim_start_matches('\u{feff}').to_string();
    let (name, desc, body) = parse(&text);

    // A file called SKILL.md is named after its folder, like any skill.
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let fallback = if stem.eq_ignore_ascii_case("SKILL") {
        path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or(stem)
    } else {
        stem
    };
    let folder = name.as_deref().map(folder_name).filter(|n| !n.is_empty()).unwrap_or_else(|| folder_name(&fallback));
    if !valid_name(&folder) {
        return Err(anyhow!("Couldn't work out a skill name from {}.", path.display()));
    }
    let skill_name = name.clone().unwrap_or_else(|| folder.clone());

    // Add whatever frontmatter is missing, keeping any that is there.
    let mut missing = String::new();
    if name.is_none() {
        missing.push_str(&format!("name: {skill_name}\n"));
    }
    if desc.as_deref().map_or(true, |d| d.is_empty()) {
        let d = guess_description(&body);
        if desc.is_none() || !d.is_empty() {
            missing.push_str(&format!("description: {}\n", if d.is_empty() { format!("Instructions from {}", path.file_name().unwrap_or_default().to_string_lossy()) } else { d }));
        }
    }
    let has_front = text.starts_with("---") && text[3..].contains("\n---");
    let content = if missing.is_empty() {
        text.clone()
    } else if has_front {
        let after = text[3..].trim_start_matches([' ', '\t']).trim_start_matches('\r');
        let after = after.strip_prefix('\n').unwrap_or(after);
        // Drop an empty description line we are replacing.
        let kept: String = if missing.contains("description:") {
            let end = after.find("\n---").map(|i| i + 1).unwrap_or(0);
            let (front, rest) = after.split_at(end);
            front.lines().filter(|l| l.trim() != "description:" && l.trim() != "description: \"\"" && l.trim() != "description: ''").map(|l| format!("{l}\n")).collect::<String>() + rest
        } else {
            after.to_string()
        };
        format!("---\n{missing}{kept}")
    } else {
        format!("---\n{missing}---\n\n{text}")
    };

    let dir = base.join(&folder);
    let replaced = dir.exists();
    if replaced && !dir.join("SKILL.md").is_file() {
        return Err(anyhow!("{} exists and isn't a skill; not replacing it.", dir.display()));
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("SKILL.md"), content)?;
    Ok(Imported { name: skill_name, dir: dir.to_string_lossy().to_string(), replaced })
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub imported: Vec<Imported>,
    /// One line for each file that couldn't be imported.
    pub errors: Vec<String>,
}

/// Install skills from files: .md / .markdown, .zip or .skill. Each file
/// stands alone, so one bad file doesn't stop the rest.
pub fn import_files(paths: &[String], scope: &str, project_root: Option<&str>) -> Result<ImportReport> {
    let mut imported = vec![];
    let mut errors = vec![];
    for p in paths {
        let file = Path::new(p).file_name().unwrap_or_default().to_string_lossy().to_string();
        let ext = Path::new(p).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let got = match ext.as_str() {
            "md" | "markdown" => import_md(p, scope, project_root).map(|i| vec![i]),
            "zip" | "skill" => import_zip(p, scope, project_root),
            _ => Err(anyhow!("isn't a .md, .zip or .skill file")),
        };
        match got {
            Ok(mut v) => imported.append(&mut v),
            Err(e) => errors.push(format!("{file}: {e}")),
        }
    }
    if imported.is_empty() && !errors.is_empty() {
        return Err(anyhow!(errors.join("\n")));
    }
    Ok(ImportReport { imported, errors })
}

#[cfg(test)]
mod tests {
    #[test]
    fn switches_several_skills_at_once() {
        let r = |scope: &str, name: &str| super::SkillRef { scope: scope.into(), name: name.into() };
        let mut off = vec!["global:a".to_string(), "global:keep".to_string()];
        super::set_enabled(&mut off, &[r("global", "a"), r("project", "a"), r("plugin", "p:x")], false);
        assert_eq!(off, ["global:keep", "global:a", "plugin:p:x", "project:a"]);
        super::set_enabled(&mut off, &[r("global", "a"), r("plugin", "p:x")], true);
        assert_eq!(off, ["global:keep", "project:a"]);
    }

    #[test]
    fn deletes_several_skills_and_only_casylums_own() {
        let tmp = std::env::temp_dir().join(format!("casylum-del-{}", uuid::Uuid::new_v4()));
        let make = |rel: &str| {
            let d = tmp.join(rel);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), "Body").unwrap();
            d
        };
        let (a, b) = (make(".casylum/skills/a"), make(".casylum/skills/b"));
        let (kept, claude) = (make(".casylum/skills/kept"), make(".claude/skills/c"));
        let dirs: Vec<String> = [&a, &claude, &b].iter().map(|d| d.to_string_lossy().to_string()).collect();
        let report = super::delete_many(&dirs);
        assert_eq!(report.deleted, [dirs[0].clone(), dirs[2].clone()]);
        assert_eq!(report.errors.len(), 1);
        assert!(!a.exists() && !b.exists() && kept.exists() && claude.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn imports_skills_from_zip() {
        use std::io::Write;
        let tmp = std::env::temp_dir().join(format!("casylum-zip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let zp = tmp.join("pack.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("pack/pdf-tools/SKILL.md", o).unwrap();
            z.write_all(b"---\nname: pdf-tools\ndescription: Work with PDFs\n---\nBody").unwrap();
            z.start_file("pack/pdf-tools/scripts/run.py", o).unwrap();
            z.write_all(b"print(1)").unwrap();
            z.start_file("pack/other/SKILL.md", o).unwrap();
            z.write_all(b"no frontmatter").unwrap();
            z.start_file("__MACOSX/pack/._x", o).unwrap();
            z.write_all(b"junk").unwrap();
            z.finish().unwrap();
        }
        let project = tmp.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let got = super::import_zip(&zp.to_string_lossy(), "project", Some(&project.to_string_lossy())).unwrap();
        assert_eq!(got.len(), 2);
        let skills = super::project_dir(&project.to_string_lossy());
        assert!(skills.join("pdf-tools/scripts/run.py").is_file());
        assert!(skills.join("other/SKILL.md").is_file());
        assert!(!got[0].replaced);
        // Importing again replaces.
        let again = super::import_zip(&zp.to_string_lossy(), "project", Some(&project.to_string_lossy())).unwrap();
        assert!(again.iter().all(|i| i.replaced));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn imports_markdown_files() {
        let tmp = std::env::temp_dir().join(format!("casylum-md-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let project = tmp.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let root = project.to_string_lossy().to_string();
        let skills = super::project_dir(&root);

        // Plain notes: name from the file, description from the first line.
        let plain = tmp.join("Code Review Notes.md");
        std::fs::write(&plain, "# Review\n\nCheck every PR for tests and docs.\n\n1. Read the diff").unwrap();
        let got = super::import_md(&plain.to_string_lossy(), "project", Some(&root)).unwrap();
        assert_eq!(got.name, "Code-Review-Notes");
        let text = std::fs::read_to_string(skills.join("Code-Review-Notes/SKILL.md")).unwrap();
        let (n, d, b) = super::parse(&text);
        assert_eq!(n.as_deref(), Some("Code-Review-Notes"));
        assert_eq!(d.as_deref(), Some("Check every PR for tests and docs."));
        assert!(b.starts_with("# Review"));

        // A SKILL.md keeps its frontmatter as it is.
        let dir = tmp.join("deploy");
        std::fs::create_dir_all(&dir).unwrap();
        let md = dir.join("SKILL.md");
        let src = "---\nname: ship-it\ndescription: Deploy safely\n---\nSteps";
        std::fs::write(&md, src).unwrap();
        let got = super::import_md(&md.to_string_lossy(), "project", Some(&root)).unwrap();
        assert_eq!(got.name, "ship-it");
        assert_eq!(std::fs::read_to_string(skills.join("ship-it/SKILL.md")).unwrap(), src);

        // Frontmatter without a name: the folder's name fills it in.
        std::fs::write(&md, "---\ndescription: Deploy safely\n---\nSteps").unwrap();
        let got = super::import_files(&[md.to_string_lossy().to_string()], "project", Some(&root)).unwrap().imported;
        assert_eq!(got[0].name, "deploy");
        let (n, d, _) = super::parse(&std::fs::read_to_string(skills.join("deploy/SKILL.md")).unwrap());
        assert_eq!(n.as_deref(), Some("deploy"));
        assert_eq!(d.as_deref(), Some("Deploy safely"));

        // Again: replaced.
        let again = super::import_md(&md.to_string_lossy(), "project", Some(&root)).unwrap();
        assert!(again.replaced);

        // Other file types are refused.
        assert!(super::import_files(&[tmp.join("x.txt").to_string_lossy().to_string()], "project", Some(&root)).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_frontmatter() {
        let (n, d, b) = super::parse("---\nname: deploy\ndescription: \"Ship it safely\"\n---\n\n# Steps\n1. go");
        assert_eq!(n.as_deref(), Some("deploy"));
        assert_eq!(d.as_deref(), Some("Ship it safely"));
        assert!(b.starts_with("# Steps"));
        let (n, _, b) = super::parse("no frontmatter");
        assert!(n.is_none());
        assert_eq!(b, "no frontmatter");
    }
}
