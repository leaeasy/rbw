use std::{
    collections::HashMap,
    io::{Cursor, Read as _},
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

const SUCCESS_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const FAILURE_TTL: Duration = Duration::from_secs(60 * 60);
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub server: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            server: "https://icons.bitwarden.net".into(),
        }
    }
}

// Only HTTP(S) website domains are sent to the icon service. Credentials,
// paths, query strings, IP addresses and non-web URIs are never included.
pub fn domain(uri: &str) -> Option<String> {
    let uri = uri.trim();
    if !uri.contains("://")
        && uri
            .split_once(':')
            .is_some_and(|(prefix, _)| !prefix.contains('.'))
    {
        return None;
    }
    let url = if uri.contains("://") {
        url::Url::parse(uri).ok()?
    } else {
        url::Url::parse(&format!("https://{uri}")).ok()?
    };
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    match url.host()? {
        url::Host::Domain(host) => {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            (host.contains('.')
                && !host.ends_with(".local")
                && host != "localhost")
                .then_some(host)
        }
        _ => None,
    }
}

struct Entry {
    image: Option<Arc<gpui::Image>>,
    expires: Option<Instant>, // None means a request is pending.
}

struct Request {
    domain: String,
    generation: u64,
}
struct Response {
    domain: String,
    generation: u64,
    bytes: Option<Vec<u8>>,
}

pub struct Cache {
    pub settings: Settings,
    entries: HashMap<String, Entry>,
    requests: mpsc::SyncSender<Request>,
    responses: mpsc::Receiver<Response>,
    generation: Arc<AtomicU64>,
    revision: u64,
}

impl gpui::Global for Cache {}

impl Cache {
    pub fn new(settings: Settings) -> Self {
        let (requests, receiver) = mpsc::sync_channel::<Request>(32);
        let receiver = Arc::new(Mutex::new(receiver));
        let (sender, responses) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let directory = rbw::dirs::db_file("", "")
            .parent()
            .unwrap()
            .join("favicons");
        for _ in 0..4 {
            let receiver = receiver.clone();
            let sender = sender.clone();
            let generation = generation.clone();
            let directory = directory.clone();
            let server = settings.server.clone();
            std::thread::spawn(move || {
                let client = reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(4))
                    .redirect(reqwest::redirect::Policy::limited(3))
                    .build()
                    .ok();
                loop {
                    let Ok(request) = receiver.lock().unwrap().recv() else {
                        break;
                    };
                    if request.generation
                        != generation.load(Ordering::Relaxed)
                    {
                        continue;
                    }
                    let bytes = cached_icon(
                        &directory,
                        &server,
                        &request.domain,
                        || {
                            download(
                                client.as_ref()?,
                                &server,
                                &request.domain,
                            )
                        },
                    );
                    if sender
                        .send(Response {
                            domain: request.domain,
                            generation: request.generation,
                            bytes,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        Self {
            settings,
            entries: HashMap::new(),
            requests,
            responses,
            generation,
            revision: 0,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.settings.enabled = enabled;
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.entries.clear();
        self.revision += 1;
    }

    pub fn poll(&mut self) -> u64 {
        while let Ok(response) = self.responses.try_recv() {
            if response.generation != self.generation.load(Ordering::Relaxed)
            {
                continue;
            }
            let ttl = if response.bytes.is_some() {
                SUCCESS_TTL
            } else {
                FAILURE_TTL
            };
            self.entries.insert(
                response.domain,
                Entry {
                    image: response.bytes.map(|bytes| {
                        Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            bytes,
                        ))
                    }),
                    expires: Some(Instant::now() + ttl),
                },
            );
            self.revision += 1;
        }
        self.revision
    }

    pub fn image(&mut self, domain: &str) -> Option<Arc<gpui::Image>> {
        if !self.settings.enabled {
            return None;
        }
        if let Some(entry) = self.entries.get(domain) {
            if entry.expires.is_none_or(|expires| expires > Instant::now()) {
                return entry.image.clone();
            }
        }
        if self
            .requests
            .try_send(Request {
                domain: domain.into(),
                generation: self.generation.load(Ordering::Relaxed),
            })
            .is_ok()
        {
            self.entries.insert(
                domain.into(),
                Entry {
                    image: None,
                    expires: None,
                },
            );
        }
        None
    }
}

fn icon_url(server: &str, domain: &str) -> Option<url::Url> {
    let mut url = url::Url::parse(server).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut()
        .ok()?
        .pop_if_empty()
        .push(domain)
        .push("icon.png");
    Some(url)
}

fn normalize(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(64, 64);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, image::ImageFormat::Png).ok()?;
    Some(output.into_inner())
}

fn download(
    client: &reqwest::blocking::Client,
    server: &str,
    domain: &str,
) -> Option<Vec<u8>> {
    let response = client
        .get(icon_url(server, domain)?)
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    if response.content_length().is_some_and(|len| len > MAX_BYTES) {
        return None;
    }
    let mut bytes = Vec::new();
    response.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    normalize(&bytes)
}

fn fresh(path: &Path, ttl: Duration) -> bool {
    path.metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age < ttl)
}

fn cached_icon(
    directory: &Path,
    server: &str,
    domain: &str,
    fetch: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let key = format!("{:x}", Sha256::digest(format!("{server}\n{domain}")));
    let image = directory.join(format!("{key}.png"));
    let failure = directory.join(format!("{key}.failed"));
    if fresh(&image, SUCCESS_TTL) {
        if let Some(bytes) = std::fs::read(&image)
            .ok()
            .filter(|bytes| bytes.len() as u64 <= MAX_BYTES)
            .and_then(|bytes| normalize(&bytes))
        {
            return Some(bytes);
        }
    }
    if fresh(&failure, FAILURE_TTL) {
        return None;
    }
    let bytes = fetch();
    let _ = write_cache(
        directory,
        if bytes.is_some() { &image } else { &failure },
        bytes.as_deref().unwrap_or_default(),
    );
    if bytes.is_some() {
        let _ = std::fs::remove_file(failure);
    }
    bytes
}

fn write_cache(
    directory: &Path,
    path: &Path,
    bytes: &[u8],
) -> std::io::Result<()> {
    use std::{
        io::Write as _,
        os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let temporary =
        path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(bytes)?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_only_website_domains() {
        assert_eq!(
            domain("https://user:secret@EXAMPLE.com:8443/login?q=private"),
            Some("example.com".into())
        );
        assert_eq!(domain("github.com/login"), Some("github.com".into()));
        assert_eq!(
            domain("https://例子.中国"),
            Some("xn--fsqu00a.xn--fiqs8s".into())
        );
        for uri in [
            "",
            "androidapp://com.example",
            "ftp://example.com",
            "mailto:user@example.com",
            "urn:example.com",
            "file:///etc/example.com",
            "http://127.0.0.1",
            "http://[::1]",
            "http://localhost",
            "https://vault.local",
        ] {
            assert_eq!(domain(uri), None, "{uri}");
        }
        assert_eq!(
            icon_url("https://icons.example/api/", "example.com")
                .unwrap()
                .as_str(),
            "https://icons.example/api/example.com/icon.png"
        );
    }

    #[test]
    fn caches_success_failure_and_separates_services() {
        let directory = tempfile::tempdir().unwrap();
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(16, 16)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = normalize(png.get_ref()).unwrap();
        assert_eq!(
            cached_icon(directory.path(), "server", "example.com", || Some(
                bytes.clone()
            )),
            Some(bytes.clone())
        );
        assert_eq!(
            cached_icon(
                directory.path(),
                "server",
                "example.com",
                || panic!("must use cache")
            ),
            Some(bytes)
        );
        assert!(cached_icon(
            directory.path(),
            "other",
            "example.com",
            || None
        )
        .is_none());
        assert!(cached_icon(
            directory.path(),
            "other",
            "example.com",
            || panic!("must cache failure")
        )
        .is_none());
        assert!(normalize(b"<html>not an image</html>").is_none());
        assert!(!fresh(&directory.path().join("missing"), SUCCESS_TTL));
        for entry in std::fs::read_dir(directory.path()).unwrap() {
            std::fs::File::options()
                .write(true)
                .open(entry.unwrap().path())
                .unwrap()
                .set_modified(
                    std::time::SystemTime::now()
                        - SUCCESS_TTL
                        - Duration::from_secs(1),
                )
                .unwrap();
        }
        let mut fetched = false;
        cached_icon(directory.path(), "other", "example.com", || {
            fetched = true;
            None
        });
        assert!(fetched, "expired failures should be retried");
        fetched = false;
        cached_icon(directory.path(), "server", "example.com", || {
            fetched = true;
            None
        });
        assert!(fetched, "expired images should be refreshed");
    }

    #[test]
    fn downloads_images_and_rejects_html_and_http_errors() {
        use std::{io::Write as _, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server =
            format!("http://{}/icons", listener.local_addr().unwrap());
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(16, 16)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let handle = std::thread::spawn(move || {
            for (status, bytes) in [
                ("200 OK", png.into_inner()),
                ("200 OK", b"<html>error</html>".to_vec()),
                ("404 Not Found", Vec::new()),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                loop {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                    if request.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                assert!(String::from_utf8(request).unwrap().starts_with(
                    "GET /icons/example.com/icon.png HTTP/1.1\r\n"
                ));
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
                stream.write_all(&bytes).unwrap();
            }
        });
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        assert!(download(&client, &server, "example.com").is_some());
        assert!(download(&client, &server, "example.com").is_none());
        assert!(download(&client, &server, "example.com").is_none());
        handle.join().unwrap();
    }
}
