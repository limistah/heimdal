use anyhow::Result;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const SERVICE_NAME: &str = "heimdal";

#[derive(Debug, Default, Serialize, Deserialize)]
struct SecretsManifest {
    names: Vec<String>,
}

fn manifest_path(dotfiles_path: &Path) -> PathBuf {
    dotfiles_path.join(".heimdal").join("secrets_manifest.json")
}

/// Load the list of secret names, decrypting it with the current bifrost key.
/// An encrypted list that can't be read is an error, never an empty list:
/// saving an "empty" list would wipe the real one.
fn load_manifest(dotfiles_path: &Path) -> Result<SecretsManifest> {
    read_manifest(dotfiles_path, crate::key::load().ok().as_ref())
}

fn read_manifest(dotfiles_path: &Path, bifrost: Option<&[u8; 32]>) -> Result<SecretsManifest> {
    let enc_path = manifest_path(dotfiles_path).with_extension("json.enc");
    if enc_path.exists() {
        let content = std::fs::read_to_string(&enc_path)?;
        // Older versions could write plaintext JSON to this path.
        if let Ok(m) = serde_json::from_str(content.trim()) {
            return Ok(m);
        }
        let bifrost = bifrost.ok_or_else(|| {
            anyhow::anyhow!("the secrets list is encrypted and no bifrost key is available")
        })?;
        let key = crate::crypto::kdf::manifest_key(bifrost);
        let blob = URL_SAFE_NO_PAD.decode(content.trim())?;
        return Ok(serde_json::from_slice(&crate::crypto::decrypt(
            &key, &blob,
        )?)?);
    }
    // Legacy plaintext path
    let plain_path = manifest_path(dotfiles_path);
    if plain_path.exists() {
        return Ok(serde_json::from_str(&std::fs::read_to_string(
            &plain_path,
        )?)?);
    }
    Ok(SecretsManifest::default())
}

fn save_manifest(dotfiles_path: &Path, manifest: &SecretsManifest) -> Result<()> {
    let path = manifest_path(dotfiles_path);
    crate::utils::ensure_parent_exists(&path)?;
    let json = serde_json::to_vec_pretty(manifest)?;
    match crate::key::load() {
        Ok(bifrost) => {
            // Bifrost available: encrypt and write to .json.enc, remove legacy plaintext.
            let key = crate::crypto::kdf::manifest_key(&bifrost);
            let blob = crate::crypto::encrypt(&key, &json)?;
            let content = URL_SAFE_NO_PAD.encode(&blob);
            let enc_path = path.with_extension("json.enc");
            crate::utils::atomic_write(&enc_path, content.as_bytes())?;
            if path.exists() {
                let _ = std::fs::remove_file(&path);
            }
        }
        Err(_) => {
            // No bifrost key: write plaintext to the legacy .json path.
            // Never write plaintext into .json.enc — that would be misleading.
            crate::utils::atomic_write(&path, &json)?;
        }
    }
    Ok(())
}

/// Write a value to the OS keychain without listing it in the manifest.
pub fn store_in_keychain(name: &str, value: &str) -> Result<()> {
    let key = format!("{}:{}", whoami::username(), name);
    keyring::Entry::new(SERVICE_NAME, &key)
        .and_then(|entry| entry.set_password(value))
        .map_err(|e| crate::error::HeimdallError::Secret(e.to_string()).into())
}

pub fn set_secret(dotfiles_path: &Path, name: &str, value: &str) -> Result<()> {
    // Read the list before storing: when `name` is the bifrost key itself, the
    // old key is what decrypts it.
    let before = load_manifest(dotfiles_path);
    store_in_keychain(name, value)?;

    let is_key = name == crate::key::SECRET_NAME;
    // On a new machine the key being stored is the one that unlocks the list.
    let after = if is_key {
        load_manifest(dotfiles_path)
    } else {
        Err(anyhow::anyhow!("unchanged"))
    };
    let already_encrypted_with_key = after.is_ok();
    let mut manifest = match after.or(before) {
        Ok(m) => m,
        Err(e) => {
            crate::utils::warning(&format!(
                "'{name}' was stored, but the list of secret names was left as it is: {e}"
            ));
            return Ok(());
        }
    };
    let is_new = !manifest.names.contains(&name.to_string());
    if is_new {
        manifest.names.push(name.to_string());
        manifest.names.sort();
    }
    // A replaced key also means re-encrypting the list with it.
    if is_new || (is_key && !already_encrypted_with_key) {
        save_manifest(dotfiles_path, &manifest)?;
    }
    Ok(())
}

/// `get_secret`, but a secret that doesn't exist is `None` rather than an
/// error, so callers can tell it from a locked or failing keychain.
pub fn find_secret(name: &str) -> Result<Option<String>> {
    let key = format!("{}:{}", whoami::username(), name);
    match keyring::Entry::new(SERVICE_NAME, &key).and_then(|entry| entry.get_password()) {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(crate::error::HeimdallError::Secret(format!(
            "Could not read secret '{name}' from the OS keychain: {e}"
        ))
        .into()),
    }
}

pub fn get_secret(name: &str) -> Result<String> {
    let key = format!("{}:{}", whoami::username(), name);
    let entry = keyring::Entry::new(SERVICE_NAME, &key)
        .map_err(|e| crate::error::HeimdallError::Secret(e.to_string()))?;
    entry.get_password().map_err(|e| match e {
        keyring::Error::NoEntry => crate::error::HeimdallError::Secret(format!(
            "Secret '{}' not found. Add it with: heimdal secret add {}",
            name, name
        ))
        .into(),
        other => crate::error::HeimdallError::Secret(format!(
            "Could not read secret '{}' from the OS keychain: {}",
            name, other
        ))
        .into(),
    })
}

pub fn delete_secret(dotfiles_path: &Path, name: &str) -> Result<()> {
    let key = format!("{}:{}", whoami::username(), name);
    let entry = keyring::Entry::new(SERVICE_NAME, &key)
        .map_err(|e| crate::error::HeimdallError::Secret(e.to_string()))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => {
            return Err(crate::error::HeimdallError::Secret(format!(
                "Could not remove secret '{}' from the OS keychain: {}",
                name, e
            ))
            .into());
        }
    }
    match load_manifest(dotfiles_path) {
        Ok(mut manifest) => {
            manifest.names.retain(|n| n != name);
            save_manifest(dotfiles_path, &manifest)?;
        }
        Err(e) => crate::utils::warning(&format!(
            "'{name}' was removed, but the list of secret names was left as it is: {e}"
        )),
    }
    Ok(())
}

pub fn list_secrets(dotfiles_path: &Path) -> Result<Vec<String>> {
    Ok(load_manifest(dotfiles_path)?.names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_manifest_is_an_error_not_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_manifest(dir.path(), None).unwrap().names.is_empty());

        let key = [1u8; 32];
        let enc = manifest_path(dir.path()).with_extension("json.enc");
        crate::utils::ensure_parent_exists(&enc).unwrap();
        let blob = crate::crypto::encrypt(
            &crate::crypto::kdf::manifest_key(&key),
            br#"{"names":["a"]}"#,
        )
        .unwrap();
        std::fs::write(&enc, URL_SAFE_NO_PAD.encode(blob)).unwrap();

        assert_eq!(read_manifest(dir.path(), Some(&key)).unwrap().names, ["a"]);
        assert!(read_manifest(dir.path(), Some(&[2u8; 32])).is_err());
        assert!(read_manifest(dir.path(), None).is_err());
    }
}
