//! How the learner gives access to the labs in their account: what to copy to its web, which prepares a
//! part of the account only for them, and what that web answers. The key is made here, and only its public
//! part leaves this computer.

use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codes::hexadecimal;
use md5::{Digest, Md5};
use serde_json::{Value, json};
use signatures::oracle::{Signer, make_key};
use standard::certification::list;

use super::{Cloud, MACHINE, free, hold, text};
use crate::error::{Code, Error, Result};
use crate::labs::lab::mark;
use crate::oci::{IDENTITIES, Oci};
use crate::system::keys::Secret;

/// Time that the cloud can take to know a new key. Those who automate it have seen minutes:
/// <https://github.com/lacework/terraform-oci-config/pull/31>
const KEY_PATIENCE: Duration = Duration::from_secs(5 * 60);
/// Time that it can take, once it knows it, to know what it can do.
const PATIENCE: Duration = Duration::from_secs(60);
/// Time that everything has to go on being accepted. In a real account it refused a new key again some
/// seconds after accepting it, as if not all of its servers knew it yet.
const STEADY: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_secs(5);
/// What the labs do in their part of the account.
const MANAGED: [&str; 3] = ["instance-family", "volume-family", "virtual-network-family"];
/// What they look at in the rest, to know what is taken and where everything is.
const SEEN: [&str; 3] = [
    "read resource-availability",
    "inspect compartments",
    "inspect tenancies",
];

/// The key that is being shown, until it works.
static WAITING: Mutex<Option<(Secret, String)>> = Mutex::new(None);

/// What everything that is prepared in the account is called.
fn name() -> String {
    mark().trim_end_matches('-').into()
}

/// What to copy in each step.
pub fn texts() -> Result<Value> {
    let mut waiting = hold(&WAITING);
    let (_, public) = match &mut *waiting {
        Some(known) => known,
        none => {
            let (secret, public) = make_key()?;
            none.insert((Secret::new(secret), public))
        }
    };
    let name = name();
    Ok(json!({
        "place": name,
        "quotas": free::quotas(&name).join("\n"),
        "group": name,
        // Some accounts do not admit a user without an address. This one belongs to nobody.
        "user": format!("{name}@example.com"),
        "policy": policy(&name).join("\n"),
        "key": public,
    }))
}

/// What the key can do, as the cloud writes it.
fn policy(name: &str) -> Vec<String> {
    let managed = MANAGED.map(|what| format!("manage {what} in compartment {name}"));
    let seen = SEEN.map(|what| format!("{what} in tenancy"));
    let all = managed.into_iter().chain(seen);
    all.map(|what| format!("Allow group {name} to {what}"))
        .collect()
}

/// How the cloud calls a public key.
fn fingerprint(public: &str) -> String {
    let content = public.lines().filter(|line| !line.starts_with('-'));
    let content = STANDARD.decode(content.collect::<String>());
    let digest = Md5::digest(content.unwrap_or_default());
    digest.map(|byte| hexadecimal(&[byte])).join(":")
}

/// Enters with what the web of the cloud shows when it receives the key, and returns what to keep.
pub fn try_settings(written: &Value) -> Result<(Value, Secret)> {
    try_settings_in(written, None)
}

/// The tests ask a server that behaves like the cloud.
pub fn try_settings_in(written: &Value, endpoint: Option<&str>) -> Result<(Value, Secret)> {
    let mut settings = read(text(written, "answer"))?;
    let waiting = hold(&WAITING).clone();
    let (secret, public) = waiting.ok_or_else(|| Error::new(Code::OldAnswer, "key"))?;
    if text(&settings, "fingerprint") != fingerprint(&public) {
        return Err(Error::new(Code::OldAnswer, text(&settings, "fingerprint")));
    }
    if let Some(endpoint) = endpoint {
        settings["endpoint"] = json!(endpoint);
    }
    let times = match endpoint {
        Some(_) => [PAUSE, PAUSE, Duration::ZERO],
        None => [KEY_PATIENCE, PATIENCE, STEADY],
    };
    settle(|| find(&mut settings, &secret), times, PAUSE)?;
    // The next one will be another.
    *hold(&WAITING) = None;
    Ok((settings, secret))
}

/// Tries something with a new key until it has been right for a while. `times` are how long the cloud can
/// take to know the key, how long to know what it can do, and how long it has to be right.
fn settle(
    mut attempt: impl FnMut() -> Result<()>,
    [key, rest, steady]: [Duration; 3],
    pause: Duration,
) -> Result<()> {
    let start = Instant::now();
    // Since when the key is accepted, and since when everything is right.
    let (mut known, mut right) = (start, None);
    loop {
        match attempt() {
            Ok(()) if right.get_or_insert_with(Instant::now).elapsed() >= steady => return Ok(()),
            Ok(()) => {}
            Err(error) => {
                right = None;
                let (since, most) = match error.code {
                    Code::NoCloudAccess => {
                        known = Instant::now();
                        (start, key)
                    }
                    Code::NoCloudPermission | Code::NoCloudPlace | Code::NoQuota => (known, rest),
                    _ => return Err(error),
                };
                if since.elapsed() >= most {
                    return Err(error);
                }
            }
        }
        thread::sleep(pause);
    }
}

/// Reads a file of settings of Oracle, with whatever else has been copied and although it is in one line.
fn read(answer: &str) -> Result<Value> {
    let parts = answer
        .split_whitespace()
        .filter_map(|part| part.split_once('='));
    let mut settings = json!({});
    for (name, called) in [
        ("account", "tenancy"),
        ("user", "user"),
        ("fingerprint", "fingerprint"),
        ("region", "region"),
    ] {
        let value = parts.clone().find(|(name, _)| *name == called);
        let value = value.map(|(_, value)| value).unwrap_or_default();
        let is_plain = |c: char| c.is_ascii_alphanumeric() || ".-_:".contains(c);
        if value.is_empty() || !value.chars().all(is_plain) {
            return Err(Error::new(Code::InvalidRequest, "answer"));
        }
        settings[name] = json!(value);
    }
    Ok(settings)
}

/// Looks for the part of the account that is for the labs, and at everything that they will need.
fn find(settings: &mut Value, secret: &Secret) -> Result<()> {
    // The web says the region that it shows, which can be another one.
    let home = home(&enter(settings, secret)?)?;
    settings["region"] = json!(home);
    let cloud = enter(settings, secret)?;
    let name = name();
    let fields = [("compartmentId", cloud.account.as_str()), ("name", &name)];
    let places = cloud.oci.all(IDENTITIES, "/compartments", &fields)?;
    let mut places = places.iter();
    let place = places.find(|place| super::state(place) == "ACTIVE");
    let place = place.ok_or_else(|| Error::new(Code::NoCloudPlace, &name))?;
    settings["place"] = json!(super::id(place)?);
    let cloud = enter(settings, secret)?;
    check(&cloud)?;
    free::check_quotas(&cloud)?;
    free::everything(&cloud).map(drop)
}

/// The main region of the account. Only what is there is free.
fn home(cloud: &Cloud) -> Result<String> {
    let path = format!("/tenancies/{}/regionSubscriptions", cloud.account);
    let regions = cloud.oci.get(IDENTITIES, &path, &[])?;
    let home = list(&regions)
        .iter()
        .find(|one| one["isHomeRegion"] == true);
    let home = home.and_then(|one| one["regionName"].as_str());
    home.map(str::to_string)
        .ok_or_else(|| Error::new(Code::Cloud, path))
}

/// Whether the key works, and in the right place.
pub fn check(cloud: &Cloud) -> Result<()> {
    if home(cloud)? != cloud.oci.region {
        return Err(Error::new(Code::Cloud, &cloud.oci.region));
    }
    cloud.all(MACHINE, "").map(drop)
}

pub fn enter(settings: &Value, secret: &Secret) -> Result<Cloud> {
    let [account, user, fingerprint] =
        ["account", "user", "fingerprint"].map(|name| text(settings, name));
    let signer = Signer::new(format!("{account}/{user}/{fingerprint}"), secret.reveal())?;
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
    fn only_the_key_that_is_shown_is_admitted() {
        let try_answer = |answer: &str| {
            let error = try_settings(&json!({ "answer": answer })).unwrap_err();
            error.code
        };
        assert_eq!(try_answer(""), Code::InvalidRequest);
        assert_eq!(try_answer("user=a\ntenancy=b"), Code::InvalidRequest);
        let shown = texts().unwrap();
        assert_eq!(texts().unwrap(), shown);
        // As the web shows it.
        let old = "[DEFAULT]\r\nuser=ocid1.user.oc1..a\r\nfingerprint=00:11\r\n\
            tenancy=ocid1.tenancy.oc1..b\r\nregion=eu-madrid-1\r\n\
            key_file=<path to your private keyfile> # TODO";
        assert_eq!(try_answer(old), Code::OldAnswer);
        assert_eq!(read(&old.replace("\r\n", " ")).unwrap(), read(old).unwrap());
        let read = read(old).unwrap();
        assert_eq!(read["account"], "ocid1.tenancy.oc1..b");
        assert_eq!(read["region"], "eu-madrid-1");
    }

    #[test]
    fn a_key_that_is_only_accepted_sometimes_has_to_settle() {
        let millis = Duration::from_millis;
        let settle = |answers: &[Option<Code>], times: [u64; 3]| {
            let (mut tries, mut refused) = (0, Instant::now());
            let attempt = || {
                tries += 1;
                match answers.get(tries - 1).copied().flatten() {
                    Some(code) => {
                        refused = Instant::now();
                        Err(Error::new(code, ""))
                    }
                    None => Ok(()),
                }
            };
            let result = super::settle(attempt, times.map(millis), millis(20));
            (result.map_err(|error| error.code), tries, refused.elapsed())
        };
        let refused = Some(Code::NoCloudAccess);
        let (result, tries, _) = settle(&[], [0, 0, 0]);
        assert_eq!((result, tries), (Ok(()), 1));
        // What was right before it was refused again does not count. How many tries fit in that time depends on
        // the computer.
        let (result, tries, since) = settle(&[refused, None, refused], [60_000, 0, 50]);
        assert!(result.is_ok() && tries >= 5, "{tries}");
        assert!(since >= millis(50), "{since:?}");
        assert_eq!(
            settle(&[refused], [0, 60_000, 0]).0,
            Err(Code::NoCloudAccess)
        );
        let lacks = Some(Code::NoCloudPermission);
        assert_eq!(
            settle(&[lacks], [60_000, 0, 0]).0,
            Err(Code::NoCloudPermission)
        );
        // Whatever else is said at once.
        let other = Some(Code::Unreachable);
        let (result, tries, _) = settle(&[other], [60_000; 3]);
        assert_eq!((result, tries), (Err(Code::Unreachable), 1));
    }

    /// As `openssl rsa -pubin -outform DER | openssl md5 -c` says it.
    #[test]
    fn a_key_is_called_as_the_cloud_does() {
        let public = "-----BEGIN PUBLIC KEY-----\n\
            MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEApbZ+SuAFNIIQOoZgqMJF\n\
            eh2iT/ABGUwaygYKV+93AIvbRAjvriQmx9TPwMRU46gFP9t7j6zfrYLSWdSHd7bw\n\
            5WjMCrCEATYaf4v7oKjbQ9VHJCx2jSo2N32VV0yILBKNVFHdCUdF6aiT8H7Qiyql\n\
            KJF8w6LMp5RCxh/CWrFrntZ3rLWwaCGkeiIJMdhHCgDIModg2KOqQ9jM9j50OqZK\n\
            w52tA4ekmF4CUz+E93VorQ8zefd+CuA8G0fQ1YSTVGL8281jOkIv7DwZvHiETG2e\n\
            EtT6NpSTtrcGAmMw2KDKFBT8m8R/0rcmOl/zNOaB/TMY6jsWsHlpuzPWuG/WdlDN\n\
            fwIDAQAB\n\
            -----END PUBLIC KEY-----";
        assert_eq!(
            fingerprint(public),
            "14:4b:44:a7:69:d5:66:2b:30:8f:ef:01:7a:e2:8e:1f"
        );
    }
}
