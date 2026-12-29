//! Getting a plugin's files onto disk: a folder, a zip-like package, a GitHub
//! repository, any git URL, or an npm package.

use anyhow::{anyhow, bail, Context, Result};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MAX_BYTES: u64 = 300 * 1024 * 1024;
const MAX_FILES: usize = 20_000;
const ARCHIVES: [&str; 5] = ["zip", "mcpb", "dxt", "skill", "plugin"];

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Local(PathBuf),
    GitHub { repo: String, reference: Option<String>, path: Option<String> },
    Git { url: String, reference: Option<String>, path: Option<String> },
    Archive(String),
    Npm { package: String, version: Option<String> },
}

fn is_archive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ARCHIVES.iter().any(|e| lower.ends_with(&format!(".{e}")))
}

fn slug(s: &str) -> bool {
    !s.is_empty() && !s.starts_with(['.', '-']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// Read what the user (or a marketplace) wrote.
pub fn parse(input: &str) -> Result<Source> {
    let s = input.trim().trim_matches('"');
    if s.is_empty() {
        bail!("Paste a GitHub repository, a link or a folder path.");
    }
    if Path::new(s).is_absolute() && Path::new(s).exists() {
        return Ok(Source::Local(PathBuf::from(s)));
    }
    if let Some(pkg) = s.strip_prefix("npm:") {
        // A scoped package starts with '@', so the version '@' is a later one.
        let at = pkg.char_indices().skip(1).find(|(_, c)| *c == '@').map(|(i, _)| i);
        return Ok(match at {
            Some(i) => Source::Npm { package: pkg[..i].into(), version: Some(pkg[i + 1..].into()) },
            None => Source::Npm { package: pkg.into(), version: None },
        });
    }
    let gh = s.strip_prefix("https://github.com/").or_else(|| s.strip_prefix("http://github.com/")).or_else(|| s.strip_prefix("github.com/")).or_else(|| s.strip_prefix("github:"));
    if let Some(rest) = gh {
        let rest = rest.split(['?']).next().unwrap_or(rest);
        let (rest, hash) = match rest.split_once('#') {
            Some((a, b)) => (a, Some(b.to_string())),
            None => (rest, None),
        };
        let mut parts = rest.trim_end_matches('/').split('/');
        let (Some(owner), Some(repo)) = (parts.next(), parts.next()) else { bail!("That GitHub link has no repository in it.") };
        let repo = repo.trim_end_matches(".git");
        if !slug(owner) || !slug(repo) {
            bail!("That GitHub link isn't valid.");
        }
        let kind = parts.next();
        if kind == Some("releases") && is_archive(rest) {
            return Ok(Source::Archive(s.to_string()));
        }
        let mut reference = hash;
        let mut path = None;
        if matches!(kind, Some("tree" | "blob")) {
            reference = parts.next().map(str::to_string);
            let mut sub: Vec<&str> = parts.collect();
            // A link to a file (SKILL.md, plugin.json) means its folder.
            if kind == Some("blob") {
                sub.pop();
            }
            path = Some(sub.join("/")).filter(|p| !p.is_empty());
        }
        return Ok(Source::GitHub { repo: format!("{owner}/{repo}"), reference, path });
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        let bare = s.split(['?', '#']).next().unwrap_or(s);
        if is_archive(bare) || bare.ends_with(".tgz") || bare.ends_with(".tar.gz") {
            return Ok(Source::Archive(s.to_string()));
        }
    }
    if s.starts_with("https://") || s.starts_with("http://") || s.starts_with("ssh://") || s.starts_with("git://") || s.starts_with("git@") {
        let (url, reference) = match s.split_once('#') {
            Some((a, b)) => (a, Some(b.to_string())),
            None => (s, None),
        };
        return Ok(Source::Git { url: url.into(), reference, path: None });
    }
    if Path::new(s).exists() {
        return Ok(Source::Local(PathBuf::from(s)));
    }
    // owner/repo, owner/repo#ref or owner/repo@ref
    let (name, reference) = match s.split_once(['#', '@']) {
        Some((a, b)) => (a, Some(b.to_string())),
        None => (s, None),
    };
    if let Some((owner, repo)) = name.split_once('/') {
        if slug(owner) && slug(repo) {
            return Ok(Source::GitHub { repo: name.into(), reference, path: None });
        }
    }
    bail!("Couldn't find \"{s}\". Use owner/repo, a GitHub or git link, or a full folder or file path.")
}

/// `rel` inside `root`, refusing anything that would climb out.
pub fn inside(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.trim();
    let mut out = root.to_path_buf();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => bail!("\"{rel}\" points outside the plugin."),
        }
    }
    Ok(out)
}

async fn download(http: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let mut resp = http.get(url).header("User-Agent", "casylum").timeout(Duration::from_secs(180)).send().await.with_context(|| format!("Couldn't download {url}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        bail!("Nothing found at {url}. Check the name; private repositories need git (use the .git link).");
    }
    if !resp.status().is_success() {
        bail!("Downloading {url} failed with HTTP {}.", resp.status().as_u16());
    }
    let mut out = vec![];
    while let Some(chunk) = resp.chunk().await? {
        out.extend_from_slice(&chunk);
        if out.len() as u64 > MAX_BYTES {
            bail!("The download is too large (over 300 MB).");
        }
    }
    Ok(out)
}

/// Unpack a zip into `dest`, which must not exist yet.
pub fn unzip(bytes: &[u8], dest: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| anyhow!("Not a valid zip package: {e}"))?;
    if zip.len() > MAX_FILES {
        bail!("The package has too many files ({}).", zip.len());
    }
    std::fs::create_dir_all(dest)?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { continue };
        if rel.components().any(|c| c.as_os_str() == "__MACOSX") || f.is_symlink() {
            continue;
        }
        let target = dest.join(&rel);
        if f.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // The header's size can lie, so count what really comes out.
        let mut w = std::fs::File::create(&target)?;
        total += std::io::copy(&mut (&mut f).take(MAX_BYTES - total + 1), &mut w)?;
        if total > MAX_BYTES {
            bail!("The package is too large once unpacked (over 300 MB).");
        }
        #[cfg(unix)]
        if f.unix_mode().is_some_and(|m| m & 0o111 != 0) {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

fn untar(bytes: &[u8], dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(MAX_BYTES));
    for (n, entry) in tar.entries().map_err(|e| anyhow!("Not a valid package: {e}"))?.enumerate() {
        if n > MAX_FILES {
            bail!("The package has too many files.");
        }
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        // Links could point anywhere on the computer.
        if kind.is_symlink() || kind.is_hard_link() {
            continue;
        }
        entry.unpack_in(dest)?;
    }
    Ok(())
}

/// Archives usually wrap everything in one folder (repo-main/, package/).
fn unwrap_single(dir: &Path) -> PathBuf {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    match entries.as_slice() {
        [only] if only.is_dir() && only.file_name().is_some_and(|n| !n.to_string_lossy().starts_with('.') && n != "skills") => only.clone(),
        _ => dir.to_path_buf(),
    }
}

/// Copy a folder, leaving out git history and links that lead outside it.
pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    let root = from.canonicalize()?;
    let mut files = 0usize;
    let mut total = 0u64;
    let mut stack = vec![(root.clone(), to.to_path_buf(), 0usize)];
    while let Some((src, dst, depth)) = stack.pop() {
        std::fs::create_dir_all(&dst)?;
        for e in std::fs::read_dir(&src)?.flatten() {
            if e.file_name() == ".git" {
                continue;
            }
            let mut p = e.path();
            if e.file_type()?.is_symlink() {
                match p.canonicalize() {
                    Ok(real) if real.starts_with(&root) => p = real,
                    _ => continue,
                }
            }
            if p.is_dir() {
                if depth < 24 {
                    stack.push((p, dst.join(e.file_name()), depth + 1));
                }
            } else {
                files += 1;
                total += p.metadata()?.len();
                if files > MAX_FILES || total > MAX_BYTES {
                    bail!("That folder is too large to be a plugin (over 300 MB or {MAX_FILES} files).");
                }
                std::fs::copy(&p, dst.join(e.file_name()))?;
            }
        }
    }
    Ok(())
}

async fn git(args: &[&str], cwd: Option<&Path>) -> Result<()> {
    let mut c = tokio::process::Command::new("git");
    c.args(args)
        // Only network protocols: `ext::` and friends can run commands.
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(Duration::from_secs(180), c.output())
        .await
        .map_err(|_| anyhow!("git took too long."))?
        .map_err(|_| anyhow!("This source needs git, which isn't installed. Install Git, or use a GitHub link or a .zip file."))?;
    if !out.status.success() {
        bail!("git failed: {}", String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or(""));
    }
    Ok(())
}

async fn clone(url: &str, reference: Option<&str>, dest: &Path) -> Result<()> {
    if url.starts_with('-') || reference.is_some_and(|r| r.starts_with('-')) {
        bail!("That git address isn't valid.");
    }
    let target = dest.to_string_lossy().to_string();
    git(&["clone", "--depth", "1", "--", url, &target], None).await?;
    if let Some(r) = reference {
        git(&["fetch", "--depth", "1", "origin", r], Some(dest)).await?;
        git(&["checkout", "--quiet", "FETCH_HEAD"], Some(dest)).await?;
    }
    let _ = std::fs::remove_dir_all(dest.join(".git"));
    Ok(())
}

async fn npm(http: &reqwest::Client, package: &str, version: Option<&str>, dest: &Path) -> Result<()> {
    let ok = package.split('/').all(|p| slug(p.trim_start_matches('@')));
    if !ok {
        bail!("\"{package}\" isn't an npm package name.");
    }
    let meta: serde_json::Value = serde_json::from_slice(&download(http, &format!("https://registry.npmjs.org/{}", package.replace('/', "%2f"))).await?)?;
    let wanted = version.unwrap_or("latest");
    let resolved = meta["dist-tags"][wanted].as_str().unwrap_or(wanted);
    let url = meta["versions"][resolved]["dist"]["tarball"].as_str().ok_or_else(|| anyhow!("npm has no version {wanted} of {package}. Use an exact version or a tag."))?;
    untar(&download(http, url).await?, dest)
}

/// Fetch `source` into the empty folder `work` and return the plugin's root.
pub async fn fetch(http: &reqwest::Client, source: &Source, work: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(work)?;
    let out = work.join("files");
    let (root, sub) = match source {
        Source::Local(p) if p.is_dir() => {
            copy_dir(p, &out)?;
            (out, None)
        }
        Source::Local(p) => {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if name.eq_ignore_ascii_case("marketplace.json") || name.eq_ignore_ascii_case("plugin.json") || name.eq_ignore_ascii_case("gemini-extension.json") {
                // The file marks a folder; take the folder around it.
                let mut dir = p.parent().ok_or_else(|| anyhow!("No folder around {name}"))?;
                if dir.file_name().is_some_and(|n| n.to_string_lossy().ends_with("-plugin")) {
                    dir = dir.parent().unwrap_or(dir);
                }
                copy_dir(dir, &out)?;
            } else if is_archive(&name) {
                if p.metadata()?.len() > MAX_BYTES {
                    bail!("{name} is too large (over 300 MB).");
                }
                unzip(&std::fs::read(p)?, &out)?;
                return Ok(unwrap_single(&out));
            } else {
                bail!("{name} isn't a plugin package (.zip, .plugin, .mcpb, .dxt or .skill).");
            }
            (out, None)
        }
        Source::GitHub { repo, reference, path } => {
            let r = reference.as_deref().unwrap_or("HEAD");
            let bytes = download(http, &format!("https://codeload.github.com/{repo}/zip/{r}")).await?;
            unzip(&bytes, &out)?;
            (unwrap_single(&out), path.clone())
        }
        Source::Git { url, reference, path } => {
            clone(url, reference.as_deref(), &out).await?;
            (out, path.clone())
        }
        Source::Archive(url) => {
            let bytes = download(http, url).await?;
            if bytes.starts_with(&[0x1f, 0x8b]) {
                untar(&bytes, &out)?;
            } else {
                unzip(&bytes, &out)?;
            }
            (unwrap_single(&out), None)
        }
        Source::Npm { package, version } => {
            npm(http, package, version.as_deref(), &out).await?;
            (unwrap_single(&out), None)
        }
    };
    match sub {
        Some(sub) => {
            let dir = inside(&root, &sub)?;
            if !dir.is_dir() {
                bail!("There is no folder {sub} in that repository.");
            }
            Ok(dir)
        }
        None => Ok(root),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_way_of_naming_a_source() {
        let gh = |repo: &str, r: Option<&str>, p: Option<&str>| Source::GitHub { repo: repo.into(), reference: r.map(Into::into), path: p.map(Into::into) };
        assert_eq!(parse("anthropics/skills").unwrap(), gh("anthropics/skills", None, None));
        assert_eq!(parse("a/b@v2").unwrap(), gh("a/b", Some("v2"), None));
        assert_eq!(parse("https://github.com/a/b.git").unwrap(), gh("a/b", None, None));
        assert_eq!(parse("https://github.com/a/b/tree/main/plugins/x").unwrap(), gh("a/b", Some("main"), Some("plugins/x")));
        assert_eq!(parse("https://github.com/a/b/blob/main/skills/pdf/SKILL.md").unwrap(), gh("a/b", Some("main"), Some("skills/pdf")));
        assert!(matches!(parse("https://x.dev/p.mcpb").unwrap(), Source::Archive(_)));
        assert!(matches!(parse("git@gitlab.com:a/b.git").unwrap(), Source::Git { .. }));
        assert_eq!(parse("npm:@scope/pkg@1.2.0").unwrap(), Source::Npm { package: "@scope/pkg".into(), version: Some("1.2.0".into()) });
        assert!(parse("not a source").is_err());
        assert!(parse("ext::sh -c id").is_err());
        assert!(inside(Path::new("/p"), "../x").is_err());
        assert_eq!(inside(Path::new("/p"), "./a/b").unwrap(), PathBuf::from("/p/a/b"));
    }
}
