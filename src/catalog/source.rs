//! Where a catalog is: a public repository, any folder of the web, or a folder of this computer.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;
use std::{fs, net::IpAddr};

use standard::catalog::{CATALOG, INDEX};
use standard::diagnostic::Language;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::transport::DefaultConnector;

use crate::client::{InTurns, PATIENCE_TO_TRUST};
use crate::error::{Code, Error, Result};

const INDEX_LIMIT: u64 = 20 * 1024 * 1024;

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
    /// Reads the index. That of a folder is always made again, so its author needs no other tool.
    pub fn index(&self) -> Result<Vec<u8>> {
        match self {
            Source::Web(base) => {
                let index = download(&format!("{base}/{INDEX}"), INDEX_LIMIT)?;
                index.ok_or_else(|| Error::new(Code::NoCatalog, base))
            }
            Source::Folder(folder) => {
                let report = standard::catalog::read(folder);
                let problems = report.diagnostics.iter().filter(|found| found.is_error());
                let problems: Vec<_> = problems
                    .map(|found| found.display(Language::default()).to_string())
                    .collect();
                let index = report.index.map(String::into_bytes);
                index.ok_or_else(|| Error::new(Code::InvalidIndex, problems.join("\n")))
            }
        }
    }

    /// Reads a file of the catalog, up to a size.
    pub fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        match self {
            // The index announces it, so the catalog has changed since then.
            Source::Web(base) => download(&format!("{base}/{path}"), limit)?
                .ok_or_else(|| Error::new(Code::ChangedContent, path)),
            Source::Folder(folder) => {
                let file = folder.join(path);
                if fs::metadata(&file)?.len() > limit {
                    return Err(Error::new(Code::TooLarge, path));
                }
                Ok(fs::read(file)?)
            }
        }
    }
}

/// Opens a large file. Whoever reads it decides how long to wait.
pub fn stream(url: &str) -> Result<impl std::io::Read + use<>> {
    let agent = agent_for(url);
    let request = agent.get(url).config().timeout_global(None).build();
    let describe = |code, error: ureq::Error| Error::new(code, format!("{url}: {error}"));
    match request.call() {
        Ok(response) => Ok(response.into_body().into_reader()),
        Err(error @ ureq::Error::StatusCode(_)) => Err(describe(Code::Refused, error)),
        Err(error) => Err(describe(Code::Offline, error)),
    }
}

fn agent_for(url: &str) -> &'static Agent {
    match url.starts_with("https://") {
        true => &WEB,
        false => &THIS_COMPUTER,
    }
}

/// Downloads a file, or nothing if it does not exist.
pub fn download(url: &str, limit: u64) -> Result<Option<Vec<u8>>> {
    let describe = |code, error: ureq::Error| Error::new(code, format!("{url}: {error}"));
    let mut response = match agent_for(url).get(url).call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(error @ ureq::Error::StatusCode(_)) => return Err(describe(Code::Refused, error)),
        Err(error) => return Err(describe(Code::Offline, error)),
    };
    let body = response.body_mut().with_config().limit(limit).read_to_vec();
    body.map(Some).map_err(|error| match error {
        ureq::Error::BodyExceedsLimit(_) => describe(Code::TooLarge, error),
        _ => describe(Code::Offline, error),
    })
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
        .timeout_global(Some(Duration::from_secs(120)));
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
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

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
        let error = Source::Web(address).index().unwrap_err();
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
