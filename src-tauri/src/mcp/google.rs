//! "Sign in with Google" for plugins like Gmail. Google doesn't let apps
//! register themselves, so Casylum uses its own OAuth client (a Desktop app
//! client, set at build time) and then writes the files the Gmail MCP
//! server reads: its OAuth keys and the signed-in tokens. The server
//! refreshes the tokens itself from then on.

use super::oauth::{b64, now, random, token_request, wait_for_code};
use anyhow::{anyhow, Context, Result};
use reqwest::Url;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;

const CLIENT_ID: Option<&str> = option_env!("CASYLUM_GOOGLE_CLIENT_ID");
// A Desktop app client's "secret" isn't secret (Google says so); it ships in the app.
const CLIENT_SECRET: Option<&str> = option_env!("CASYLUM_GOOGLE_CLIENT_SECRET");
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

pub fn available() -> bool {
    CLIENT_ID.is_some_and(|c| !c.is_empty())
}

/// Where a plugin's Google files live: `<data>/plugins/<plugin>/`.
pub fn dir(plugin: &str) -> PathBuf {
    crate::settings::data_dir().join("plugins").join(plugin)
}

pub fn signed_in(plugin: &str) -> bool {
    dir(plugin).join("credentials.json").is_file()
}

pub fn sign_out(plugin: &str) -> Result<()> {
    let p = dir(plugin).join("credentials.json");
    if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

fn write_private(path: &std::path::Path, text: &str) -> Result<()> {
    std::fs::write(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Sign in in the browser and write `gcp-oauth.keys.json` and
/// `credentials.json` for the plugin.
pub async fn sign_in(http: &reqwest::Client, plugin: &str, scopes: &[String], open: impl Fn(&str) -> Result<()>) -> Result<()> {
    let client_id = CLIENT_ID.filter(|c| !c.is_empty()).ok_or_else(|| anyhow!("This build of Casylum doesn't include Google sign-in yet."))?;
    let client_secret = CLIENT_SECRET.unwrap_or("");
    if scopes.is_empty() {
        return Err(anyhow!("No Google permissions were asked for."));
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let verifier = random();
    let state = random();
    let url = Url::parse_with_params(
        AUTH_URL,
        &[
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect.as_str()),
            ("scope", scopes.join(" ").as_str()),
            ("code_challenge", b64(&Sha256::digest(verifier.as_bytes())).as_str()),
            ("code_challenge_method", "S256"),
            ("state", state.as_str()),
            // A refresh token, so the server keeps working after an hour.
            ("access_type", "offline"),
            ("prompt", "consent"),
        ],
    )?;
    open(url.as_str())?;

    let code = tokio::time::timeout(Duration::from_secs(300), wait_for_code(listener, "/", &state)).await.map_err(|_| anyhow!("Sign-in timed out. Try again."))??;
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client_id.to_string()),
        ("code_verifier", verifier),
    ];
    if !client_secret.is_empty() {
        form.push(("client_secret", client_secret.to_string()));
    }
    let tok = token_request(http, TOKEN_URL, &form).await?;
    let refresh = tok.refresh_token.clone().ok_or_else(|| anyhow!("Google didn't return a refresh token. Sign in again."))?;

    let d = dir(plugin);
    std::fs::create_dir_all(&d).context("Couldn't create the plugin folder")?;
    let keys = json!({
        "installed": {
            "client_id": client_id,
            "client_secret": client_secret,
            "auth_uri": "https://accounts.google.com/o/oauth2/auth",
            "token_uri": TOKEN_URL,
            "redirect_uris": ["http://localhost"],
        }
    });
    // google-auth-library's credentials format.
    let creds = json!({
        "access_token": tok.access_token,
        "refresh_token": refresh,
        "scope": tok.scope.unwrap_or_else(|| scopes.join(" ")),
        "token_type": "Bearer",
        "expiry_date": tok.expires_in.map(|e| (now() + e) * 1000),
    });
    write_private(&d.join("gcp-oauth.keys.json"), &serde_json::to_string_pretty(&keys)?)?;
    write_private(&d.join("credentials.json"), &serde_json::to_string_pretty(&creds)?)?;
    Ok(())
}
