//! How the learner gives access to the labs in their account: a text to paste in the terminal that Oracle
//! has on its web, which prepares a part of the account only for them, and what that text answers. The
//! key is made here, and only its public part leaves this computer.

use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use standard::certification::list;

use super::{Cloud, MACHINE, free, hold, text};
use crate::error::{Code, Error, Result};
use crate::labs::lab::mark;
use crate::oci::signature::{Signer, make_key};
use crate::oci::{IDENTITIES, Oci};
use crate::paths::key;
use crate::system::keys::Secret;

const SCRIPT: &str = include_str!("../../../guest/oci.sh");
/// Time that the cloud can take to know a new key and what it can do.
const PATIENCE: Duration = Duration::from_secs(3 * 60);
const PAUSE: Duration = Duration::from_secs(5);

/// The key that the last text has, until its answer comes.
static WAITING: Mutex<Option<(Secret, String)>> = Mutex::new(None);

/// The texts to paste: one prepares the account, and the other one leaves it as it was.
pub fn scripts() -> Result<Value> {
    let mut waiting = hold(&WAITING);
    let (_, public) = match &mut *waiting {
        Some(known) => known,
        none => none.insert(make_key()?),
    };
    let name = mark();
    let name = name.trim_end_matches('-');
    let script = |action: &str| {
        let script = SCRIPT.replace("@action@", action).replace("@name@", name);
        let script = script.replace("@mark@", &key(&[public]));
        let all = free::ALL;
        let script = [
            ("@processors@", all.processors),
            ("@memory@", all.memory_gib),
            ("@disk@", all.disk_gib),
            ("@copies@", all.copies),
        ]
        .iter()
        .fold(script, |script, (name, value)| {
            script.replace(name, &value.to_string())
        });
        script.replace("@public@", public)
    };
    Ok(json!({ "prepare": script("prepare"), "remove": script("remove") }))
}

/// Enters with what the text has answered, and returns what to keep.
pub fn try_settings(written: &Value) -> Result<(Value, Secret)> {
    let invalid = || Error::new(Code::InvalidRequest, "answer");
    let answer = text(written, "answer");
    // The terminal can have cut it in several lines, and the learner can have copied more than it.
    let answer = answer
        .split_once('{')
        .and_then(|(_, rest)| rest.split_once('}'));
    let answer = answer.ok_or_else(invalid)?.0.replace(['\n', '\r', ' '], "");
    let answer: Value = serde_json::from_str(&format!("{{{answer}}}")).map_err(|_| invalid())?;
    let mut settings = json!({});
    for name in ["account", "user", "fingerprint", "region", "place"] {
        let value = text(&answer, name);
        let is_plain = |c: char| c.is_ascii_alphanumeric() || ".-_:".contains(c);
        if value.is_empty() || !value.chars().all(is_plain) {
            return Err(invalid());
        }
        settings[name] = json!(value);
    }
    let waiting = hold(&WAITING).clone();
    let (secret, public) = waiting.ok_or_else(|| Error::new(Code::OldAnswer, "key"))?;
    if text(&answer, "mark") != key(&[&public]) {
        return Err(Error::new(Code::OldAnswer, text(&answer, "mark")));
    }
    let cloud = enter(&settings, &secret)?;
    let start = Instant::now();
    let recent = [Code::NoCloudAccess, Code::NoCloudPermission, Code::NoQuota];
    loop {
        match try_cloud(&cloud) {
            Err(error) if recent.contains(&error.code) && start.elapsed() < PATIENCE => {
                thread::sleep(PAUSE);
            }
            result => {
                result?;
                break;
            }
        }
    }
    // The next text will have another one.
    *hold(&WAITING) = None;
    Ok((settings, secret))
}

/// Everything that the labs will need to look at.
fn try_cloud(cloud: &Cloud) -> Result<()> {
    check(cloud)?;
    free::check_quotas(cloud)?;
    free::everything(cloud).map(drop)
}

/// Whether the key works, and in the right place.
pub fn check(cloud: &Cloud) -> Result<()> {
    let path = format!("/tenancies/{}/regionSubscriptions", cloud.account);
    let regions = cloud.oci.get(IDENTITIES, &path, &[])?;
    let mut regions = list(&regions).iter();
    // Only what is there is free.
    if !regions.any(|one| one["isHomeRegion"] == true && one["regionName"] == cloud.oci.region) {
        return Err(Error::new(Code::Cloud, &cloud.oci.region));
    }
    cloud.all(MACHINE, "").map(drop)
}

pub fn enter(settings: &Value, secret: &Secret) -> Result<Cloud> {
    let [account, user, fingerprint] =
        ["account", "user", "fingerprint"].map(|name| text(settings, name));
    let signer = Signer::new(format!("{account}/{user}/{fingerprint}"), secret)?;
    let endpoint = settings["endpoint"].as_str();
    Ok(Cloud {
        oci: Oci::new(signer, text(settings, "region"), endpoint),
        account: account.into(),
        place: text(settings, "place").into(),
        domains: OnceLock::new(),
        limits: free::Limits::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_of_the_last_text_is_admitted() {
        let try_answer = |answer: &str| {
            let error = try_settings(&json!({ "answer": answer })).unwrap_err();
            error.code
        };
        assert_eq!(try_answer(""), Code::InvalidRequest);
        assert_eq!(try_answer("{\"account\": \"a\"}"), Code::InvalidRequest);
        let texts = scripts().unwrap();
        let prepare = texts["prepare"].as_str().unwrap();
        assert!(prepare.contains("BEGIN PUBLIC KEY"));
        // Nothing is left to be written.
        let parts: Vec<_> = prepare.split('@').collect();
        let is_word = |part: &&str| part.chars().all(|c| c.is_ascii_lowercase());
        assert!(!parts[1..parts.len() - 1].iter().any(is_word));
        assert_eq!(scripts().unwrap(), texts);
        let old = json!({
            "account": "a", "user": "b", "fingerprint": "c:d", "region": "e-1", "place": "f",
            "mark": "0123",
        });
        // As the terminal shows it.
        let shown = format!(
            "$ (\n> )\n{}\n$",
            old.to_string().replace("\"b\"", "\n\"b\"")
        );
        assert_eq!(try_answer(&shown), Code::OldAnswer);
    }
}
