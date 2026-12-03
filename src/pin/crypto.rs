#![cfg(feature = "pin")]
/*
This module implements cryptography operations relating to the PIN feature.

PIN cryptography: derive a key-encryption key (KEK) from a user PIN and wrap/unwrap the
per-profile data-encryption keys (DEKs).

# Overview
This module enables an optional low-entropy PIN to protect the locally-stored DEK material.
A KEK is derived using Argon2id from:
- the user PIN (may be absent),
- a device-local secret (`local_secret`) mixed in as an Argon2 "secret",
- a random salt,
- and caller-supplied Argon2 parameters.

The derived KEK (32 bytes) is then used with XChaCha20-Poly1305 to wrap (`encrypt_in_place`) the
DEK bytes (concatenated `enc_key || mac_key`). The AEAD additional authenticated data (AAD) is
a `context` string that binds the wrapped keys to the intended profile (and org, for org keys).

# Threat model / security properties
- Protects DEK material at rest against an attacker who reads storage but does not know the PIN.
- The `local_secret` strengthens the construction by device-binding the KDF input. Offline
  guessing is infeasible without this secret.
*/
use crate::error::{Error, Result};
use crate::locked::{Keys, Password, Vec};
use argon2::{
    password_hash::{rand_core::OsRng, SaltString},
    Argon2,
};
use std::collections::HashMap;

use chacha20poly1305::{
    aead::{AeadCore, Buffer, KeyInit},
    AeadInPlace, XChaCha20Poly1305, XNonce,
};
use rand::RngCore as _;
use serde::{Deserialize, Serialize};

pub const KEK_LEN: usize = 32;

/// The plain backend's machine-bound encrypted PIN and local secret. This is a
/// convenience feature, not a substitute for an OS keyring: the machine ID
/// and salt are stored or readable on the same host.
#[derive(Serialize, Deserialize, Clone)]
pub struct StoredPin {
    version: u8,
    #[serde(with = "base64")]
    salt: [u8; 16],
    #[serde(with = "base64")]
    nonce: [u8; 24],
    #[serde(with = "base64")]
    ciphertext: std::vec::Vec<u8>,
}

pub fn encrypt_stored_pin(
    pin: &Password,
    local_secret: &Vec,
) -> anyhow::Result<StoredPin> {
    let machine_id = machine_id()?;
    encrypt_stored_pin_with_id(pin, local_secret, machine_id.as_bytes())
}

fn encrypt_stored_pin_with_id(
    pin: &Password,
    local_secret: &Vec,
    machine_id: &[u8],
) -> anyhow::Result<StoredPin> {
    use chacha20poly1305::aead::AeadCore;
    use chacha20poly1305::KeyInit;

    anyhow::ensure!(
        local_secret.data().len() == 32,
        "invalid local secret length"
    );
    anyhow::ensure!(
        !pin.password().is_empty() && pin.password().len() <= 4000,
        "invalid PIN length"
    );

    let mut salt = [0; 16];
    OsRng.fill_bytes(&mut salt);
    let mut key = zeroize::Zeroizing::new([0; 32]);
    derive_stored_pin_key(machine_id, &salt, &mut key)?;
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_ref())?;
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let mut plaintext = Vec::new();
    plaintext.extend(local_secret.data().iter().copied());
    plaintext.extend(pin.password().iter().copied());
    cipher
        .encrypt_in_place(
            &nonce,
            stored_pin_context().as_bytes(),
            &mut plaintext,
        )
        .map_err(|_| anyhow::anyhow!("could not encrypt plain PIN"))?;
    Ok(StoredPin {
        version: 1,
        salt,
        nonce: nonce.into(),
        ciphertext: plaintext.data().to_vec(),
    })
}

pub fn decrypt_stored_pin(
    stored: &StoredPin,
) -> anyhow::Result<(Password, Vec)> {
    let machine_id = machine_id()?;
    decrypt_stored_pin_with_id(stored, machine_id.as_bytes())
}

fn decrypt_stored_pin_with_id(
    stored: &StoredPin,
    machine_id: &[u8],
) -> anyhow::Result<(Password, Vec)> {
    use chacha20poly1305::KeyInit;

    anyhow::ensure!(stored.version == 1, "unsupported plain PIN version");
    anyhow::ensure!(
        (49..=4048).contains(&stored.ciphertext.len()),
        "invalid plain PIN ciphertext length"
    );
    let mut key = zeroize::Zeroizing::new([0; 32]);
    derive_stored_pin_key(machine_id, &stored.salt, &mut key)?;
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_ref())?;
    let nonce = XNonce::from(stored.nonce);
    let mut plaintext = Vec::new();
    plaintext.extend(stored.ciphertext.iter().copied());
    cipher
        .decrypt_in_place(
            &nonce,
            stored_pin_context().as_bytes(),
            &mut plaintext,
        )
        .map_err(|_| anyhow::anyhow!("plain PIN authentication failed"))?;
    let mut secret = Vec::new();
    secret.extend(plaintext.data()[..32].iter().copied());
    let mut pin = Vec::new();
    pin.extend(plaintext.data()[32..].iter().copied());
    Ok((Password::new(pin), secret))
}

fn derive_stored_pin_key(
    machine_id: &[u8],
    salt: &[u8; 16],
    output: &mut [u8; 32],
) -> anyhow::Result<()> {
    anyhow::ensure!(!machine_id.is_empty(), "machine identifier is empty");
    let params = argon2::Params::new(8 * 1024, 2, 1, Some(32))
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let argon = Argon2::new_with_secret(
        machine_id,
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        params,
    )
    .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    argon
        .hash_password_into(b"rbw plain PIN", salt, output)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    Ok(())
}

fn machine_id() -> anyhow::Result<zeroize::Zeroizing<std::string::String>> {
    for path in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
        if let Ok(id) = std::fs::read_to_string(path) {
            let id = id.trim();
            if !id.is_empty() {
                return Ok(zeroize::Zeroizing::new(id.to_owned()));
            }
        }
    }
    // rbw's persistent device ID is a fallback on systems without the Linux
    // machine-id files. It binds the remembered PIN to this rbw installation.
    let id = std::fs::read_to_string(crate::dirs::device_id_file())?;
    anyhow::ensure!(!id.trim().is_empty(), "machine identifier is empty");
    Ok(zeroize::Zeroizing::new(id.trim().to_owned()))
}

fn stored_pin_context() -> String {
    format!("rbw-plain-pin|version=1|profile={}", crate::dirs::profile())
}

#[derive(Serialize, Deserialize, Clone)]
pub struct WrappedKey {
    #[serde(with = "base64")]
    wrapped_keys: std::vec::Vec<u8>,
    #[serde(with = "base64")]
    nonce: [u8; 24],
    // Bind the key to the correct profile
    context: String,
}

impl WrappedKey {
    pub fn bytes(&self) -> &[u8] {
        self.wrapped_keys.as_slice()
    }
    pub fn new(
        wrapped_keys: std::vec::Vec<u8>,
        nonce: XNonce,
        context: String,
    ) -> Self {
        Self {
            wrapped_keys,
            nonce: (*nonce.as_slice())
                .try_into()
                .expect("XNonce is defined to be 24 bytes"),
            context,
        }
    }
    fn nonce(&self) -> XNonce {
        (self.nonce).into()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Argon2Params {
    #[serde(rename = "argon2_memory")]
    pub memory: u32,
    #[serde(rename = "argon2_iterations")]
    pub iterations: u32,
    #[serde(rename = "argon2_parallelism")]
    pub parallelism: u32,
}

impl Argon2Params {
    pub fn new() -> Self {
        Self {
            memory: 64 * 1024,
            iterations: 3,
            parallelism: 4,
        }
    }
    pub fn to_params(&self) -> Result<argon2::Params> {
        argon2::Params::new(
            self.memory,
            self.iterations,
            self.parallelism,
            Some(KEK_LEN), // Size of the derived key
        )
        .map_err(|_| Error::Argon2)
    }
}

impl Default for Argon2Params {
    fn default() -> Self {
        Self::new()
    }
}

pub fn derive_kek_from_pin(
    pin: Option<&Password>,
    local_secret: &Vec,
    salt: &SaltString,
    kdf_params: &Argon2Params,
) -> Result<Vec> {
    let argon2_config = Argon2::new_with_secret(
        local_secret.data(),
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        kdf_params.to_params()?,
    )
    .map_err(|_| Error::Argon2)?;

    let mut pin_key = Vec::new();
    pin_key.extend(std::iter::repeat_n(0, KEK_LEN));

    Argon2::hash_password_into(
        &argon2_config,
        pin.as_ref().map_or(&[], |pin| pin.password()),
        salt.as_str().as_bytes(),
        pin_key.data_mut(),
    )
    .map_err(|_| Error::Argon2)?;

    Ok(pin_key)
}

fn wrap_single_key(
    cipher: &XChaCha20Poly1305,
    keys: &Keys,
    context: &String,
) -> Result<WrappedKey> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);

    let ciphertext = {
        let mut buf = Vec::new();
        buf.extend(keys.enc_key().iter().copied());
        buf.extend(keys.mac_key().iter().copied());

        cipher
            .encrypt_in_place(&nonce, context.as_bytes(), &mut buf)
            .map_err(|e| Error::PinError {
                message: e.to_string(),
            })?;

        buf.data().to_vec()
    };

    Ok(WrappedKey::new(ciphertext, nonce, context.to_owned()))
}
pub fn wrap_dek<S: ::std::hash::BuildHasher>(
    pin_key: &Vec,
    keys: &Keys,
    org_keys: &HashMap<String, Keys, S>,
) -> Result<(WrappedKey, HashMap<String, WrappedKey>)> {
    let cipher =
        XChaCha20Poly1305::new_from_slice(pin_key.data()).map_err(|_| {
            Error::PinError {
                message: "Kek has invalid length".to_string(),
            }
        })?;

    let context_string =
        format!("pin-wrapped-dek|profile={}", crate::dirs::profile());
    let wrapped_keys = wrap_single_key(&cipher, keys, &context_string)?;

    let wrapped_org_keys: HashMap<String, WrappedKey> = org_keys
        .iter()
        .map(|(org, k)| {
            let context_string_org =
                format!("{}|org={}", context_string.clone(), org.as_str());
            wrap_single_key(&cipher, k, &context_string_org)
                .map(|wk| (org.clone(), wk))
        })
        .collect::<std::result::Result<_, Error>>()?;

    Ok((wrapped_keys, wrapped_org_keys))
}

// Need to implement the below traits
// in order to decrypt in place (to not have to allocate secret to an insecure buffer)
impl AsRef<[u8]> for Vec {
    fn as_ref(&self) -> &[u8] {
        self.data()
    }
}

impl AsMut<[u8]> for Vec {
    fn as_mut(&mut self) -> &mut [u8] {
        self.data_mut()
    }
}
impl Buffer for Vec {
    fn extend_from_slice(
        &mut self,
        other: &[u8],
    ) -> chacha20poly1305::aead::Result<()> {
        self.extend(other.iter().copied());
        Ok(())
    }

    fn truncate(&mut self, len: usize) {
        self.truncate(len);
    }
}

fn unwrap_single_key(
    cipher: &XChaCha20Poly1305,
    wrapped_keys: &WrappedKey,
) -> Result<Keys> {
    let mut key = Vec::new();
    key.extend(wrapped_keys.bytes().to_vec().into_iter());

    cipher
        .decrypt_in_place(
            &wrapped_keys.nonce(),
            wrapped_keys.context.as_bytes(),
            &mut key,
        )
        .map_err(|_| Error::IncorrectPassword {
            message: "incorrect pin".to_string(),
        })?;

    Ok(Keys::new(key))
}

pub fn unwrap_dek<S: ::std::hash::BuildHasher>(
    pin_key: &Vec,
    wrapped_keys: &WrappedKey,
    wrapped_org_keys: &HashMap<String, WrappedKey, S>,
) -> Result<(Keys, HashMap<String, Keys>)> {
    let cipher =
        XChaCha20Poly1305::new_from_slice(pin_key.data()).map_err(|_| {
            Error::PinError {
            message:
                "invalid keylen; couldn't initialize chacha20poly1305 cipher"
                    .into(),
        }
        })?;

    let keys = unwrap_single_key(&cipher, wrapped_keys)?;

    let wrapped_org_keys: HashMap<String, Keys> = wrapped_org_keys
        .iter()
        .map(|(org, k)| {
            unwrap_single_key(&cipher, k).map(|wk| (org.clone(), wk))
        })
        .collect::<std::result::Result<_, Error>>()?;

    Ok((keys, wrapped_org_keys))
}

// Enables serde to (de)serialize with base64
mod base64 {
    use serde::{Deserialize, Serialize};
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer, T: AsRef<[u8]>>(
        v: &T,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let base64 = crate::base64::encode(v);
        String::serialize(&base64, s)
    }

    pub fn deserialize<'de, D, T>(d: D) -> Result<T, D::Error>
    where
        D: Deserializer<'de>,
        T: TryFrom<Vec<u8>>,
    {
        let base64 = String::deserialize(d)?;

        let bytes: Vec<u8> = crate::base64::decode(base64.as_bytes())
            .map_err(serde::de::Error::custom)?;

        T::try_from(bytes).map_err(|_e| {
            serde::de::Error::custom("Error deserializing pin state")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_vec(bytes: &[u8]) -> Vec {
        let mut vec = Vec::new();
        vec.extend(bytes.iter().copied());
        vec
    }

    fn concat_key_bytes(
        a: &[u8],
        b: &[u8],
    ) -> zeroize::Zeroizing<std::vec::Vec<u8>> {
        let mut out = zeroize::Zeroizing::new(std::vec::Vec::with_capacity(
            a.len() + b.len(),
        ));
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        out
    }

    #[test]
    fn pin_encrypt_decrypt() {
        let key_content = [b'0'; 64];
        let dek = Keys::new(create_vec(&key_content));

        let org_keys: HashMap<String, Keys> =
            [("test_corp".to_string(), dek.clone())]
                .into_iter()
                .collect();

        let pin = Password::new(create_vec(b"1234".as_ref()));
        let local_secret = create_vec([b'0'; 32].as_ref());
        let salt = SaltString::generate(&mut OsRng);
        let kdf_params = Argon2Params {
            memory: 128,
            iterations: 1,
            parallelism: 1,
        };
        let derived_kek = derive_kek_from_pin(
            Some(&pin),
            &local_secret,
            &salt,
            &kdf_params,
        )
        .unwrap();

        let (wrapped_dek, wrapped_org_keys) =
            wrap_dek(&derived_kek, &dek, &org_keys).unwrap();

        let (key_to_test, org_keys_to_test) =
            unwrap_dek(&derived_kek, &wrapped_dek, &wrapped_org_keys)
                .unwrap();

        let key_to_test_raw =
            concat_key_bytes(key_to_test.enc_key(), key_to_test.mac_key());
        assert_eq!(key_to_test_raw.as_slice(), &key_content);

        let key_to_test_raw2 = {
            let key = org_keys_to_test.get("test_corp").unwrap();
            concat_key_bytes(key.enc_key(), key.mac_key())
        };
        assert_eq!(key_to_test_raw2.as_slice(), &key_content)
    }

    #[test]
    fn plain_pin_is_authenticated_and_machine_bound() {
        let pin = Password::new(create_vec(b"1234"));
        let secret = create_vec(&[0x5a; 32]);
        let encrypted =
            encrypt_stored_pin_with_id(&pin, &secret, b"test-machine-id")
                .unwrap();
        let serialized = serde_json::to_string(&encrypted).unwrap();
        let mut encrypted: StoredPin =
            serde_json::from_str(&serialized).unwrap();
        assert_eq!(
            decrypt_stored_pin_with_id(&encrypted, b"test-machine-id")
                .unwrap()
                .0
                .password(),
            b"1234"
        );
        assert_eq!(
            decrypt_stored_pin_with_id(&encrypted, b"test-machine-id")
                .unwrap()
                .1
                .data(),
            secret.data()
        );
        let again =
            encrypt_stored_pin_with_id(&pin, &secret, b"test-machine-id")
                .unwrap();
        assert_ne!(again.salt, encrypted.salt);
        assert_ne!(again.nonce, encrypted.nonce);
        assert!(decrypt_stored_pin_with_id(&encrypted, b"another-machine")
            .is_err());
        encrypted.ciphertext[0] ^= 1;
        assert!(decrypt_stored_pin_with_id(&encrypted, b"test-machine-id")
            .is_err());
        encrypted.version = 2;
        assert!(decrypt_stored_pin_with_id(&encrypted, b"test-machine-id")
            .is_err());
    }
}
