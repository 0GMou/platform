//! Whether there is a newer version of the application. It only says so: whoever installed it decides.

use std::sync::Arc;
use std::thread;

use serde_json::Value;

use crate::app::App;
use crate::catalog::index::is_newer;
use crate::catalog::source::download;
use crate::embedded::BRAND;
use crate::error::Result;
use crate::system::package;

/// The most that a page about a version can take.
const LIMIT: u64 = 4 * 1024 * 1024;
const OWN: &str = env!("CARGO_PKG_VERSION");

/// Where the last version is told, if the code of the brand is on GitHub. The Store updates its own.
pub fn address() -> Option<String> {
    let repository = BRAND["repository"].as_str()?;
    let name = repository.strip_prefix("https://github.com/")?;
    let address = format!("https://api.github.com/repos/{name}/releases/latest");
    package::family().is_none().then_some(address)
}

/// The last version, if it is newer than this one.
pub fn read(address: &str) -> Result<Option<String>> {
    // Nothing has been published yet.
    let Some(content) = download(address, LIMIT, &|| Ok(()))? else {
        return Ok(None);
    };
    let last: Value = serde_json::from_slice(&content)?;
    let version = last["tag_name"].as_str().unwrap_or_default();
    let version = version.trim_start_matches('v');
    Ok(is_newer(version, OWN).then(|| version.to_string()))
}

impl App {
    /// Looks for it in the background. Without internet it is not known, and nothing depends on it.
    pub fn look_for_news(self: &Arc<Self>, address: String) {
        let app = self.clone();
        thread::spawn(move || {
            if let Ok(Some(version)) = read(&address) {
                app.set_newer(version);
            }
        });
    }
}
