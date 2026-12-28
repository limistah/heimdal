pub mod backup;

use std::path::Path;

pub const SECRET_NAME: &str = "bifrost";
/// Where the key being replaced is kept, so a mistake can be undone with
/// `heimdal secret get bifrost-previous`.
pub const PREVIOUS_NAME: &str = "bifrost-previous";

/// Parse a 64-character hex string into a 32-byte key.
pub fn parse_hex_key(s: &str) -> anyhow::Result<[u8; 32]> {
    let bytes = hex::decode(s.trim())
        .map_err(|_| anyhow::anyhow!("bifrost key must be 64 hex characters (got invalid hex)"))?;
    anyhow::ensure!(
        bytes.len() == 32,
        "bifrost key must be 32 bytes (64 hex chars), got {} bytes",
        bytes.len()
    );
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Ok(key)
}

/// Generate a random 32-byte key, store it in the OS keychain, and return the raw bytes.
pub fn generate(dotfiles_path: &Path) -> anyhow::Result<[u8; 32]> {
    let mut key = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut key);
    set(dotfiles_path, &hex::encode(key))?;
    Ok(key)
}

/// Load the bifrost key from the OS keychain.
pub fn load() -> anyhow::Result<[u8; 32]> {
    let hex = crate::secrets::get_secret(SECRET_NAME)?;
    parse_hex_key(&hex)
}

/// Fail if a key other than `new` is already stored (any key, for `None`).
pub fn ensure_replaceable(new: Option<&[u8; 32]>) -> anyhow::Result<()> {
    let Some(current) = crate::secrets::find_secret(SECRET_NAME)? else {
        return Ok(());
    };
    if let (Some(new), Ok(current)) = (new, parse_hex_key(&current)) {
        if *new == current {
            return Ok(());
        }
    }
    anyhow::bail!(
        "A bifrost key already exists, and history encrypted with it can't be read with a new \
         one. To change keys and keep your history, run `heimdal history rekey`. To replace the \
         key anyway, use --force."
    )
}

/// Store an existing key (provided as hex) in the OS keychain. A different key
/// already there is kept under `PREVIOUS_NAME`.
pub fn set(dotfiles_path: &Path, hex: &str) -> anyhow::Result<()> {
    let new = parse_hex_key(hex)?;
    if let Some(current) = crate::secrets::find_secret(SECRET_NAME)? {
        if parse_hex_key(&current).ok() != Some(new) {
            crate::secrets::store_in_keychain(PREVIOUS_NAME, &current)?;
        }
    }
    crate::secrets::set_secret(dotfiles_path, SECRET_NAME, hex.trim())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_hex_key() {
        let hex = "a".repeat(64);
        let key = parse_hex_key(&hex).unwrap();
        assert_eq!(key, [0xaa_u8; 32]);
    }

    #[test]
    fn parse_wrong_length_fails() {
        assert!(parse_hex_key("deadbeef").is_err());
    }

    #[test]
    fn parse_invalid_hex_fails() {
        assert!(parse_hex_key(&"g".repeat(64)).is_err());
    }
}
