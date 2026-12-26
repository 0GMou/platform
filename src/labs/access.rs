//! How the learner gives access to the labs in their account of any cloud: a text to paste in the terminal
//! that the cloud has on its web, which prepares the account only for them, and the line that it answers.
//! The text carries the public part of a key that is made here, and the other one never leaves this
//! computer.

use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::rsa::{OAEP_SHA256_MGF1SHA256, OaepPrivateDecryptingKey, PrivateDecryptingKey};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::lab::mark;
use crate::error::{Code, Error, Result};
use crate::oci::signature::make_key;
use crate::paths::key;
use crate::system::keys::Secret;

/// Time that a cloud can take to know a new key and what it can do.
const PATIENCE: Duration = Duration::from_secs(3 * 60);
const PAUSE: Duration = Duration::from_secs(5);

pub struct Access {
    script: &'static str,
    /// The key that the last text has, until its answer comes.
    waiting: Mutex<Option<(Secret, String)>>,
}

impl Access {
    pub const fn new(script: &'static str) -> Self {
        Access {
            script,
            waiting: Mutex::new(None),
        }
    }

    fn waiting(&self) -> MutexGuard<'_, Option<(Secret, String)>> {
        self.waiting
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    /// The texts to paste: one prepares the account, and the other one leaves it as it was. `parts` are
    /// those that only this cloud has.
    pub fn scripts(&self, parts: &[(&str, String)]) -> Result<Value> {
        let mut waiting = self.waiting();
        let (_, public) = match &mut *waiting {
            Some(known) => known,
            none => none.insert(make_key()?),
        };
        let name = mark();
        let script = |action: &str| {
            let common = [
                ("@action@", action),
                ("@name@", name.trim_end_matches('-')),
                ("@mark@", &key(&[public])),
                ("@public@", public),
            ];
            let own = parts.iter().map(|(name, value)| (*name, value.as_str()));
            let all = common.into_iter().chain(own);
            all.fold(self.script.to_string(), |script, (name, value)| {
                script.replace(name, value)
            })
        };
        Ok(json!({ "prepare": script("prepare"), "remove": script("remove") }))
    }

    /// What the last text has answered, with these names, and the key that it had. The next text will have
    /// another one if `connect` admits it.
    pub fn enter<T>(
        &self,
        written: &Value,
        names: &[&str],
        connect: impl FnOnce(Value, Secret) -> Result<T>,
    ) -> Result<T> {
        let answer = read(written, names)?;
        let waiting = self.waiting().clone();
        let (secret, public) = waiting.ok_or_else(|| Error::new(Code::OldAnswer, "key"))?;
        if answer["mark"] != key(&[&public]).as_str() {
            return Err(Error::new(Code::OldAnswer, &answer["mark"]));
        }
        let mut settings = answer;
        if let Value::Object(settings) = &mut settings {
            settings.remove("mark");
        }
        let entered = connect(settings, secret)?;
        *self.waiting() = None;
        Ok(entered)
    }
}

fn read(written: &Value, names: &[&str]) -> Result<Value> {
    let invalid = || Error::new(Code::InvalidRequest, "answer");
    // The terminal can have cut it in several lines, and the learner can have copied more than it.
    let answer = written["answer"].as_str().unwrap_or_default();
    let answer = answer
        .split_once('{')
        .and_then(|(_, rest)| rest.split_once('}'));
    let answer = answer.ok_or_else(invalid)?.0.replace(['\n', '\r', ' '], "");
    let answer: Value = serde_json::from_str(&format!("{{{answer}}}")).map_err(|_| invalid())?;
    let mut settings = json!({ "mark": answer["mark"].as_str().unwrap_or_default() });
    for name in names {
        let value = answer[name].as_str().unwrap_or_default();
        let is_plain = |c: char| c.is_ascii_alphanumeric() || ".-_:+/=".contains(c);
        if value.is_empty() || !value.chars().all(is_plain) {
            return Err(invalid());
        }
        settings[name] = json!(value);
    }
    Ok(settings)
}

/// Opens what the text closed with the public part of the key.
pub fn open(secret: &Secret, closed: &str) -> Result<Secret> {
    let invalid = || Error::new(Code::InvalidRequest, "answer");
    let closed = STANDARD.decode(closed).map_err(|_| invalid())?;
    let key = STANDARD.decode(secret.reveal()).map_err(|_| invalid())?;
    let key = PrivateDecryptingKey::from_pkcs8(&key).map_err(|_| invalid())?;
    let key = OaepPrivateDecryptingKey::new(key).map_err(|_| invalid())?;
    let mut opened = vec![0; key.min_output_size()];
    let opened = key.decrypt(&OAEP_SHA256_MGF1SHA256, &closed, &mut opened, None);
    let opened = opened.map_err(|_| invalid())?;
    let opened = std::str::from_utf8(opened).map_err(|_| invalid())?;
    Ok(Secret::new(opened.to_string()))
}

/// Tries a key that has just been made, which the cloud can take a while to know.
pub fn insist<T>(recent: &[Code], connect: impl Fn() -> Result<T>) -> Result<T> {
    let start = Instant::now();
    loop {
        match connect() {
            Err(error) if recent.contains(&error.code) && start.elapsed() < PATIENCE => {
                thread::sleep(PAUSE);
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::rsa::{OaepPublicEncryptingKey, PublicEncryptingKey};

    use super::*;

    #[test]
    fn only_the_answer_of_the_last_text_is_admitted() {
        let access = Access::new(include_str!("../../guest/oci.sh"));
        let names = ["account", "user", "fingerprint", "region", "place"];
        let try_answer = |answer: &str| {
            let written = json!({ "answer": answer });
            let entered = access.enter(&written, &names, |settings, _| Ok(settings));
            entered.map_err(|error| error.code)
        };
        assert_eq!(try_answer(""), Err(Code::InvalidRequest));
        assert_eq!(
            try_answer("{\"account\": \"a\"}"),
            Err(Code::InvalidRequest)
        );
        let texts = access.scripts(&[]).unwrap();
        let prepare = texts["prepare"].as_str().unwrap();
        assert!(prepare.contains("BEGIN PUBLIC KEY"));
        assert_eq!(access.scripts(&[]).unwrap(), texts);
        let answer = |mark: &str| {
            let answer = json!({
                "account": "a", "user": "b", "fingerprint": "c:d", "region": "e-1", "place": "f",
                "mark": mark,
            });
            // As the terminal shows it.
            let answer = answer.to_string().replace("\"b\"", "\n\"b\"");
            format!("$ (\n> )\n{answer}\n$")
        };
        assert_eq!(try_answer(&answer("0123")), Err(Code::OldAnswer));
        let mark = prepare.split("\\\"mark\\\":\\\"").nth(1).unwrap();
        let mark = mark.split('\\').next().unwrap();
        let settings = try_answer(&answer(mark)).unwrap();
        assert_eq!(
            (&settings["user"], &settings["mark"]),
            (&json!("b"), &Value::Null)
        );
        // It is only good once.
        assert_eq!(try_answer(&answer(mark)), Err(Code::OldAnswer));
    }

    #[test]
    fn what_the_text_closes_is_only_opened_here() {
        let (secret, public) = make_key().unwrap();
        let public = public.lines().filter(|line| !line.starts_with('-'));
        let public = STANDARD.decode(public.collect::<String>()).unwrap();
        let public = PublicEncryptingKey::from_der(&public).unwrap();
        let public = OaepPublicEncryptingKey::new(public).unwrap();
        let mut closed = vec![0; public.ciphertext_size()];
        public
            .encrypt(&OAEP_SHA256_MGF1SHA256, b"a/key+", &mut closed, None)
            .unwrap();
        let closed = STANDARD.encode(closed);
        assert_eq!(open(&secret, &closed).unwrap().reveal(), "a/key+");
        let (other, _) = make_key().unwrap();
        assert!(open(&other, &closed).is_err() && open(&secret, "a").is_err());
    }
}
