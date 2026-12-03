//! Desktop lock notifications run independently of windows and the tray.
use std::{collections::HashMap, sync::mpsc, thread, time::Duration};

use zbus::{
    blocking::{Connection, MessageIterator, Proxy},
    message::{Message, Type},
    zvariant::{OwnedObjectPath, OwnedValue},
    MatchRule,
};

const LOGIN: &str = "org.freedesktop.login1";
const SESSION: &str = "org.freedesktop.login1.Session";

pub enum Event {
    Lock,
    Failed(String),
}

pub fn listen() -> mpsc::Receiver<Event> {
    let (events, rx) = mpsc::channel();
    // Coalesce notifications from logind and the desktop; agent I/O must not
    // prevent either bus listener from receiving further notifications.
    let (locks, requests) = mpsc::sync_channel(1);
    thread::spawn(move || {
        while requests.recv().is_ok() {
            if events.send(Event::Lock).is_err() {
                break;
            }
            if let Err(error) =
                rbw::client::Client::new().simple(rbw::protocol::Action::Lock)
            {
                let _ = events.send(Event::Failed(format!(
                    "系统锁屏后锁定密码库失败：{error:#}"
                )));
            }
        }
    });
    for (service, path) in [
        (
            "org.freedesktop.ScreenSaver",
            "/org/freedesktop/ScreenSaver",
        ),
        ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
        ("org.cinnamon.ScreenSaver", "/org/cinnamon/ScreenSaver"),
        ("org.mate.ScreenSaver", "/org/mate/ScreenSaver"),
    ] {
        let locks = locks.clone();
        thread::spawn(move || loop {
            let _ = desktop(service, path, &locks);
            thread::sleep(Duration::from_secs(5));
        });
    }
    thread::spawn(move || loop {
        let _ = logind(&locks);
        thread::sleep(Duration::from_secs(5));
    });
    rx
}

fn desktop(
    service: &str,
    path: &str,
    locks: &mpsc::SyncSender<()>,
) -> zbus::Result<()> {
    let connection = Connection::session()?;
    desktop_on(&connection, service, path, locks)
}

fn desktop_on(
    connection: &Connection,
    service: &str,
    path: &str,
    locks: &mpsc::SyncSender<()>,
) -> zbus::Result<()> {
    let proxy = Proxy::new(connection, service, path, service)?;
    let signals = proxy.receive_signal("ActiveChanged")?;
    // Subscribe first so a lock during startup cannot fall between the query
    // and the subscription. Also covers reconnecting while already locked.
    if proxy.call::<_, _, bool>("GetActive", &()).unwrap_or(false) {
        let _ = locks.try_send(());
    }
    for message in signals {
        if desktop_locked(&message) {
            let _ = locks.try_send(());
        }
    }
    Ok(())
}

fn logind(locks: &mpsc::SyncSender<()>) -> zbus::Result<()> {
    let connection = Connection::system()?;
    let manager = Proxy::new(
        &connection,
        LOGIN,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let path: OwnedObjectPath = manager
        .call("GetSessionByPID", &(std::process::id(),))
        .or_else(|_| manager.call("GetSession", &("auto",)))?;
    // Restrict to our own session: locking another user/TTY must not lock us.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(LOGIN)?
        .path(path.as_str())?
        .build();
    let signals =
        MessageIterator::for_match_rule(rule, &connection, Some(32))?;
    let session = Proxy::new(&connection, LOGIN, path.as_str(), SESSION)?;
    if session.get_property::<bool>("LockedHint").unwrap_or(false) {
        let _ = locks.try_send(());
    }
    for message in signals {
        if session_locked(&message?) {
            let _ = locks.try_send(());
        }
    }
    Ok(())
}

fn desktop_locked(message: &Message) -> bool {
    let header = message.header();
    header
        .member()
        .is_some_and(|member| member == "ActiveChanged")
        && message.body().deserialize::<bool>().unwrap_or(false)
}

fn session_locked(message: &Message) -> bool {
    let header = message.header();
    match (
        header.interface().map(|value| value.as_str()),
        header.member().map(|value| value.as_str()),
    ) {
        (Some(SESSION), Some("Lock")) => true,
        (Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged")) => {
            message
                .body()
                .deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                .is_ok_and(|(interface, changed, _)| {
                    interface == SESSION
                        && changed.get("LockedHint").is_some_and(|value| {
                            bool::try_from(value).unwrap_or(false)
                        })
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ScreenSaver(mpsc::Sender<()>);

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl ScreenSaver {
        fn get_active(&self) -> bool {
            let _ = self.0.send(());
            false
        }
    }

    #[test]
    fn receives_desktop_signals_on_a_private_bus() {
        use std::{
            io::BufRead as _,
            process::{Command, Stdio},
        };

        struct Bus(std::process::Child);
        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        // This bus has no connection to the real desktop or rbw-agent.
        let child = match Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!(
                    "skipping private bus test: dbus-daemon unavailable"
                );
                return;
            }
            Err(error) => panic!("starting private bus: {error}"),
        };
        let mut bus = Bus(child);
        let mut address = String::new();
        std::io::BufReader::new(bus.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let (ready, subscribed) = mpsc::channel();
        let service =
            zbus::blocking::connection::Builder::address(address.trim())
                .unwrap()
                .name("org.freedesktop.ScreenSaver")
                .unwrap()
                .serve_at("/org/freedesktop/ScreenSaver", ScreenSaver(ready))
                .unwrap()
                .build()
                .unwrap();
        let listener =
            zbus::blocking::connection::Builder::address(address.trim())
                .unwrap()
                .build()
                .unwrap();
        let connection = listener.clone();
        let (locks, requests) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            desktop_on(
                &connection,
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                &locks,
            )
        });
        subscribed.recv_timeout(Duration::from_secs(3)).unwrap();
        for active in [false, true] {
            service
                .emit_signal(
                    None::<&str>,
                    "/org/freedesktop/ScreenSaver",
                    "org.freedesktop.ScreenSaver",
                    "ActiveChanged",
                    &active,
                )
                .unwrap();
            if active {
                requests.recv_timeout(Duration::from_secs(3)).unwrap();
            } else {
                assert!(matches!(
                    requests.recv_timeout(Duration::from_millis(100)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ));
            }
        }
        listener.close().unwrap();
        let _ = worker.join().unwrap();
    }

    #[test]
    fn desktop_only_locks_on_active_notifications() {
        for active in [false, true] {
            let message = Message::signal(
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver",
                "ActiveChanged",
            )
            .unwrap()
            .build(&active)
            .unwrap();
            assert_eq!(desktop_locked(&message), active);
        }
    }

    #[test]
    fn logind_distinguishes_lock_unlock_and_other_properties() {
        for member in ["Lock", "Unlock"] {
            let message = Message::signal(
                "/org/freedesktop/login1/session/test",
                SESSION,
                member,
            )
            .unwrap()
            .build(&())
            .unwrap();
            assert_eq!(session_locked(&message), member == "Lock");
        }
        for (interface, property, active) in [
            (SESSION, "LockedHint", true),
            (SESSION, "LockedHint", false),
            (SESSION, "IdleHint", true),
            ("other.Interface", "LockedHint", true),
        ] {
            let changed =
                HashMap::from([(property, OwnedValue::from(active))]);
            let message = Message::signal(
                "/org/freedesktop/login1/session/test",
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
            )
            .unwrap()
            .build(&(interface, changed, Vec::<String>::new()))
            .unwrap();
            assert_eq!(
                session_locked(&message),
                interface == SESSION && property == "LockedHint" && active
            );
        }
    }
}
