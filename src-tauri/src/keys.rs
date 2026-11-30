//! API keys live in the OS credential store (macOS Keychain, Windows
//! Credential Manager, Secret Service on Linux). They are read only by the
//! Rust core and are never sent to the webview.
//!
//! A provider can have several keys, tried in order when one fails (see
//! `providers::failover`). Key 1 is stored under the provider id, exactly
//! where a single key always lived, so existing setups keep working with no
//! migration step. Keys 2, 3, … are stored under "<provider>#2", "<provider>#3", ….

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::OnceLock;

const SERVICE: &str = "app.casylum.desktop";
/// More than anyone needs; stops a runaway read loop.
pub const MAX_KEYS: usize = 20;

fn cache() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static C: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Keychain account name for the key at `index` (0-based).
pub fn account(provider: &str, index: usize) -> String {
    if index == 0 {
        provider.to_string()
    } else {
        format!("{provider}#{}", index + 1)
    }
}

fn entry(provider: &str, index: usize) -> anyhow::Result<keyring::Entry> {
    Ok(keyring::Entry::new(SERVICE, &account(provider, index))?)
}

fn read(provider: &str, index: usize) -> Option<String> {
    entry(provider, index).ok().and_then(|e| e.get_password().ok()).map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}

fn remove_entry(provider: &str, index: usize) -> anyhow::Result<()> {
    match entry(provider, index)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// All keys for a provider, in the order they are tried.
pub fn list(provider: &str) -> Vec<String> {
    if let Some(v) = cache().lock().get(provider) {
        return v.clone();
    }
    let mut keys = vec![];
    while keys.len() < MAX_KEYS {
        match read(provider, keys.len()) {
            Some(k) => keys.push(k),
            None => break,
        }
    }
    cache().lock().insert(provider.to_string(), keys.clone());
    keys
}

/// Replace a provider's whole key list.
pub fn save_all(provider: &str, keys: &[String]) -> anyhow::Result<()> {
    let keys = clean(keys);
    let old = list(provider).len();
    for (i, k) in keys.iter().enumerate() {
        entry(provider, i)?.set_password(k)?;
    }
    for i in keys.len()..old.max(keys.len()) {
        remove_entry(provider, i)?;
    }
    cache().lock().insert(provider.to_string(), keys);
    Ok(())
}

/// Trim, drop blanks and duplicates, cap the length.
fn clean(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for k in keys.iter().map(|k| k.trim()).filter(|k| !k.is_empty()) {
        if !out.iter().any(|o| o == k) && out.len() < MAX_KEYS {
            out.push(k.to_string());
        }
    }
    out
}

/// Replace key 1, or add it when there is none. Kept for onboarding and
/// older callers that only know about one key.
pub fn set(provider: &str, key: &str) -> anyhow::Result<()> {
    let mut keys = list(provider);
    let key = key.trim().to_string();
    keys.retain(|k| k != &key);
    if keys.is_empty() {
        keys.push(key);
    } else {
        keys[0] = key;
    }
    save_all(provider, &keys)
}

/// Add a key at the end of the list (a fallback). A key already in the list is left where it is.
pub fn add(provider: &str, key: &str) -> anyhow::Result<()> {
    let mut keys = list(provider);
    let key = key.trim();
    anyhow::ensure!(!key.is_empty(), "The key is empty.");
    if keys.iter().any(|k| k == key) {
        anyhow::bail!("That key is already saved for this provider.");
    }
    anyhow::ensure!(keys.len() < MAX_KEYS, "A provider can have at most {MAX_KEYS} keys.");
    keys.push(key.to_string());
    save_all(provider, &keys)
}

/// Remove the key at `index`; the ones after it move up.
pub fn remove(provider: &str, index: usize) -> anyhow::Result<()> {
    let mut keys = list(provider);
    anyhow::ensure!(index < keys.len(), "That key no longer exists.");
    keys.remove(index);
    save_all(provider, &keys)
}

/// Move the key at `from` to position `to`.
pub fn reorder(provider: &str, from: usize, to: usize) -> anyhow::Result<()> {
    let mut keys = list(provider);
    anyhow::ensure!(from < keys.len() && to < keys.len(), "That key no longer exists.");
    let k = keys.remove(from);
    keys.insert(to, k);
    save_all(provider, &keys)
}

/// Remove every key for a provider.
pub fn delete(provider: &str) -> anyhow::Result<()> {
    let n = list(provider).len();
    for i in 0..n.max(1) {
        remove_entry(provider, i)?;
    }
    cache().lock().insert(provider.to_string(), vec![]);
    Ok(())
}

/// Masked hint like "sk-…a1b2" so the UI can tell keys apart.
pub fn mask(k: &str) -> String {
    let tail: String = k.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    let head: String = k.chars().take(3).collect();
    format!("{head}…{tail}")
}

/// Hints for every key, in order.
pub fn hints(provider: &str) -> Vec<String> {
    list(provider).iter().map(|k| mask(k)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_key_keeps_the_old_account_name() {
        assert_eq!(account("openrouter", 0), "openrouter");
        assert_eq!(account("openrouter", 1), "openrouter#2");
        assert_eq!(account("custom-work", 4), "custom-work#5");
    }

    #[test]
    fn cleaning_drops_blanks_and_duplicates() {
        let v = clean(&[" a ".into(), "".into(), "b".into(), "a".into()]);
        assert_eq!(v, ["a", "b"]);
    }

    #[test]
    fn mask_shows_head_and_tail() {
        assert_eq!(mask("sk-or-v1-abcdef1234"), "sk-…1234");
    }
}
