//! Synchronous agent client shared by desktop frontends.
//!
//! Call these methods on a worker thread, never on a UI event thread.
use std::io::{BufRead as _, Write as _};

use anyhow::Context as _;

use crate::protocol::{Action, Environment, Request, Response};

#[derive(Clone)]
pub struct Client {
    environment: Environment,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Self {
            environment: Environment::new(
                std::env::var_os("RBW_TTY"),
                std::env::vars_os()
                    .filter(|(key, _)| {
                        crate::protocol::ENVIRONMENT_VARIABLES_OS
                            .contains(key)
                    })
                    .collect(),
            ),
        }
    }

    pub fn request(&self, action: Action) -> anyhow::Result<Response> {
        let stream = std::os::unix::net::UnixStream::connect(
            crate::dirs::socket_file(),
        )
        .context("无法连接 rbw-agent")?;
        self.request_over(stream, action)
    }

    fn request_over(
        &self,
        mut stream: std::os::unix::net::UnixStream,
        action: Action,
    ) -> anyhow::Result<Response> {
        stream.set_write_timeout(Some(std::time::Duration::from_secs(5)))?;
        let timeout = if matches!(action, Action::CheckLock | Action::Version)
        {
            5
        } else {
            300
        };
        stream.set_read_timeout(Some(std::time::Duration::from_secs(
            timeout,
        )))?;
        serde_json::to_writer(
            &mut stream,
            &Request::new(self.environment.clone(), action),
        )?;
        stream.write_all(b"\n")?;
        let mut line = zeroize::Zeroizing::new(String::new());
        std::io::BufReader::new(stream).read_line(&mut line)?;
        match serde_json::from_str(&line).context("无法读取 agent 响应")?
        {
            Response::Error { error } => anyhow::bail!("{error}"),
            response => Ok(response),
        }
    }

    pub fn simple(&self, action: Action) -> anyhow::Result<()> {
        match self.request(action)? {
            Response::Ack => Ok(()),
            _ => anyhow::bail!("agent 返回了非预期响应"),
        }
    }

    /// This check neither starts the agent nor extends its lock timeout.
    pub fn is_unlocked(&self) -> anyhow::Result<bool> {
        match self.request(Action::CheckLock) {
            Ok(Response::Ack) => Ok(true),
            Err(error) if error.to_string() == "agent is locked" => Ok(false),
            Err(error) => Err(error),
            _ => anyhow::bail!("agent 返回了非预期响应"),
        }
    }

    /// Prefer the agent distributed beside this executable over PATH.
    pub fn ensure_agent(&self) -> anyhow::Result<()> {
        crate::config::Config::validate()
            .context("请先通过 rbw config 配置账号")?;
        crate::dirs::make_all()?;
        let sibling = std::env::current_exe()?.with_file_name("rbw-agent");
        let program = std::env::var_os("RBW_AGENT").map_or_else(
            || {
                if sibling.is_file() {
                    sibling
                } else {
                    "rbw-agent".into()
                }
            },
            std::path::PathBuf::from,
        );
        let status = std::process::Command::new(program)
            .status()
            .context("无法启动 rbw-agent")?;
        anyhow::ensure!(
            status.success() || status.code() == Some(23),
            "rbw-agent 启动失败"
        );
        self.check_version()
    }

    pub fn check_version(&self) -> anyhow::Result<()> {
        match self.request(Action::Version)? {
            Response::Version { version }
                if version == crate::protocol::version() =>
            {
                Ok(())
            }
            _ => anyhow::bail!(
                "agent 版本不匹配，请停止旧 agent 并使用同一构建的 rbw-agent"
            ),
        }
    }

    pub fn unlock(&self) -> anyhow::Result<()> {
        self.ensure_agent()?;
        self.simple(Action::Login)?;
        self.simple(Action::Unlock)
    }

    pub fn decrypt(
        &self,
        cipherstring: &str,
        entry_key: Option<&str>,
        org_id: Option<&str>,
    ) -> anyhow::Result<zeroize::Zeroizing<String>> {
        match self.request(Action::Decrypt {
            cipherstring: cipherstring.to_owned(),
            entry_key: entry_key.map(str::to_owned),
            org_id: org_id.map(str::to_owned),
        })? {
            Response::Decrypt { plaintext } => {
                Ok(zeroize::Zeroizing::new(plaintext))
            }
            _ => anyhow::bail!("agent 返回了非预期响应"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchanges_newline_delimited_protocol_and_propagates_errors() {
        for (reply, success) in [
            ("{\"type\":\"Ack\"}\n", true),
            (
                "{\"type\":\"Error\",\"error\":\"agent is locked\"}\n",
                false,
            ),
        ] {
            let (client, server) =
                std::os::unix::net::UnixStream::pair().unwrap();
            let worker = std::thread::spawn(move || {
                let mut server = std::io::BufReader::new(server);
                let mut request = String::new();
                server.read_line(&mut request).unwrap();
                let request: Request =
                    serde_json::from_str(&request).unwrap();
                assert!(matches!(request.into_parts().0, Action::CheckLock));
                server.get_mut().write_all(reply.as_bytes()).unwrap();
            });
            let result =
                Client::new().request_over(client, Action::CheckLock);
            if success {
                assert!(matches!(result.unwrap(), Response::Ack));
            } else {
                assert_eq!(
                    result.unwrap_err().to_string(),
                    "agent is locked"
                );
            }
            worker.join().unwrap();
        }
    }
}
