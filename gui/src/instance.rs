//! Per-profile ownership and activation, acquired before initializing graphics.
use anyhow::{Context, Result};
use rustix::fs::{flock, FlockOperation};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub enum Start {
    Primary(Instance),
    Activated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    Main,
    Search,
}

pub struct Instance {
    // Never unlink the lock file: all contenders must lock the same inode.
    _lock: File,
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    listener: Option<JoinHandle<()>>,
    activations: Option<mpsc::Receiver<Activation>>,
}

impl Instance {
    pub fn take_activations(&mut self) -> mpsc::Receiver<Activation> {
        self.activations
            .take()
            .expect("activation receiver already taken")
    }
}

pub fn acquire(directory: &Path, activation: Activation) -> Result<Start> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .context("creating GUI runtime directory")?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join("gui.lock"))
        .context("opening GUI instance lock")?;
    let socket = directory.join("gui.socket");
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return start_primary(lock, socket).map(Start::Primary),
            Err(rustix::io::Errno::WOULDBLOCK) => {}
            Err(error) => return Err(error).context("locking GUI instance"),
        }
        // The owner can still be creating its socket. It acknowledges requests
        // independently of the UI thread, including during graphics startup.
        if let Ok(mut stream) = UnixStream::connect(&socket) {
            stream.set_read_timeout(Some(Duration::from_secs(1)))?;
            stream.set_write_timeout(Some(Duration::from_secs(1)))?;
            let command = match activation {
                Activation::Main => b'M',
                Activation::Search => b'S',
            };
            let mut ack = [0; 3];
            if stream.write_all(&[command]).is_ok()
                && stream.read_exact(&mut ack).is_ok()
                && &ack == b"ok\n"
            {
                return Ok(Start::Activated);
            }
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "已有 GUI 实例，但未能发送唤起请求；请检查正在运行的 rbw-gui"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn start_primary(lock: File, socket: PathBuf) -> Result<Instance> {
    match std::fs::symlink_metadata(&socket) {
        Ok(metadata) => {
            anyhow::ensure!(
                metadata.file_type().is_socket(),
                "GUI socket path is occupied by a non-socket file: {}",
                socket.display()
            );
            std::fs::remove_file(&socket)
                .context("removing stale GUI socket")?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("checking GUI socket"),
    }
    let listener = UnixListener::bind(&socket)
        .context("binding GUI activation socket")?;
    listener.set_nonblocking(true)?;
    let (tx, activations) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let worker = thread::spawn(move || {
        while !stopping.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream
                        .set_read_timeout(Some(Duration::from_millis(100)));
                    let _ = stream
                        .set_write_timeout(Some(Duration::from_millis(100)));
                    let mut command = [0];
                    let activation = match stream.read_exact(&mut command) {
                        Ok(()) if command[0] == b'S' => Activation::Search,
                        Ok(()) if command[0] == b'M' => Activation::Main,
                        // Older clients activate on connect, without a payload.
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::WouldBlock
                                    | std::io::ErrorKind::TimedOut
                                    | std::io::ErrorKind::UnexpectedEof
                            ) =>
                        {
                            Activation::Main
                        }
                        _ => continue,
                    };
                    if tx.send(activation).is_err() {
                        break;
                    }
                    let _ = stream.write_all(b"ok\n");
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock =>
                {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });
    Ok(Instance {
        _lock: lock,
        socket,
        stop,
        listener: Some(worker),
        activations: Some(activations),
    })
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.listener.take() {
            let _ = worker.join();
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_launch_activates_and_other_profiles_are_independent() {
        let directory = tempfile::tempdir().unwrap();
        let Start::Primary(first) =
            acquire(directory.path(), Activation::Main).unwrap()
        else {
            panic!()
        };
        assert!(matches!(
            acquire(directory.path(), Activation::Main).unwrap(),
            Start::Activated
        ));
        assert_eq!(
            first
                .activations
                .as_ref()
                .unwrap()
                .recv_timeout(Duration::from_secs(1))
                .unwrap(),
            Activation::Main
        );
        assert!(matches!(
            acquire(directory.path(), Activation::Search).unwrap(),
            Start::Activated
        ));
        assert_eq!(
            first
                .activations
                .as_ref()
                .unwrap()
                .recv_timeout(Duration::from_secs(1))
                .unwrap(),
            Activation::Search
        );
        assert!(matches!(
            acquire(
                &directory.path().join("other-profile"),
                Activation::Main
            )
            .unwrap(),
            Start::Primary(_)
        ));
        drop(first);
        assert!(!directory.path().join("gui.socket").exists());
        assert!(matches!(
            acquire(directory.path(), Activation::Main).unwrap(),
            Start::Primary(_)
        ));
    }

    #[test]
    fn recovers_stale_socket_but_preserves_other_files() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("gui.socket");
        drop(UnixListener::bind(&socket).unwrap());
        let Start::Primary(first) =
            acquire(directory.path(), Activation::Main).unwrap()
        else {
            panic!()
        };
        drop(first);
        std::fs::write(&socket, "keep this file").unwrap();
        assert!(acquire(directory.path(), Activation::Main).is_err());
        assert_eq!(
            std::fs::read_to_string(socket).unwrap(),
            "keep this file"
        );
    }

    #[test]
    fn concurrent_launches_elect_one_owner() {
        let directory = tempfile::tempdir().unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(4));
        let owners = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    let barrier = barrier.clone();
                    let path = directory.path();
                    scope.spawn(move || {
                        barrier.wait();
                        let outcome =
                            acquire(path, Activation::Main).unwrap();
                        let primary = matches!(outcome, Start::Primary(_));
                        barrier.wait(); // Keep the owner alive until everyone connected.
                        primary as usize
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .sum::<usize>()
        });
        assert_eq!(owners, 1);
    }
}
