//! Read-only vault models. Secrets are decrypted only when opening details.
use anyhow::Context as _;
use zeroize::Zeroizing;

use crate::{client::Client, db::EntryData};

pub struct Item {
    pub encrypted: crate::db::Entry,
    pub name: Zeroizing<String>,
    pub username: Zeroizing<String>,
    pub folder: Zeroizing<String>,
    pub uris: Vec<Zeroizing<String>>,
}

impl Item {
    pub fn kind(&self) -> &'static str {
        match self.encrypted.data {
            EntryData::Login { .. } => "登录",
            EntryData::Card { .. } => "银行卡",
            EntryData::Identity { .. } => "身份",
            EntryData::SecureNote => "安全笔记",
            EntryData::SshKey { .. } => "SSH 密钥",
        }
    }

    pub fn matches(&self, query: &str, folder: Option<&str>) -> bool {
        if folder.is_some_and(|folder| folder != self.folder.as_str()) {
            return false;
        }
        let query = Zeroizing::new(query.to_lowercase());
        [&self.name, &self.username]
            .into_iter()
            .chain(self.uris.iter())
            .any(|value| {
                Zeroizing::new(value.to_lowercase()).contains(query.as_str())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_metadata_and_combines_exact_folder_filter() {
        let encrypted = serde_json::from_value(serde_json::json!({
            "id": "test", "name": "ciphertext", "data": "SecureNote", "fields": [],
            "history": [], "master_password_reprompt": 0
        })).unwrap();
        let item = Item {
            encrypted,
            name: Zeroizing::new("邮件账户".into()),
            username: Zeroizing::new("Alice".into()),
            folder: Zeroizing::new("工作".into()),
            uris: vec![Zeroizing::new("https://EXAMPLE.org".into())],
        };
        assert!(item.matches("邮件", None));
        assert!(item.matches("alice", Some("工作")));
        assert!(item.matches("example.ORG", None));
        assert!(!item.matches("alice", Some("个人")));
        assert!(!item.matches("ciphertext", None));
        assert!(item.matches("", None));
    }
}

pub struct Field {
    pub label: Zeroizing<String>,
    pub value: Zeroizing<String>,
    pub secret: bool,
    pub link: bool,
}

pub struct Details {
    pub fields: Vec<Field>,
    pub totp: Option<Zeroizing<String>>,
}

pub fn load(client: &Client) -> anyhow::Result<Vec<Item>> {
    client.check_version()?;
    anyhow::ensure!(client.is_unlocked()?, "agent is locked");
    let config = crate::config::Config::load()?;
    let email = config
        .email
        .as_deref()
        .context("请先通过 rbw config 配置邮箱")?;
    let db = crate::db::Db::load(&config.server_name(), email)
        .context("无法读取本地密码库，请先执行 rbw login 和 rbw sync")?;
    let mut items = Vec::with_capacity(db.entries.len());
    for encrypted in db.entries {
        let decrypt = |value: &str| {
            client.decrypt(
                value,
                encrypted.key.as_deref(),
                encrypted.org_id.as_deref(),
            )
        };
        let name = decrypt(&encrypted.name)?;
        let username = match &encrypted.data {
            EntryData::Login { username, .. }
            | EntryData::Identity { username, .. } => username
                .as_deref()
                .map(decrypt)
                .transpose()?
                .unwrap_or_default(),
            _ => Zeroizing::new(String::new()),
        };
        let folder = encrypted
            .folder
            .as_deref()
            .map(|folder| client.decrypt(folder, None, None))
            .transpose()?
            .unwrap_or_default();
        let uris = match &encrypted.data {
            EntryData::Login { uris, .. } => uris
                .iter()
                .map(|uri| decrypt(&uri.uri))
                .collect::<anyhow::Result<_>>()?,
            _ => Vec::new(),
        };
        items.push(Item {
            encrypted,
            name,
            username,
            folder,
            uris,
        });
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    anyhow::ensure!(client.is_unlocked()?, "agent is locked");
    Ok(items)
}

pub fn details(
    client: &Client,
    entry: &crate::db::Entry,
) -> anyhow::Result<Details> {
    anyhow::ensure!(client.is_unlocked()?, "agent is locked");
    let decrypt = |value: &str| {
        client.decrypt(value, entry.key.as_deref(), entry.org_id.as_deref())
    };
    let mut fields = Vec::new();
    let mut push = |label: &str,
                    value: Option<&str>,
                    secret: bool,
                    link: bool|
     -> anyhow::Result<()> {
        if let Some(value) = value {
            fields.push(Field {
                label: Zeroizing::new(label.to_owned()),
                value: decrypt(value)?,
                secret,
                link,
            });
        }
        Ok(())
    };
    let mut totp = None;
    match &entry.data {
        EntryData::Login {
            username,
            password,
            totp: seed,
            uris,
        } => {
            push("用户名", username.as_deref(), false, false)?;
            push("密码", password.as_deref(), true, false)?;
            for uri in uris {
                push("网站", Some(&uri.uri), false, true)?;
            }
            totp = seed.as_deref().map(decrypt).transpose()?;
        }
        EntryData::Card {
            cardholder_name,
            number,
            brand,
            exp_month,
            exp_year,
            code,
        } => {
            for (label, value, secret) in [
                ("持卡人", cardholder_name, false),
                ("卡号", number, true),
                ("品牌", brand, false),
                ("到期月份", exp_month, false),
                ("到期年份", exp_year, false),
                ("安全码", code, true),
            ] {
                push(label, value.as_deref(), secret, false)?;
            }
        }
        EntryData::Identity {
            title,
            first_name,
            middle_name,
            last_name,
            address1,
            address2,
            address3,
            city,
            state,
            postal_code,
            country,
            phone,
            email,
            ssn,
            license_number,
            passport_number,
            username,
        } => {
            for (label, value, secret) in [
                ("称谓", title, false),
                ("名字", first_name, false),
                ("中间名", middle_name, false),
                ("姓氏", last_name, false),
                ("地址 1", address1, false),
                ("地址 2", address2, false),
                ("地址 3", address3, false),
                ("城市", city, false),
                ("省份", state, false),
                ("邮编", postal_code, false),
                ("国家", country, false),
                ("电话", phone, false),
                ("邮箱", email, false),
                ("社会保障号", ssn, true),
                ("驾照号码", license_number, true),
                ("护照号码", passport_number, true),
                ("用户名", username, false),
            ] {
                push(label, value.as_deref(), secret, false)?;
            }
        }
        EntryData::SshKey {
            private_key,
            public_key,
            fingerprint,
        } => {
            push("私钥", private_key.as_deref(), true, false)?;
            push("公钥", public_key.as_deref(), false, false)?;
            push("指纹", fingerprint.as_deref(), false, false)?;
        }
        EntryData::SecureNote => {}
    }
    push("备注", entry.notes.as_deref(), false, false)?;
    for field in &entry.fields {
        if field.linked_id.is_some() {
            continue;
        }
        let label = field
            .name
            .as_deref()
            .map(decrypt)
            .transpose()?
            .unwrap_or_default();
        if let Some(value) = &field.value {
            fields.push(Field {
                label,
                value: decrypt(value)?,
                secret: field.ty == Some(crate::api::FieldType::Hidden),
                link: false,
            });
        }
    }
    anyhow::ensure!(client.is_unlocked()?, "agent is locked");
    Ok(Details { fields, totp })
}
