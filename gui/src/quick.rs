use rbw::{db::EntryData, vault::Item};

pub fn ready(query: &str) -> bool {
    query.trim().chars().count() >= 2
}

pub fn candidates(items: &[Item], query: &str) -> Vec<usize> {
    if !ready(query) {
        return Vec::new();
    }
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            matches!(
                &item.encrypted.data,
                EntryData::Login {
                    password: Some(_),
                    ..
                }
            ) && item.matches(query.trim(), None)
        })
        .map(|(index, _)| index)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroize::Zeroizing;

    #[test]
    fn threshold_counts_characters_and_only_offers_logins_with_passwords() {
        assert!(!ready(" 中 "));
        assert!(ready(" 中文 "));
        let make = |data| Item {
            encrypted: serde_json::from_value(serde_json::json!({
                "id": "test", "name": "encrypted", "data": data,
                "fields": [], "history": [], "master_password_reprompt": 0
            }))
            .unwrap(),
            name: Zeroizing::new("中文邮箱".into()),
            username: Zeroizing::new("Alice".into()),
            folder: Zeroizing::new(String::new()),
            uris: vec![],
        };
        let items = vec![
            make(
                serde_json::json!({"Login": {"password": "encrypted", "uris": []}}),
            ),
            make(serde_json::json!({"Login": {"uris": []}})),
            make(serde_json::json!("SecureNote")),
        ];
        assert!(candidates(&items, "中").is_empty());
        assert_eq!(candidates(&items, " 中文 "), vec![0]);
        assert_eq!(candidates(&items, "AL"), vec![0]);
        assert!(candidates(&items, "missing").is_empty());
    }
}
