//! Where a catalog is: a public repository, any folder of the web, or a folder of this computer.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};
use std::{fs, net::IpAddr, thread};

use standard::catalog::{CATALOG, INDEX};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::transport::DefaultConnector;

use super::folder;
use crate::client::{InTurns, PATIENCE_TO_TRUST};
use crate::error::{Code, Error, Result};

const INDEX_LIMIT: u64 = 20 * 1024 * 1024;
/// The most that a server can be without sending anything. A file takes as long as the line needs.
const SILENCE: Duration = Duration::from_secs(30);

/// A connection that fails at once can work a moment later, and a certification needs one for each file: this is
/// what is waited before each other try.
const PAUSES: [Duration; 2] = [Duration::from_millis(200), Duration::from_secs(1)];
/// What takes longer to fail since the last that was heard is someone who does not answer, and asking again
/// would only be waiting again. A name that nobody resolves takes 10 seconds.
const AT_ONCE: Duration = Duration::from_secs(5);

/// Fails when whoever has asked for something no longer wants it.
pub type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Address in which the paths of the catalog start, without the last `/`.
    Web(String),
    Folder(PathBuf),
}

/// Reads what the learner writes. Returns the address to remember and where it leads.
pub fn parse(written: &str) -> Result<(String, Source)> {
    let written = written.trim();
    let invalid = || Error::new(Code::InvalidAddress, written);
    if Path::new(written).is_absolute() {
        let folder = std::path::absolute(written)?;
        let folder = folder.components().collect::<PathBuf>();
        if !folder.join(CATALOG).is_file() {
            return Err(Error::new(Code::NoCatalog, folder.join(CATALOG).display()));
        }
        let address = folder.to_str().ok_or_else(invalid)?.to_string();
        return Ok((address, Source::Folder(folder)));
    }
    let (scheme, rest) = written.split_once("://").unwrap_or(("https", written));
    let scheme = scheme.to_lowercase();
    let rest = rest.trim_end_matches('/');
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_lowercase();
    let allowed = scheme == "https" || (scheme == "http" && is_this_computer(&host));
    let plain = |text: &str| {
        !text.contains("..")
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._~/:[]%+@".contains(c))
    };
    let named = host.contains('.') || is_this_computer(&host);
    if !allowed || !named || host.contains('@') || !plain(&host) || !plain(path) {
        return Err(invalid());
    }
    let path = path.strip_suffix(".git").unwrap_or(path);
    let address = format!("{scheme}://{host}/{path}");
    let address = address.trim_end_matches('/').to_string();
    let base = match host.strip_prefix("www.").unwrap_or(&host) {
        "github.com" => github(path).ok_or_else(invalid)?,
        _ => address.clone(),
    };
    Ok((address, Source::Web(base)))
}

/// Files of a repository: `owner/name`, or `owner/name/tree/branch` for one of its branches.
fn github(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let (owner, name, branch) = match parts.as_slice() {
        [owner, name] => (owner, name, "HEAD".to_string()),
        [owner, name, "tree", branch @ ..] if !branch.is_empty() => (owner, name, branch.join("/")),
        _ => return None,
    };
    Some(format!(
        "https://raw.githubusercontent.com/{owner}/{name}/{branch}"
    ))
}

fn is_this_computer(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    name == "localhost" || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl Source {
    /// Reads the index. That of a folder can need another one, inside `staging`.
    pub fn index(&self, staging: &Path, check: Check) -> Result<Vec<u8>> {
        match self {
            Source::Web(base) => {
                let index = download(&format!("{base}/{INDEX}"), INDEX_LIMIT, check)?;
                index.ok_or_else(|| Error::new(Code::NoCatalog, base))
            }
            Source::Folder(root) => folder::index(root, staging),
        }
    }

    /// Reads a file of the catalog, up to a size.
    pub fn read(&self, path: &str, limit: u64, check: Check) -> Result<Vec<u8>> {
        match self {
            // The index announces it, so the catalog has changed since then.
            Source::Web(base) => download(&format!("{base}/{path}"), limit, check)?
                .ok_or_else(|| Error::new(Code::ChangedContent, path)),
            Source::Folder(folder) => {
                check()?;
                let file = folder.join(path);
                if fs::metadata(&file)?.len() > limit {
                    return Err(Error::new(Code::TooLarge, path));
                }
                Ok(fs::read(file)?)
            }
        }
    }
}

/// Opens a file, which has to exist.
pub fn stream(url: &str) -> Result<impl Read + use<>> {
    open(url)?.ok_or_else(|| Error::new(Code::Refused, format!("{url}: 404")))
}

/// Opens a file, or nothing if it does not exist.
fn open(url: &str) -> Result<Option<impl Read + use<>>> {
    let describe = |code, error: ureq::Error| Error::new(code, format!("{url}: {error}"));
    match agent_for(url).get(url).call() {
        Ok(response) => Ok(Some(response.into_body().into_reader())),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(error @ ureq::Error::StatusCode(_)) => Err(describe(Code::Refused, error)),
        Err(error) => Err(describe(Code::Offline, error)),
    }
}

/// Reads what is in a place, and gives it in pieces. The reading goes in its own thread, so that a server
/// that says nothing cannot prevent stopping.
pub fn pieces<T: Read>(
    place: &str,
    open: impl FnOnce(&str) -> Result<T> + Send + 'static,
    check: impl Fn() -> Result<()>,
    mut keep: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let (sender, receiver) = sync_channel::<Result<Vec<u8>>>(16);
    let place = place.to_string();
    thread::spawn(move || {
        let mut body = match open(&place) {
            Ok(body) => body,
            Err(error) => return drop(sender.send(Err(error))),
        };
        loop {
            let mut piece = vec![0; 256 * 1024];
            let message = match body.read(&mut piece) {
                Ok(0) => return,
                Ok(read) => {
                    piece.truncate(read);
                    Ok(piece)
                }
                Err(error) => Err(Error::new(Code::Offline, format!("{place}: {error}"))),
            };
            let failed = message.is_err();
            if sender.send(message).is_err() || failed {
                return;
            }
        }
    });
    loop {
        check()?;
        match receiver.recv_timeout(Duration::from_millis(500)) {
            Ok(piece) => keep(&piece?)?,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn agent_for(url: &str) -> &'static Agent {
    match url.starts_with("https://") {
        true => &WEB,
        false => &THIS_COMPUTER,
    }
}

/// Downloads a file, or nothing if it does not exist. It is tried again if the connection fails, unless
/// nobody answers.
pub fn download(url: &str, limit: u64, check: Check) -> Result<Option<Vec<u8>>> {
    for pause in PAUSES {
        let mut heard = Instant::now();
        match download_once(url, limit, check, &mut heard) {
            Err(error) if error.code == Code::Offline && heard.elapsed() < AT_ONCE => {
                check()?;
                thread::sleep(pause);
            }
            result => return result,
        }
    }
    download_once(url, limit, check, &mut Instant::now())
}

/// `heard` is when something of it has arrived for the last time.
fn download_once(
    url: &str,
    limit: u64,
    check: Check,
    heard: &mut Instant,
) -> Result<Option<Vec<u8>>> {
    let mut content = Vec::new();
    let known = |url: &str| open(url)?.ok_or_else(|| Error::new(Code::NotFound, url));
    let read = pieces(url, known, check, |piece| {
        *heard = Instant::now();
        content.extend_from_slice(piece);
        match content.len() as u64 > limit {
            true => Err(Error::new(
                Code::TooLarge,
                format!("{url}: more than {limit} B"),
            )),
            false => Ok(()),
        }
    });
    match read {
        Ok(()) => Ok(Some(content)),
        Err(error) if error.code == Code::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// A redirection can never leave HTTPS.
static WEB: LazyLock<Agent> = LazyLock::new(|| agent(true));

static THIS_COMPUTER: LazyLock<Agent> = LazyLock::new(|| agent(false));

fn agent(https_only: bool) -> Agent {
    // It fails when it is already installed, which is what matters.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let mut config = Agent::config_builder()
        .https_only(https_only)
        .tls_config(tls)
        .timeout_connect(Some(PATIENCE_TO_TRUST))
        .timeout_per_read(Some(SILENCE));
    if !https_only {
        config = config.proxy(None).max_redirects(0);
    }
    Agent::with_parts(
        config.build(),
        DefaultConnector::default(),
        InTurns::default(),
    )
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use super::*;

    fn web(written: &str) -> (String, String) {
        match parse(written).unwrap() {
            (address, Source::Web(base)) => (address, base),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn repositories_are_read_from_their_files() {
        let raw = "https://raw.githubusercontent.com/Owner/name";
        for written in [
            "https://github.com/Owner/name",
            " https://GitHub.com/Owner/name.git/ ",
            "github.com/Owner/name",
        ] {
            let expected = (
                "https://github.com/Owner/name".into(),
                format!("{raw}/HEAD"),
            );
            assert_eq!(web(written), expected, "{written}");
        }
        let (_, base) = web("https://github.com/Owner/name/tree/a/b");
        assert_eq!(base, format!("{raw}/a/b"));
    }

    #[test]
    fn any_folder_of_the_web_works() {
        let (address, base) = web("https://example.org/material/");
        assert_eq!(
            (address, base.as_str()),
            (base.clone(), "https://example.org/material")
        );
        web("http://127.0.0.1:8000");
        web("http://localhost:8000/one");
    }

    #[test]
    fn a_slow_line_is_not_a_silent_one() {
        for agent in [&WEB, &THIS_COMPUTER] {
            assert_eq!(agent.config().timeouts().global, None);
            assert_eq!(agent.config().timeout_per_read(), Some(SILENCE));
        }
    }

    #[test]
    fn a_connection_that_fails_is_tried_again() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        // Nothing the first time, half of it the second one, and then all.
        let answers = ["", "ab", "abcd"];
        let sender = thread::spawn(move || {
            for answer in answers {
                let mut stream = server.accept().unwrap().0;
                let _ = stream.read(&mut [0; 4096]);
                if !answer.is_empty() {
                    let head = "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(format!("{head}{answer}").as_bytes());
                }
            }
        });
        let read = || download(&address, 4, &|| Ok(()));
        assert_eq!(read().unwrap().unwrap(), b"abcd");
        sender.join().unwrap();
        // Nobody listens there any more.
        assert_eq!(read().unwrap_err().code, Code::Offline);
    }

    #[test]
    fn whoever_does_not_answer_is_not_asked_again() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let silent = thread::spawn(move || {
            let stream = server.accept().unwrap().0;
            thread::sleep(AT_ONCE + PAUSES[0]);
            drop(stream);
            server
        });
        let error = download(&address, 4, &|| Ok(())).unwrap_err();
        assert_eq!(error.code, Code::Offline);
        let server = silent.join().unwrap();
        server.set_nonblocking(true).unwrap();
        assert!(server.accept().is_err());
    }

    #[test]
    fn an_index_that_never_ends_is_refused() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let sender = thread::spawn(move || {
            let mut stream = server.accept().unwrap().0;
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            let piece = vec![b' '; 1024 * 1024];
            // It ends when nobody is listening.
            (0..=2 * INDEX_LIMIT / piece.len() as u64)
                .take_while(|_| stream.write_all(&piece).is_ok())
                .count()
        });
        let error = Source::Web(address)
            .index(Path::new(""), &|| Ok(()))
            .unwrap_err();
        assert_eq!(error.code, Code::TooLarge);
        assert!(sender.join().unwrap() as u64 <= 2 * INDEX_LIMIT / (1024 * 1024));
    }

    #[test]
    fn unsafe_addresses_are_rejected() {
        for written in [
            "",
            "material",
            "http://example.org/material",
            "http://127.0.0.1.example.org",
            "file:///etc",
            "ftp://example.org",
            "https://user@example.org",
            "https://example.org/../a",
            "https://example.org/a?b=c",
            "https://github.com/Owner",
            "https://github.com/Owner/name/issues",
        ] {
            let error = parse(written).expect_err(written);
            assert_eq!(error.code, Code::InvalidAddress, "{written}");
        }
    }
}
