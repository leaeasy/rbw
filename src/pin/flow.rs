#![cfg(feature = "pin")]
use crate::config::Config;
use crate::error::Error;
use crate::locked::{Keys, Password, Vec};
use crate::pin::backend::{Backend, PinBackend, PinState};
use crate::pin::crypto::Argon2Params;
use crate::{dirs, error, pin};
use anyhow::Context;
use argon2::password_hash::SaltString;
use rand::rngs::OsRng;
use rand::{CryptoRng, RngCore};
use std::collections::HashMap;

pub fn status() -> anyhow::Result<()> {
    let state_exists =
        std::fs::exists(dirs::pin_state_file()).is_ok_and(|b| b);

    let enabled_msg = format!("Pin enabled: {state_exists}");

    let mut backend_msg = String::new();
    if let Ok(pin_state) = load_pin_state() {
        let backend_name = match &pin_state.backend {
            Backend::Age => "age",
            Backend::OSKeyring => "keyring",
            Backend::Plain => "plain",
        };
        backend_msg.push_str(format!("Backend: {backend_name}").as_str());
        if matches!(pin_state.backend, Backend::Plain) {
            backend_msg.push_str("\nPIN recovery: machine-bound AEAD");
        }
    }
    let parts = [enabled_msg, backend_msg];
    let msg = parts.join("\n");
    println!("{msg}");
    Ok(())
}

pub fn unlock_with_pin(
    pin: Option<&Password>,
    pin_state: &PinState,
    config: &Config,
) -> error::Result<(Keys, HashMap<String, Keys>)> {
    let (wrapped_key, wrapped_org_keys, salt, kdf_params, _, backend) =
        pin_state.unpack().map_err(|_| Error::PinError {
            message: "couldn't deserialize pin state".into(),
        })?;

    let pin_config =
        config.pin_config.as_ref().ok_or_else(|| Error::PinError {
            message: "pin config not set".to_string(),
        })?;
    let local_secret = match backend {
        Backend::Plain => pin::backend::plain::retrieve_from_state(pin_state),
        _ => backend.retrieve_local_secret(pin_config),
    }
    .map_err(|e| Error::PinError {
        message: format!("couldn't retrieve local secret: {e}"),
    })?;

    let kek = pin::crypto::derive_kek_from_pin(
        pin,
        &local_secret,
        &salt,
        &kdf_params,
    )?;

    let (keys, org_keys) =
        pin::crypto::unwrap_dek(&kek, &wrapped_key, &wrapped_org_keys)?;

    Ok((keys, org_keys))
}

pub fn register<S: ::std::hash::BuildHasher>(
    keys: &Keys,
    org_keys: &HashMap<String, Keys, S>,
    pin: Option<&Password>,
    config: &mut Config,
    backend: Backend,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !matches!(backend, Backend::Plain)
            || pin.is_some_and(|pin| !pin.password().is_empty()),
        "plain backend requires a nonempty PIN"
    );
    let pin_config = config.pin_config.get_or_insert_with(Default::default);
    if matches!(backend, Backend::OSKeyring) {
        pin_config
            .keyring
            .get_or_insert(crate::pin::backend::keyring::KeyringConfig {});
    }

    let local_secret = generate_local_secret(OsRng);
    backend.store_local_secret(&local_secret, pin_config)?;

    let default_kdf_params = Argon2Params::new();
    let kdf_params = pin_config
        .kdf_params
        .as_ref()
        .unwrap_or(&default_kdf_params);

    let salt = SaltString::generate(&mut OsRng);
    let kek = pin::crypto::derive_kek_from_pin(
        pin,
        &local_secret,
        &salt,
        kdf_params,
    )?;

    let (wrapped_keys, wrapped_org_keys) =
        pin::crypto::wrap_dek(&kek, keys, org_keys)?;

    let stored_pin = if matches!(backend, Backend::Plain) {
        pin.map(|pin| {
            crate::pin::crypto::encrypt_stored_pin(pin, &local_secret)
        })
        .transpose()?
    } else {
        None
    };
    let state_to_save = PinState::new(
        wrapped_keys,
        wrapped_org_keys,
        &salt,
        kdf_params.clone(),
        pin.is_none(),
        backend,
        stored_pin,
    )?;

    state_to_save.write_to_file(&dirs::pin_state_file())?;

    pin_config.enable_pin = true;
    config.save().context("saving PIN configuration")?;

    Ok(())
}

pub fn clear() -> anyhow::Result<()> {
    // Try to clear the secret if we can read the state.
    if let Ok(state) = load_pin_state().context("reading pin state file") {
        state
            .backend
            .clear_local_secret()
            .context("clearing local secret")?;
    }

    match std::fs::remove_file(dirs::pin_state_file()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("removing pin state file"),
    }
}

pub fn empty_pin() -> bool {
    load_pin_state().map(|s| s.empty_pin).unwrap_or(false)
}

// simply generate 32 bytes
fn generate_local_secret<T: RngCore + CryptoRng>(mut rng: T) -> Vec {
    let mut buf = Vec::new();
    buf.extend(std::iter::repeat_n(0, 32));
    rng.fill_bytes(buf.data_mut());
    buf
}

pub fn load_pin_state() -> anyhow::Result<PinState> {
    let pin_state = PinState::read_from_file(dirs::pin_state_file())?;

    Ok(pin_state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(data: &[u8]) -> Vec {
        let mut value = Vec::new();
        value.extend(data.iter().copied());
        value
    }

    #[test]
    fn plain_state_recovers_pin_then_uses_existing_unlock_flow() {
        let pin = Password::new(bytes(b"2468"));
        let local_secret = bytes(&[0xa5; 32]);
        let keys = Keys::new(bytes(&[0x5a; 64]));
        let org_keys = HashMap::from([("org".to_owned(), keys.clone())]);
        let params = Argon2Params {
            memory: 128,
            iterations: 1,
            parallelism: 1,
        };
        let salt = SaltString::generate(&mut OsRng);
        let kek = pin::crypto::derive_kek_from_pin(
            Some(&pin),
            &local_secret,
            &salt,
            &params,
        )
        .unwrap();
        let (wrapped, wrapped_orgs) =
            pin::crypto::wrap_dek(&kek, &keys, &org_keys).unwrap();
        let stored =
            pin::crypto::encrypt_stored_pin(&pin, &local_secret).unwrap();
        let state = PinState::new(
            wrapped,
            wrapped_orgs,
            &salt,
            params,
            false,
            Backend::Plain,
            Some(stored),
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state.json");
        state.write_to_file(&path).unwrap();
        let state = PinState::read_from_file(path).unwrap();
        let (recovered, _) =
            pin::crypto::decrypt_stored_pin(state.stored_pin().unwrap())
                .unwrap();
        let (actual, orgs) =
            unlock_with_pin(Some(&recovered), &state, &Config::default())
                .unwrap();
        assert_eq!(actual.enc_key(), keys.enc_key());
        assert_eq!(actual.mac_key(), keys.mac_key());
        assert_eq!(orgs["org"].enc_key(), keys.enc_key());
        let wrong = Password::new(bytes(b"wrong"));
        assert!(unlock_with_pin(Some(&wrong), &state, &Config::default())
            .is_err());
        assert!(register(
            &keys,
            &org_keys,
            None,
            &mut Config::default(),
            Backend::Plain
        )
        .is_err());
    }
}
