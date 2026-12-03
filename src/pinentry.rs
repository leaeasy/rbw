use crate::prelude::*;

use std::convert::TryFrom as _;

use tokio::io::AsyncWriteExt as _;

pub async fn getpin(
    pinentry: &str,
    prompt: &str,
    desc: &str,
    err: Option<&str>,
    environment: &crate::protocol::Environment,
    grab: bool,
) -> Result<crate::locked::Password> {
    if pinentry != "auto" {
        return getpin_with_program(
            pinentry,
            prompt,
            desc,
            err,
            environment,
            grab,
            false,
        )
        .await;
    }

    let candidates = pinentry_candidates(environment)?;
    getpin_from_candidates(&candidates, prompt, desc, err, environment, grab)
        .await
}

async fn getpin_from_candidates(
    candidates: &[(&str, bool)],
    prompt: &str,
    desc: &str,
    err: Option<&str>,
    environment: &crate::protocol::Environment,
    grab: bool,
) -> Result<crate::locked::Password> {
    let mut last_error = None;
    for &(program, terminal) in candidates {
        match getpin_with_program(
            program,
            prompt,
            desc,
            err,
            environment,
            grab,
            terminal,
        )
        .await
        {
            Ok(value) => return Ok(value),
            Err(error) if can_retry_pinentry(&error) => {
                log::debug!("pinentry {program} unavailable: {error}");
                last_error = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
    Err(last_error.unwrap_or_else(|| Error::PinentryErrorMessage {
        error: "no usable pinentry program found".to_string(),
    }))
}

fn pinentry_candidates(
    environment: &crate::protocol::Environment,
) -> Result<Vec<(&'static str, bool)>> {
    let env_vars = environment.env_vars();
    let has_env = |name: &str| {
        env_vars
            .get(std::ffi::OsStr::new(name))
            .is_some_and(|value| !value.is_empty())
    };
    let has_tty = environment.tty().is_some_and(|tty| !tty.is_empty());
    let remote = has_env("SSH_CONNECTION") || has_env("SSH_TTY");
    let graphical = has_env("DISPLAY") || has_env("WAYLAND_DISPLAY");

    if has_tty && remote {
        return Ok(vec![("pinentry-curses", true), ("pinentry", true)]);
    }
    if graphical {
        let mut candidates =
            vec![("pinentry-qt", false), ("pinentry", false)];
        if has_tty {
            candidates.push(("pinentry-curses", true));
        }
        return Ok(candidates);
    }
    if has_tty {
        return Ok(vec![("pinentry-curses", true), ("pinentry", true)]);
    }
    Err(Error::PinentryErrorMessage {
        error: "pinentry=auto requires a graphical display or a terminal; \
                run from an interactive terminal or set RBW_TTY"
            .to_string(),
    })
}

fn can_retry_pinentry(error: &Error) -> bool {
    match error {
        Error::Spawn { source } => {
            source.kind() == std::io::ErrorKind::NotFound
        }
        Error::PinentryErrorMessage { error } => {
            let error = error.to_ascii_lowercase();
            [
                "cannot open display",
                "could not open display",
                "could not connect to display",
                "failed to connect to display",
            ]
            .iter()
            .any(|message| error.contains(message))
        }
        _ => false,
    }
}

async fn getpin_with_program(
    pinentry: &str,
    prompt: &str,
    desc: &str,
    err: Option<&str>,
    environment: &crate::protocol::Environment,
    grab: bool,
    terminal: bool,
) -> Result<crate::locked::Password> {
    let mut opts = tokio::process::Command::new(pinentry);
    opts.kill_on_drop(true);
    opts.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let mut args = vec!["--timeout".into(), "0".into()];
    if let Some(tty) = environment.tty() {
        args.extend(["--ttyname".into(), tty.into()]);
    }

    let env_vars = environment.env_vars();
    // Not all pinentry appear to respect the --display flag, so we also keep the environment
    // variable.
    if let Some(display) =
        env_vars.get(std::ffi::OsString::from("DISPLAY").as_os_str())
    {
        if !terminal {
            args.extend(["--display".into(), display.clone()]);
        }
    }
    if !grab {
        args.push("--no-global-grab".into());
    }
    opts.args(args);

    for env_var in &*crate::protocol::ENVIRONMENT_VARIABLES_OS {
        if let Some(val) = env_vars.get(env_var) {
            opts.env(env_var, val);
        } else {
            opts.env_remove(env_var);
        }
    }
    opts.envs(env_vars);
    if terminal {
        // Prevent the generic pinentry launcher from opening a remote GUI.
        for name in ["DISPLAY", "WAYLAND_DISPLAY", "QT_QPA_PLATFORM"] {
            opts.env_remove(name);
        }
    }

    let mut child = opts.spawn().map_err(|source| Error::Spawn { source })?;
    // unwrap is safe because we specified stdin as piped in the command opts
    // above
    let mut stdin = child.stdin.take().unwrap();

    let mut ncommands = 1;
    stdin
        .write_all(b"SETTITLE rbw\n")
        .await
        .map_err(|source| Error::WriteStdin { source })?;
    ncommands += 1;
    stdin
        .write_all(format!("SETPROMPT {prompt}\n").as_bytes())
        .await
        .map_err(|source| Error::WriteStdin { source })?;
    ncommands += 1;
    stdin
        .write_all(format!("SETDESC {desc}\n").as_bytes())
        .await
        .map_err(|source| Error::WriteStdin { source })?;
    ncommands += 1;
    if let Some(err) = err {
        stdin
            .write_all(format!("SETERROR {err}\n").as_bytes())
            .await
            .map_err(|source| Error::WriteStdin { source })?;
        ncommands += 1;
    }
    stdin
        .write_all(b"GETPIN\n")
        .await
        .map_err(|source| Error::WriteStdin { source })?;
    ncommands += 1;
    drop(stdin);

    let mut buf = crate::locked::Vec::new();
    buf.zero();
    // unwrap is safe because we specified stdout as piped in the command opts
    // above
    let len = read_password(
        ncommands,
        buf.data_mut(),
        child.stdout.as_mut().unwrap(),
    )
    .await?;
    buf.truncate(len);

    child
        .wait()
        .await
        .map_err(|source| Error::PinentryWait { source })?;

    Ok(crate::locked::Password::new(buf))
}

async fn read_password<R>(
    mut ncommands: u8,
    data: &mut [u8],
    mut r: R,
) -> Result<usize>
where
    R: tokio::io::AsyncRead + tokio::io::AsyncReadExt + Unpin + Send,
{
    let mut len = 0;
    loop {
        let nl = data.iter().take(len).position(|c| *c == b'\n');
        if let Some(nl) = nl {
            if data.starts_with(b"OK") {
                if ncommands == 1 {
                    len = 0;
                    break;
                }
                data.copy_within((nl + 1).., 0);
                len -= nl + 1;
                ncommands -= 1;
            } else if data.starts_with(b"D ") {
                data.copy_within(2..nl, 0);
                len = nl - 2;
                break;
            } else if data.starts_with(b"ERR ") {
                let line: Vec<u8> = data.iter().take(nl).copied().collect();
                let line = String::from_utf8(line).unwrap();
                let mut split = line.splitn(3, ' ');
                let _ = split.next(); // ERR
                let code = split.next();
                match code {
                    Some("83886179") => {
                        return Err(Error::PinentryCancelled);
                    }
                    Some(code) => {
                        if let Some(error) = split.next() {
                            return Err(Error::PinentryErrorMessage {
                                error: error.to_string(),
                            });
                        }
                        return Err(Error::PinentryErrorMessage {
                            error: format!("unknown error ({code})"),
                        });
                    }
                    None => {
                        return Err(Error::PinentryErrorMessage {
                            error: "unknown error".to_string(),
                        });
                    }
                }
            } else {
                return Err(Error::FailedToParsePinentry {
                    out: String::from_utf8_lossy(data).to_string(),
                });
            }
        } else {
            let bytes = r
                .read(&mut data[len..])
                .await
                .map_err(|source| Error::PinentryReadOutput { source })?;
            if bytes == 0 {
                return Err(Error::PinentryReadOutput {
                    source: std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "unexpected EOF",
                    ),
                });
            }
            len += bytes;
        }
    }

    len = percent_decode(&mut data[..len]);

    Ok(len)
}

// not using the percent-encoding crate because it doesn't provide a way to do
// this in-place, and we want the password to always live within the locked
// vec. should really move something like this into the percent-encoding crate
// at some point.
fn percent_decode(buf: &mut [u8]) -> usize {
    let mut read_idx = 0;
    let mut write_idx = 0;
    let len = buf.len();

    while read_idx < len {
        let mut c = buf[read_idx];

        if c == b'%' && read_idx + 2 < len {
            if let Some(h) = char::from(buf[read_idx + 1]).to_digit(16) {
                if let Some(l) = char::from(buf[read_idx + 2]).to_digit(16) {
                    // h and l were parsed from a single hex digit, so they
                    // must be in the range 0-15, so these unwraps are safe
                    c = u8::try_from(h).unwrap() * 0x10
                        + u8::try_from(l).unwrap();
                    read_idx += 2;
                }
            }
        }

        buf[write_idx] = c;
        read_idx += 1;
        write_idx += 1;
    }

    write_idx
}

#[cfg(test)]
mod auto_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn environment(
        tty: bool,
        vars: &[(&str, &str)],
    ) -> crate::protocol::Environment {
        crate::protocol::Environment::new(
            tty.then(|| "/dev/pts/1".into()),
            vars.iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        )
    }

    fn script(dir: &std::path::Path, name: &str, body: &str) -> String {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(
            &path,
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        path.to_str().unwrap().to_string()
    }

    #[test]
    fn selects_from_client_environment() {
        for display in ["DISPLAY", "WAYLAND_DISPLAY"] {
            let env = environment(true, &[(display, ":0")]);
            assert_eq!(
                pinentry_candidates(&env).unwrap(),
                vec![
                    ("pinentry-qt", false),
                    ("pinentry", false),
                    ("pinentry-curses", true),
                ]
            );
        }
        for ssh in ["SSH_CONNECTION", "SSH_TTY"] {
            let env =
                environment(true, &[(ssh, "remote"), ("DISPLAY", ":10")]);
            assert_eq!(
                pinentry_candidates(&env).unwrap(),
                vec![("pinentry-curses", true), ("pinentry", true)]
            );
        }
        assert_eq!(
            pinentry_candidates(&environment(true, &[("DISPLAY", "")]))
                .unwrap(),
            vec![("pinentry-curses", true), ("pinentry", true)]
        );
        assert_eq!(
            pinentry_candidates(&environment(false, &[("DISPLAY", ":0")]))
                .unwrap(),
            vec![("pinentry-qt", false), ("pinentry", false)]
        );
        assert!(pinentry_candidates(&environment(false, &[])).is_err());
    }

    #[tokio::test]
    async fn missing_program_falls_back_and_terminal_clears_display() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let terminal = script(
            dir.path(),
            "terminal",
            "cat >/dev/null\n\
             test -z \"${DISPLAY-}${WAYLAND_DISPLAY-}${QT_QPA_PLATFORM-}\" || exit 1\n\
             for arg do test \"$arg\" != --display || exit 1; done\n\
             printf 'D 1234\\n'",
        );
        let env = environment(
            true,
            &[
                ("DISPLAY", ":0"),
                ("WAYLAND_DISPLAY", "wayland-0"),
                ("QT_QPA_PLATFORM", "wayland"),
            ],
        );
        assert!(getpin_from_candidates(
            &[(missing.to_str().unwrap(), false), (&terminal, true)],
            "PIN",
            "Test",
            None,
            &env,
            true,
        )
        .await
        .is_ok());
    }

    #[tokio::test]
    async fn cancellation_does_not_run_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = script(
            dir.path(),
            "cancel",
            "cat >/dev/null\nprintf 'ERR 83886179 Operation cancelled\\n'",
        );
        let error = getpin_from_candidates(
            &[(&cancel, false), ("unused-fallback", true)],
            "PIN",
            "Test",
            None,
            &environment(true, &[]),
            true,
        )
        .await;
        assert!(matches!(error, Err(Error::PinentryCancelled)));
    }

    #[tokio::test]
    async fn explicit_program_does_not_require_auto_environment() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(
            dir.path(),
            "explicit",
            "cat >/dev/null\nprintf 'D 1234\\n'",
        );
        assert!(getpin(
            &program,
            "PIN",
            "Test",
            None,
            &environment(false, &[]),
            true,
        )
        .await
        .is_ok());
    }

    #[test]
    fn only_known_availability_errors_allow_retry() {
        assert!(can_retry_pinentry(&Error::PinentryErrorMessage {
            error: "cannot open display :0".into(),
        }));
        assert!(!can_retry_pinentry(&Error::PinentryCancelled));
        assert!(!can_retry_pinentry(&Error::Spawn {
            source: std::io::Error::from(
                std::io::ErrorKind::PermissionDenied
            ),
        }));
        assert!(!can_retry_pinentry(&Error::PinentryErrorMessage {
            error: "unexpected failure".into(),
        }));
    }
}

#[test]
fn test_read_password() {
    let good_inputs = &[
        (0, &b"D super secret password\n"[..]),
        (4, &b"OK\nOK\nOK\nD super secret password\nOK\n"[..]),
        (12, &b"OK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nD super secret password\nOK\n"[..]),
        (24, &b"OK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nOK\nD super secret password\nOK\n"[..]),
    ];
    for (ncommands, input) in good_inputs {
        let mut buf = [0; 64];
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let len = read_password(*ncommands, &mut buf, &input[..])
                .await
                .unwrap();
            assert_eq!(&buf[0..len], b"super secret password");
        });
    }

    let match_inputs = &[
        (&b"OK\nOK\nOK\nOK\n"[..], &b""[..]),
        (&b"D foo%25bar\n"[..], &b"foo%bar"[..]),
        (&b"D foo%0abar\n"[..], &b"foo\nbar"[..]),
        (&b"D foo%0Abar\n"[..], &b"foo\nbar"[..]),
        (&b"D foo%0Gbar\n"[..], &b"foo%0Gbar"[..]),
        (&b"D foo%0\n"[..], &b"foo%0"[..]),
        (&b"D foo%\n"[..], &b"foo%"[..]),
        (&b"D %25foo\n"[..], &b"%foo"[..]),
        (&b"D %25\n"[..], &b"%"[..]),
    ];

    for (input, output) in match_inputs {
        let mut buf = [0; 64];
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let len = read_password(4, &mut buf, &input[..]).await.unwrap();
            assert_eq!(&buf[0..len], &output[..]);
        });
    }
}
