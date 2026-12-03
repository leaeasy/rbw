#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Unconfigured,
    Locked,
    Unlocked,
    Syncing,
    Loading,
    Offline,
    Warning,
    Error,
}

impl Status {
    pub const ALL: [Self; 8] = [
        Self::Unconfigured,
        Self::Locked,
        Self::Unlocked,
        Self::Syncing,
        Self::Loading,
        Self::Offline,
        Self::Warning,
        Self::Error,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Unconfigured => "待配置",
            Self::Locked => "已锁定",
            Self::Unlocked => "正常可用",
            Self::Syncing => "正在同步",
            Self::Loading => "正在加载",
            Self::Offline => "离线",
            Self::Warning => "需要处理",
            Self::Error => "操作失败",
        }
    }

    pub fn svg(self) -> &'static str {
        match self {
            Self::Unconfigured => {
                include_str!("../assets/state-information.svg")
            }
            Self::Locked => include_str!("../assets/state-pause.svg"),
            Self::Unlocked => include_str!("../assets/state-ok.svg"),
            Self::Syncing => include_str!("../assets/state-sync.svg"),
            Self::Loading => include_str!("../assets/state-download.svg"),
            Self::Offline => include_str!("../assets/state-offline.svg"),
            Self::Warning => include_str!("../assets/state-warning.svg"),
            Self::Error => include_str!("../assets/state-error.svg"),
        }
    }

    pub fn resolve(
        configuration: Self,
        unlocked: bool,
        activity: Option<Self>,
    ) -> Self {
        if matches!(configuration, Self::Unconfigured | Self::Warning) {
            configuration
        } else {
            activity.unwrap_or(if unlocked {
                Self::Unlocked
            } else {
                Self::Locked
            })
        }
    }
}

pub fn configuration() -> Status {
    match rbw::config::Config::load() {
        Err(rbw::error::Error::LoadConfig { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            Status::Unconfigured
        }
        Ok(config)
            if config
                .email
                .as_ref()
                .is_none_or(|email| email.trim().is_empty()) =>
        {
            Status::Unconfigured
        }
        Ok(_) if rbw::config::Config::validate().is_ok() => Status::Locked,
        _ => Status::Warning,
    }
}

// The agent currently returns text errors. Recognize only specific evidence;
// an arbitrary failure or a cancelled prompt must not imply a network outage.
pub fn failure(message: &str) -> Option<Status> {
    let message = message.to_lowercase();
    if message.contains("pinentry cancelled") {
        None
    } else if [
        "api request unauthorized",
        "invalid_grant",
        "failed to find refresh token",
        "authentication expired",
    ]
    .iter()
    .any(|text| message.contains(text))
    {
        Some(Status::Warning)
    } else if [
        "network is unreachable",
        "no route to host",
        "dns error",
        "failed to lookup address",
        "connection refused",
        "connection timed out",
    ]
    .iter()
    .any(|text| message.contains(text))
        && !message.contains("agent")
        && !message.contains("socket")
    {
        Some(Status::Offline)
    } else {
        Some(Status::Error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transitions_and_conservative_errors() {
        assert_eq!(
            Status::resolve(Status::Unconfigured, true, Some(Status::Error)),
            Status::Unconfigured
        );
        assert_eq!(
            Status::resolve(Status::Warning, false, None),
            Status::Warning
        );
        assert_eq!(
            Status::resolve(Status::Locked, true, Some(Status::Offline)),
            Status::Offline
        );
        assert_eq!(
            Status::resolve(Status::Locked, false, None),
            Status::Locked
        );
        assert_eq!(
            Status::resolve(Status::Locked, true, None),
            Status::Unlocked
        );
        assert_eq!(failure("pinentry cancelled"), None);
        assert_eq!(
            failure("sync: network is unreachable"),
            Some(Status::Offline)
        );
        assert_eq!(
            failure("agent socket: connection refused"),
            Some(Status::Error)
        );
        assert_eq!(
            failure("api request unauthorized"),
            Some(Status::Warning)
        );
        assert_eq!(failure("could not decrypt"), Some(Status::Error));
    }
}
