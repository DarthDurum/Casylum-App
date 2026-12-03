//! Sign-in for remote MCP servers, following the MCP authorization spec
//! (OAuth 2.1 with PKCE, protected-resource discovery and dynamic client
//! registration). The browser opens the server's own sign-in page; the
//! answer comes back to a one-off listener on 127.0.0.1.
//!
//! Tokens are kept in `mcp-oauth.json` next to `mcp.json`, keyed by the
//! server URL, and added as `Authorization: Bearer …` when the server's
//! config doesn't set that header itself.

use anyhow::{anyhow, Context, Result};
use base64::Engine;
use parking_lot::Mutex;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Saved {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix seconds; 0 when the server didn't say.
    #[serde(default)]
    pub expires_at: u64,
    pub token_endpoint: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The client authenticates to the token endpoint with a Basic header.
    #[serde(default)]
    pub basic_auth: bool,
}

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    crate::settings::data_dir().join("mcp-oauth.json")
}

fn load_all() -> BTreeMap<String, Saved> {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_all(all: &BTreeMap<String, Saved>) -> Result<()> {
    let p = path();
    std::fs::write(&p, serde_json::to_string_pretty(all)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// The key a server's tokens are stored under.
fn key(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

pub fn saved(url: &str) -> Option<Saved> {
    let _g = LOCK.lock();
    load_all().remove(&key(url))
}

fn store(url: &str, s: Saved) -> Result<()> {
    let _g = LOCK.lock();
    let mut all = load_all();
    all.insert(key(url), s);
    save_all(&all)
}

/// Forget a server's sign-in.
pub fn forget(url: &str) -> Result<()> {
    let _g = LOCK.lock();
    let mut all = load_all();
    if all.remove(&key(url)).is_some() {
        save_all(&all)?;
    }
    Ok(())
}

pub fn has_token(url: &str) -> bool {
    saved(url).is_some()
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A usable access token, refreshed first when it has (nearly) expired.
pub async fn access_token(http: &reqwest::Client, url: &str) -> Option<String> {
    let s = saved(url)?;
    if s.expires_at == 0 || s.expires_at > now() + 60 {
        return Some(s.access_token);
    }
    refresh(http, url).await.ok()
}

/// Swap the refresh token for a new access token.
pub async fn refresh(http: &reqwest::Client, url: &str) -> Result<String> {
    let s = saved(url).ok_or_else(|| anyhow!("Not signed in."))?;
    let rt = s.refresh_token.clone().ok_or_else(|| anyhow!("The sign-in expired. Sign in again."))?;
    let mut form = vec![("grant_type", "refresh_token".to_string()), ("refresh_token", rt.clone()), ("client_id", s.client_id.clone())];
    if let Some(sec) = &s.client_secret {
        form.push(("client_secret", sec.clone()));
    }
    if let Some(r) = &s.resource {
        form.push(("resource", r.clone()));
    }
    let tok = token_request_as(http, &s.token_endpoint, &form, s.basic_auth && s.client_secret.is_some()).await?;
    let next = Saved {
        access_token: tok.access_token.clone(),
        refresh_token: tok.refresh_token.or(Some(rt)),
        expires_at: tok.expires_in.map(|e| now() + e).unwrap_or(0),
        ..s
    };
    store(url, next)?;
    Ok(tok.access_token)
}

#[derive(Deserialize)]
pub(crate) struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
    #[serde(default)]
    pub scope: Option<String>,
}

/// POST to a token endpoint. A `client_secret` in the form goes in a Basic
/// header instead when the server registered the client for that.
pub(crate) async fn token_request(http: &reqwest::Client, endpoint: &str, form: &[(&str, String)]) -> Result<TokenResponse> {
    token_request_as(http, endpoint, form, false).await
}

async fn token_request_as(http: &reqwest::Client, endpoint: &str, form: &[(&str, String)], basic: bool) -> Result<TokenResponse> {
    let mut rb = http.post(endpoint).header("Accept", "application/json").timeout(Duration::from_secs(30));
    if basic {
        let id = form.iter().find(|(k, _)| *k == "client_id").map(|(_, v)| v.as_str()).unwrap_or("");
        let secret = form.iter().find(|(k, _)| *k == "client_secret").map(|(_, v)| v.as_str()).unwrap_or("");
        let rest: Vec<(&str, String)> = form.iter().filter(|(k, _)| *k != "client_secret").cloned().collect();
        rb = rb.basic_auth(id, Some(secret)).form(&rest);
    } else {
        rb = rb.form(form);
    }
    let resp = rb.send().await?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(anyhow!("The sign-in server refused the token request ({status}): {}", text.chars().take(300).collect::<String>()));
    }
    serde_json::from_str(&text).with_context(|| format!("The sign-in server sent an unexpected answer: {}", text.chars().take(200).collect::<String>()))
}

async fn get_json(http: &reqwest::Client, url: &str) -> Option<Value> {
    let r = http.get(url).header("Accept", "application/json").header("MCP-Protocol-Version", super::client::PROTOCOL_VERSION).timeout(Duration::from_secs(20)).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json().await.ok()
}

/// `resource_metadata="…"` from a WWW-Authenticate header.
fn resource_metadata_hint(h: &str) -> Option<String> {
    let i = h.find("resource_metadata=")?;
    let rest = h[i + "resource_metadata=".len()..].trim_start();
    let v = if let Some(r) = rest.strip_prefix('"') { r.split('"').next()? } else { rest.split([',', ' ']).next()? };
    Some(v.to_string())
}

fn origin(u: &Url) -> String {
    let mut o = format!("{}://{}", u.scheme(), u.host_str().unwrap_or(""));
    if let Some(p) = u.port() {
        o.push_str(&format!(":{p}"));
    }
    o
}

struct Endpoints {
    authorize: String,
    token: String,
    register: Option<String>,
    scopes: Vec<String>,
    resource: Option<String>,
}

async fn discover(http: &reqwest::Client, server_url: &str) -> Result<Endpoints> {
    let u = Url::parse(server_url).context("The server URL isn't valid.")?;
    let path = u.path().trim_end_matches('/').to_string();

    // 1. Ask the server; a 401 may point at its protected-resource metadata.
    let probe = http
        .post(server_url)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": super::client::PROTOCOL_VERSION, "capabilities": {}, "clientInfo": {"name": "Casylum", "version": env!("CARGO_PKG_VERSION")}}}))
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .ok();
    let hint = probe
        .as_ref()
        .and_then(|r| r.headers().get("www-authenticate"))
        .and_then(|h| h.to_str().ok())
        .and_then(resource_metadata_hint);

    let mut prm_urls = vec![];
    if let Some(h) = hint {
        prm_urls.push(h);
    }
    if !path.is_empty() {
        prm_urls.push(format!("{}/.well-known/oauth-protected-resource{}", origin(&u), path));
    }
    prm_urls.push(format!("{}/.well-known/oauth-protected-resource", origin(&u)));
    let mut prm = None;
    for p in prm_urls {
        if let Some(v) = get_json(http, &p).await {
            prm = Some(v);
            break;
        }
    }

    // 2. Find the authorization server's metadata.
    let issuer = prm
        .as_ref()
        .and_then(|p| p.get("authorization_servers"))
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .and_then(|s| s.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| origin(&u));
    let iu = Url::parse(&issuer).context("The server named an invalid sign-in address.")?;
    let ipath = iu.path().trim_end_matches('/').to_string();
    let io = origin(&iu);
    let mut as_urls = vec![];
    if ipath.is_empty() {
        as_urls.push(format!("{io}/.well-known/oauth-authorization-server"));
        as_urls.push(format!("{io}/.well-known/openid-configuration"));
    } else {
        as_urls.push(format!("{io}/.well-known/oauth-authorization-server{ipath}"));
        as_urls.push(format!("{io}/.well-known/openid-configuration{ipath}"));
        as_urls.push(format!("{io}{ipath}/.well-known/openid-configuration"));
    }
    let mut meta = None;
    for a in as_urls {
        if let Some(v) = get_json(http, &a).await {
            meta = Some(v);
            break;
        }
    }
    if prm.is_none() && meta.is_none() {
        return Err(anyhow!("This server doesn't offer sign-in. Use a token or API key in its settings instead."));
    }
    let s = |k: &str| meta.as_ref().and_then(|m| m.get(k)).and_then(|v| v.as_str()).map(str::to_string);
    let scopes = prm
        .as_ref()
        .and_then(|p| p.get("scopes_supported"))
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>())
        .filter(|s| !s.is_empty())
        // No protected-resource metadata (Zapier, for one): ask for the
        // sign-in server's basic identity scopes, which OIDC servers expect.
        .or_else(|| {
            meta.as_ref().and_then(|m| m.get("scopes_supported")).and_then(|v| v.as_array()).map(|a| {
                a.iter().filter_map(|x| x.as_str()).filter(|s| matches!(*s, "openid" | "profile" | "email" | "offline_access")).map(str::to_string).collect()
            })
        })
        .unwrap_or_default();
    let resource = prm.as_ref().and_then(|p| p.get("resource")).and_then(|r| r.as_str()).map(str::to_string).or_else(|| Some(server_url.trim_end_matches('/').to_string()));
    Ok(Endpoints {
        authorize: s("authorization_endpoint").unwrap_or_else(|| format!("{io}/authorize")),
        token: s("token_endpoint").unwrap_or_else(|| format!("{io}/token")),
        register: s("registration_endpoint").or_else(|| meta.is_none().then(|| format!("{io}/register"))),
        scopes,
        resource,
    })
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn random() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Casylum</title><body style=\"font:15px system-ui;display:grid;place-items:center;height:90vh;background:#15161a;color:#e4e5ea\"><div style=\"text-align:center\"><h2>Signed in</h2><p>You can close this tab and go back to Casylum.</p></div>";
const FAIL_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Casylum</title><body style=\"font:15px system-ui;display:grid;place-items:center;height:90vh;background:#15161a;color:#e4e5ea\"><div style=\"text-align:center\"><h2>Sign-in didn't finish</h2><p>Go back to Casylum and try again.</p></div>";

/// Wait for the browser to come back to `http://127.0.0.1:<port>/callback`.
pub(crate) async fn wait_for_code(listener: tokio::net::TcpListener, path: &str, state: &str) -> Result<String> {
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let target = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/");
        if target.split('?').next() != Some(path) {
            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        }
        let u = Url::parse(&format!("http://127.0.0.1{target}"))?;
        let q: BTreeMap<String, String> = u.query_pairs().into_owned().collect();
        let ok = q.get("state").map(String::as_str) == Some(state) && q.contains_key("code");
        let page = if ok { DONE_PAGE } else { FAIL_PAGE };
        let _ = sock
            .write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()).as_bytes())
            .await;
        if let Some(err) = q.get("error") {
            return Err(anyhow!("Sign-in was cancelled or refused: {}", q.get("error_description").unwrap_or(err)));
        }
        if ok {
            return Ok(q["code"].clone());
        }
    }
}

/// Run the whole sign-in: discover, register, open the browser, wait, swap
/// the code for tokens and store them.
pub async fn authorize(http: &reqwest::Client, server_url: &str, open: impl Fn(&str) -> Result<()>, log: impl Fn(String)) -> Result<()> {
    let ep = discover(http, server_url).await?;
    log(format!(
        "Sign-in: authorize {} · token {} · register {} · scopes [{}] · resource {}",
        ep.authorize,
        ep.token,
        ep.register.as_deref().unwrap_or("none"),
        ep.scopes.join(" "),
        ep.resource.as_deref().unwrap_or("none")
    ));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let redirect = format!("http://127.0.0.1:{}/callback", listener.local_addr()?.port());

    // Register this app with the sign-in server (dynamic client registration).
    let register = ep.register.clone().ok_or_else(|| anyhow!("This server's sign-in doesn't let new apps register. Use a token or API key in its settings instead."))?;
    let reg = http
        .post(&register)
        .header("Accept", "application/json")
        .json(&json!({
            "client_name": "Casylum",
            "redirect_uris": [redirect],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        }))
        .timeout(Duration::from_secs(30))
        .send()
        .await?;
    let status = reg.status();
    let reg: Value = reg.json().await.unwrap_or(Value::Null);
    let client_id = reg.get("client_id").and_then(|c| c.as_str()).map(str::to_string).ok_or_else(|| anyhow!("The sign-in server didn't register Casylum ({status}): {}", reg.to_string().chars().take(300).collect::<String>()))?;
    let client_secret = reg.get("client_secret").and_then(|c| c.as_str()).map(str::to_string);
    // We ask for a public client, but a server may hand back a secret for Basic auth.
    let basic_auth = client_secret.is_some() && reg.get("token_endpoint_auth_method").and_then(|m| m.as_str()) == Some("client_secret_basic");
    log(format!("Sign-in: registered client {client_id}{}", if client_secret.is_some() { " (with secret)" } else { "" }));

    let verifier = random();
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    let state = random();
    let mut params = vec![
        ("response_type", "code".to_string()),
        ("client_id", client_id.clone()),
        ("redirect_uri", redirect.clone()),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256".to_string()),
        ("state", state.clone()),
    ];
    if let Some(r) = &ep.resource {
        params.push(("resource", r.clone()));
    }
    if !ep.scopes.is_empty() {
        params.push(("scope", ep.scopes.join(" ")));
    }
    let auth_url = Url::parse_with_params(&ep.authorize, &params).context("Invalid sign-in address.")?;
    open(auth_url.as_str())?;

    let code = tokio::time::timeout(Duration::from_secs(300), wait_for_code(listener, "/callback", &state)).await.map_err(|_| anyhow!("Sign-in timed out. Try again."))??;
    log("Sign-in: got the code back from the browser".into());

    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client_id.clone()),
        ("code_verifier", verifier),
    ];
    if let Some(sec) = &client_secret {
        form.push(("client_secret", sec.clone()));
    }
    let mut resource = ep.resource.clone();
    if let Some(r) = &resource {
        form.push(("resource", r.clone()));
    }
    let tok = match token_request_as(http, &ep.token, &form, basic_auth).await {
        Ok(t) => t,
        // Some servers reject the `resource` parameter; a refused request
        // doesn't use up the code, so try once without it.
        Err(e) if resource.is_some() => {
            log(format!("Sign-in: token request failed ({e}); retrying without resource"));
            form.retain(|(k, _)| *k != "resource");
            resource = None;
            match token_request_as(http, &ep.token, &form, basic_auth).await {
                Ok(t) => t,
                Err(e2) => {
                    log(format!("Sign-in: token request failed: {e2}"));
                    return Err(e2);
                }
            }
        }
        Err(e) => {
            log(format!("Sign-in: token request failed: {e}"));
            return Err(e);
        }
    };
    log(format!(
        "Sign-in: got an access token{}{}",
        if tok.refresh_token.is_some() { " and a refresh token" } else { "" },
        tok.expires_in.map(|e| format!(", valid {e}s")).unwrap_or_default()
    ));
    store(
        server_url,
        Saved {
            access_token: tok.access_token,
            refresh_token: tok.refresh_token,
            expires_at: tok.expires_in.map(|e| now() + e).unwrap_or(0),
            token_endpoint: ep.token,
            client_id,
            client_secret,
            resource,
            basic_auth,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_resource_metadata_hint() {
        assert_eq!(
            resource_metadata_hint(r#"Bearer error="invalid_token", resource_metadata="https://x.dev/.well-known/oauth-protected-resource/mcp""#).as_deref(),
            Some("https://x.dev/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(resource_metadata_hint("Bearer resource_metadata=https://a/b, x=y").as_deref(), Some("https://a/b"));
        assert_eq!(resource_metadata_hint("Bearer realm=x"), None);
    }

    #[test]
    fn pkce_challenge_is_url_safe() {
        let c = b64(&Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));
        assert_eq!(c, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}

