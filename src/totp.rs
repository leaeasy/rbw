//! Local code generation; refreshing a code must not contact the agent.
use anyhow::Context as _;

pub struct Code {
    pub value: zeroize::Zeroizing<String>,
    pub remaining: u64,
    pub period: u64,
}

pub fn generate(secret: &str, now: u64) -> anyhow::Result<Code> {
    let mut algorithm = totp_rs::Algorithm::SHA1;
    let mut digits = 6;
    let mut period = 30;
    let mut encoded = zeroize::Zeroizing::new(secret.to_owned());
    if let Ok(uri) = url::Url::parse(secret) {
        match uri.scheme() {
            "steam" => {
                algorithm = totp_rs::Algorithm::Steam;
                digits = 5;
                encoded = zeroize::Zeroizing::new(
                    uri.host_str().context("验证码缺少密钥")?.to_owned(),
                );
            }
            "otpauth" => {
                anyhow::ensure!(
                    uri.host_str() == Some("totp"),
                    "仅支持 TOTP 验证码"
                );
                let params: std::collections::HashMap<_, _> =
                    uri.query_pairs().collect();
                *encoded = params
                    .get("secret")
                    .context("验证码缺少密钥")?
                    .to_string();
                if let Some(value) = params.get("digits") {
                    digits = value.parse()?;
                }
                if let Some(value) = params.get("period") {
                    period = value.parse()?;
                }
                if let Some(value) = params.get("algorithm") {
                    algorithm = match value.as_ref() {
                        "SHA1" => totp_rs::Algorithm::SHA1,
                        "SHA256" => totp_rs::Algorithm::SHA256,
                        "SHA512" => totp_rs::Algorithm::SHA512,
                        "STEAM" => totp_rs::Algorithm::Steam,
                        _ => anyhow::bail!("不支持的验证码算法"),
                    };
                }
            }
            _ => anyhow::bail!("不支持的验证码地址"),
        }
    }
    anyhow::ensure!((1..=86400).contains(&period), "验证码周期无效");
    anyhow::ensure!((5..=8).contains(&digits), "验证码位数无效");
    let encoded = zeroize::Zeroizing::new(
        encoded.trim().replace(' ', "").to_uppercase(),
    );
    let secret = base32::decode(
        base32::Alphabet::Rfc4648 { padding: false },
        &encoded,
    )
    .or_else(|| {
        base32::decode(base32::Alphabet::Rfc4648 { padding: true }, &encoded)
    })
    .context("验证码密钥不是有效的 Base32")?;
    anyhow::ensure!(!secret.is_empty(), "验证码密钥为空");
    let mut totp = if algorithm == totp_rs::Algorithm::Steam {
        period = 30;
        totp_rs::TOTP::new_steam(secret)
    } else {
        totp_rs::TOTP::new_unchecked(algorithm, digits, 1, period, secret)
    };
    let value = zeroize::Zeroizing::new(totp.generate(now));
    zeroize::Zeroize::zeroize(&mut totp.secret);
    Ok(Code {
        value,
        remaining: period - now % period,
        period,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn rfc6238_sha256_sha512_and_steam() {
        for (algorithm, secret, expected) in [
            ("SHA256", "12345678901234567890123456789012", "46119246"),
            ("SHA512", "1234567890123456789012345678901234567890123456789012345678901234", "90693936"),
        ] {
            let encoded = base32::encode(base32::Alphabet::Rfc4648 { padding: false }, secret.as_bytes());
            let uri = format!("otpauth://totp/test?secret={encoded}&algorithm={algorithm}&digits=8");
            assert_eq!(super::generate(&uri, 59).unwrap().value.as_str(), expected);
        }
        let seed = base32::encode(
            base32::Alphabet::Rfc4648 { padding: false },
            b"12345678901234567890",
        );
        let code = super::generate(&format!("steam://{seed}"), 60).unwrap();
        assert_eq!(code.value.len(), 5);
        assert_eq!(code.remaining, 30);
        assert_eq!(code.period, 30);
        assert!(super::generate(
            &format!("otpauth://hotp/test?secret={seed}"),
            60
        )
        .is_err());
        assert!(super::generate(
            &format!("otpauth://totp/test?secret={seed}&digits=9"),
            60
        )
        .is_err());
    }

    #[test]
    fn rfc6238_and_invalid_period() {
        let uri = "otpauth://totp/test?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=8";
        let code = super::generate(uri, 59).unwrap();
        assert_eq!(code.value.as_str(), "94287082");
        assert_eq!(code.remaining, 1);
        assert!(super::generate(&format!("{uri}&period=0"), 59).is_err());
        assert!(super::generate("steam://", 59).is_err());
    }
}
