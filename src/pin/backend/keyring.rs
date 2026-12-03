use crate::pin::backend::{BackendConfig, PinBackend};
use keyring::Entry;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub struct KeyringPinBackend;

#[derive(Serialize, Deserialize, Debug)]
pub struct KeyringConfig {}
impl BackendConfig for KeyringConfig {}

impl PinBackend for KeyringPinBackend {
    type Config = KeyringConfig;
    fn retrieve_local_secret(
        &self,
        _: &KeyringConfig,
    ) -> anyhow::Result<crate::locked::Vec> {
        let entry = Entry::new("rbw", crate::dirs::profile().as_str())?;
        let secret = entry.get_secret().map(Zeroizing::new)?;
        let local_secret = decode_local_secret(&secret)?;
        #[cfg(target_os = "linux")]
        if let Err(error) = update_kwallet_attributes(&entry) {
            log::warn!("couldn't update KWallet display attributes: {error}");
        }
        Ok(local_secret)
    }
    fn store_local_secret(
        &self,
        kek: &crate::locked::Vec,
        _: &KeyringConfig,
    ) -> anyhow::Result<()> {
        let entry = Entry::new("rbw", crate::dirs::profile().as_str())?;
        // keyring labels secrets as text/plain, including binary secrets.
        let encoded = Zeroizing::new(crate::base64::encode(kek.data()));
        entry.set_secret(encoded.as_bytes())?;
        #[cfg(target_os = "linux")]
        update_kwallet_attributes(&entry)?;
        Ok(())
    }

    fn clear_local_secret(&self) -> anyhow::Result<()> {
        let entry = Entry::new("rbw", crate::dirs::profile().as_str())?;
        entry
            .delete_credential()
            .map_err(|_| anyhow::anyhow!("Could not delete credential"))
    }
}

#[cfg(target_os = "linux")]
fn update_kwallet_attributes(entry: &Entry) -> keyring::Result<()> {
    // KWallet's compatibility API maps server/user to folder/entry names.
    // Keep the Secret Service identity (service/username) as `rbw` so existing
    // credentials are found, while migrating the KWallet-visible folder name.
    let profile = crate::dirs::profile();
    let attributes = std::collections::HashMap::from([
        ("server", "Bitwarden"),
        ("user", profile.as_str()),
        ("type", "plaintext"),
    ]);
    let existing = entry.get_attributes()?;
    if attributes.iter().any(|(key, value)| {
        existing.get(*key).map(String::as_str) != Some(*value)
    }) {
        entry.update_attributes(&attributes)?;
    }
    Ok(())
}

fn decode_local_secret(secret: &[u8]) -> anyhow::Result<crate::locked::Vec> {
    let mut local_secret = crate::locked::Vec::new();
    if secret.len() == 32 {
        // Earlier versions stored the 32-byte secret without encoding it.
        local_secret.extend(secret.iter().copied());
    } else {
        let decoded = Zeroizing::new(crate::base64::decode(secret)?);
        anyhow::ensure!(decoded.len() == 32, "invalid keyring secret length");
        local_secret.extend(decoded.iter().copied());
    }
    Ok(local_secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_secret_round_trip_as_text() {
        let secret = [0xff; 32];
        let encoded = crate::base64::encode(secret);
        assert!(encoded.is_ascii());
        let decoded = decode_local_secret(encoded.as_bytes()).unwrap();
        assert_eq!(decoded.data(), &secret);
    }

    #[test]
    fn reads_legacy_raw_secret() {
        let secret = [0xff; 32];
        assert_eq!(decode_local_secret(&secret).unwrap().data(), &secret);
    }

    #[test]
    fn rejects_invalid_encoded_secret() {
        assert!(decode_local_secret(b"invalid base64!").is_err());
        let encoded = crate::base64::encode([0xff; 16]);
        assert!(decode_local_secret(encoded.as_bytes()).is_err());
    }
}
