#![cfg(feature = "pin")]

pub mod age;
pub mod keyring;
pub mod plain;

use crate::pin::backend::age::{AgeConfig, AgePinBackend};
use crate::pin::backend::keyring::{KeyringConfig, KeyringPinBackend};
use crate::pin::crypto::{Argon2Params, WrappedKey};
use anyhow::{anyhow, Context};
use argon2::password_hash::SaltString;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, clap::ValueEnum, Clone, Debug)]
pub enum Backend {
    Age,
    OSKeyring,
    Plain,
}

pub trait BackendConfig {}

pub trait PinBackend {
    type Config: BackendConfig;
    fn retrieve_local_secret(
        &self,
        config: &Self::Config,
    ) -> anyhow::Result<crate::locked::Vec>;

    fn store_local_secret(
        &self,
        kek: &crate::locked::Vec,
        config: &Self::Config,
    ) -> anyhow::Result<()>;

    fn clear_local_secret(&self) -> anyhow::Result<()>;
}

impl PinBackend for Backend {
    type Config = PinBackendConfig;
    fn retrieve_local_secret(
        &self,
        config: &PinBackendConfig,
    ) -> anyhow::Result<crate::locked::Vec> {
        match self {
            Self::Plain => plain::retrieve_local_secret(),
            Self::Age => {
                let config = config
                    .age
                    .as_ref()
                    .ok_or_else(|| anyhow!("age config not set"))?;
                AgePinBackend.retrieve_local_secret(config)
            }
            Self::OSKeyring => {
                let config = config
                    .keyring
                    .as_ref()
                    .ok_or_else(|| anyhow!("keyring config not set"))?;
                KeyringPinBackend.retrieve_local_secret(config)
            }
        }
    }

    fn store_local_secret(
        &self,
        kek: &crate::locked::Vec,
        config: &PinBackendConfig,
    ) -> anyhow::Result<()> {
        match self {
            // Plain stores both the PIN and local secret in the authenticated
            // state envelope, committed together by flow::register.
            Self::Plain => Ok(()),
            Self::Age => {
                let config = config
                    .age
                    .as_ref()
                    .ok_or_else(|| anyhow!("age config not set"))?;
                AgePinBackend.store_local_secret(kek, config)
            }
            Self::OSKeyring => {
                let config = config
                    .keyring
                    .as_ref()
                    .ok_or_else(|| anyhow!("keyring config not set"))?;
                KeyringPinBackend.store_local_secret(kek, config)
            }
        }
    }

    fn clear_local_secret(&self) -> anyhow::Result<()> {
        match self {
            Self::Plain => Ok(()),
            Self::Age => AgePinBackend.clear_local_secret(),
            Self::OSKeyring => KeyringPinBackend.clear_local_secret(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct PinBackendConfig {
    pub enable_pin: bool,
    #[serde(flatten)]
    pub kdf_params: Option<Argon2Params>,
    #[serde(flatten)]
    pub age: Option<AgeConfig>,
    #[serde(flatten)]
    pub keyring: Option<KeyringConfig>,
}

impl BackendConfig for PinBackendConfig {}

impl Default for PinBackendConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl PinBackendConfig {
    pub fn new() -> Self {
        Self {
            enable_pin: false,
            kdf_params: Some(Argon2Params::new()),
            age: Some(AgeConfig::new()),
            keyring: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct PinState {
    wrapped_keys: WrappedKey,
    wrapped_org_keys: HashMap<String, WrappedKey>,
    salt: String,
    kdf_params: Argon2Params,
    pub empty_pin: bool,
    pub backend: Backend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stored_pin: Option<crate::pin::crypto::StoredPin>,
}

impl PinState {
    pub fn new(
        wrapped_keys: WrappedKey,
        wrapped_org_keys: HashMap<String, WrappedKey>,
        salt: &SaltString,
        kdf_params: Argon2Params,
        empty_pin: bool,
        backend: Backend,
        stored_pin: Option<crate::pin::crypto::StoredPin>,
    ) -> anyhow::Result<Self> {
        let slf = Self {
            wrapped_keys,
            wrapped_org_keys,
            salt: salt.to_string(),
            kdf_params,
            empty_pin,
            backend,
            stored_pin,
        };
        Ok(slf)
    }

    pub fn stored_pin(&self) -> Option<&crate::pin::crypto::StoredPin> {
        self.stored_pin.as_ref()
    }

    pub fn unpack(
        &self,
    ) -> anyhow::Result<(
        WrappedKey,
        HashMap<String, WrappedKey>,
        SaltString,
        Argon2Params,
        bool,
        Backend,
    )> {
        Ok((
            self.wrapped_keys.clone(),
            self.wrapped_org_keys.clone(),
            {
                match SaltString::from_b64(self.salt.as_str()) {
                    Ok(salt) => salt,
                    Err(e) => {
                        anyhow::bail!("Error deserializing salt: {}", e)
                    }
                }
            },
            self.kdf_params.clone(),
            self.empty_pin,
            self.backend.clone(),
        ))
    }

    pub fn read_from_file(path: PathBuf) -> anyhow::Result<Self> {
        let file = std::fs::File::open(path)
            .context("Could not open pin state file")?;
        let reader = std::io::BufReader::new(file);
        serde_json::from_reader(reader).map_err(|e| anyhow!(e))
    }

    pub fn write_to_file(
        &self,
        path: &std::path::Path,
    ) -> anyhow::Result<()> {
        let parent = path.parent().context("PIN state path has no parent")?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
        let mut writer = std::io::BufWriter::new(file.as_file_mut());
        serde_json::to_writer(&mut writer, self)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        file.persist(path)?;
        std::fs::File::open(parent)?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_state_and_atomic_private_replacement() {
        let value = serde_json::json!({
            "wrapped_keys": {
                "wrapped_keys": crate::base64::encode([0; 80]),
                "nonce": crate::base64::encode([0; 24]),
                "context": "test"
            },
            "wrapped_org_keys": {},
            "salt": "c29tZXJhbmRvbXNhbHQ",
            "kdf_params": {
                "argon2_memory": 128,
                "argon2_iterations": 1,
                "argon2_parallelism": 1
            },
            "empty_pin": false,
            "backend": "OSKeyring"
        });
        let mut state: PinState = serde_json::from_value(value).unwrap();
        assert!(state.stored_pin().is_none());
        assert!(!serde_json::to_value(&state)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("stored_pin"));
        state.backend = Backend::Plain;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pin-state.json");
        std::fs::write(&path, "old contents").unwrap();
        std::fs::set_permissions(
            &path,
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        state.write_to_file(&path).unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(matches!(
            PinState::read_from_file(path).unwrap().backend,
            Backend::Plain
        ));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
