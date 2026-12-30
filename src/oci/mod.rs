//! Asks the cloud of Oracle, with the key of the learner. Only the application does it: neither the
//! certifications nor the machines receive the key.

use std::time::{Duration, Instant};
use std::{fmt, thread};

use codes::{form, hexadecimal};
use serde_json::{Value, json};
use signatures::moment;
use signatures::oracle::{self, Signer};
use ureq::Agent;
use ureq::http::Request;

use crate::client::{self, Trust};
use crate::error::{Code, Error, Result};
use crate::paths::{now, random_bytes};

const PATIENCE: Duration = Duration::from_secs(60);
/// How long it goes on asking when the answer is to ask later.
const INSISTENCE: Duration = Duration::from_secs(60);
const FIRST_PAUSE: Duration = Duration::from_millis(500);
/// The most that some lists give at once.
const PAGE: &str = "100";
/// How it says that something does not exist, or that it cannot be looked at.
const MISSING: &str = "NotAuthorizedOrNotFound";
const NO_ROOM: &str = "Out of host capacity";
/// Of what is refused because of what each thing is, and not of how it is now.
const NEVER: [&str; 2] = [
    "can only be attached to",
    "in Stopped state, when it was expected to be in Running state",
];

/// Who answers, by the start of its address, and the version of its questions.
#[derive(Clone, Copy)]
pub struct Service {
    host: &'static str,
    version: &'static str,
}

/// Machines, disks and networks.
pub const CORE: Service = Service {
    host: "iaas.{}.oraclecloud.com",
    version: "20160918",
};
pub const IDENTITIES: Service = Service {
    host: "identity.{}.oci.oraclecloud.com",
    version: "20160918",
};
pub const LIMITS: Service = Service {
    host: "limits.{}.oci.oraclecloud.com",
    version: "20190729",
};

/// Names and values of a question.
pub type Fields<'a> = &'a [(&'a str, &'a str)];

pub struct Oci {
    agent: Agent,
    signer: Signer,
    pub region: String,
    /// The tests ask a server that behaves like the cloud.
    endpoint: Option<String>,
}

impl fmt::Debug for Oci {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Oci({})", self.region)
    }
}

/// What it has answered, and where the rest is if there is more.
struct Answer {
    content: Value,
    next: Option<String>,
}

impl Oci {
    pub fn new(signer: Signer, region: &str, endpoint: Option<&str>) -> Self {
        Oci {
            agent: client::agent(&Trust::System, PATIENCE),
            signer,
            region: region.into(),
            endpoint: endpoint.map(str::to_string),
        }
    }

    /// Whether it asks something that only behaves like the cloud.
    pub fn is_simulated(&self) -> bool {
        self.endpoint.is_some()
    }

    pub fn get(&self, service: Service, path: &str, fields: Fields) -> Result<Value> {
        Ok(self.ask(service, "GET", path, fields, None)?.content)
    }

    /// Everything of a list, which can come in several parts.
    pub fn all(&self, service: Service, path: &str, fields: Fields) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let mut fields = fields.to_vec();
            fields.push(("limit", PAGE));
            if let Some(next) = &next {
                fields.push(("page", next));
            }
            let answer = self.ask(service, "GET", path, &fields, None)?;
            let Value::Array(items) = answer.content else {
                return Err(foreign(&format!("GET {path}"), &answer.content.to_string()));
            };
            found.extend(items);
            next = answer.next;
            if next.is_none() {
                return Ok(found);
            }
        }
    }

    /// Makes something, or asks for something to be done. Although it is said several times, it is only
    /// done once.
    pub fn post(&self, path: &str, fields: Fields, body: &Value) -> Result<Value> {
        Ok(self.ask(CORE, "POST", path, fields, Some(body))?.content)
    }

    pub fn put(&self, path: &str, body: &Value) -> Result<Value> {
        Ok(self.ask(CORE, "PUT", path, &[], Some(body))?.content)
    }

    pub fn delete(&self, path: &str, fields: Fields) -> Result<()> {
        self.ask(CORE, "DELETE", path, fields, None).map(drop)
    }

    fn ask(
        &self,
        service: Service,
        method: &str,
        path: &str,
        fields: Fields,
        body: Option<&Value>,
    ) -> Result<Answer> {
        let question = form(fields);
        let mark = if question.is_empty() { "" } else { "?" };
        let whole = format!("/{}{path}{mark}{question}", service.version);
        let body = body.map(|body| match body.is_null() {
            true => String::new(),
            false => body.to_string(),
        });
        // Every try of the same question has it.
        let once = hexadecimal(&random_bytes::<16>());
        let start = Instant::now();
        let mut pause = FIRST_PAUSE;
        loop {
            match self.send(service, method, &whole, body.as_deref(), &once) {
                Err(error) if is_passing(&error) && start.elapsed() < INSISTENCE => {
                    thread::sleep(pause);
                    pause = (pause * 2).min(Duration::from_secs(8));
                }
                result => return result,
            }
        }
    }

    fn send(
        &self,
        service: Service,
        method: &str,
        path: &str,
        body: Option<&str>,
        once: &str,
    ) -> Result<Answer> {
        let address = match &self.endpoint {
            Some(endpoint) => endpoint.clone(),
            None => format!("https://{}", service.host.replace("{}", &self.region)),
        };
        let host = address.split("//").nth(1).unwrap_or_default();
        let date = moment::date(now());
        let proof = self.signer.sign(&oracle::Request {
            method,
            host,
            path,
            date: &date,
            body,
        })?;
        // The client writes the host and the size by itself.
        let request = Request::builder()
            .method(method)
            .uri(format!("{address}{path}"))
            .header("date", date)
            .header("authorization", proof);
        let action = format!("{method} {}", path.split('?').next().unwrap_or_default());
        let invalid = |error| Error::new(Code::InvalidRequest, format!("{action}: {error}"));
        let answer = match body {
            None => self.agent.run(request.body(()).map_err(invalid)?),
            Some(body) => {
                let request = request
                    .header("content-type", "application/json")
                    .header("x-content-sha256", oracle::digest(body));
                let request = match method {
                    "POST" => request.header("opc-retry-token", once),
                    _ => request,
                };
                self.agent.run(request.body(body).map_err(invalid)?)
            }
        };
        let unreachable = |error| Error::new(Code::Unreachable, format!("{action}: {error}"));
        let mut answer = answer.map_err(unreachable)?;
        let is_clock_wrong = client::is_clock_wrong(answer.headers());
        let next = answer.headers().get("opc-next-page");
        let next = next.and_then(|next| next.to_str().ok());
        let next = next.filter(|next| !next.is_empty()).map(str::to_string);
        let text = answer.body_mut().with_config().limit(64 * 1024 * 1024);
        let text = text.read_to_string().map_err(unreachable)?;
        let content = serde_json::from_str::<Value>(&text);
        match answer.status().as_u16() {
            // What is only done has no answer.
            200..300 if text.is_empty() => Ok(Answer {
                content: nothing(),
                next,
            }),
            200..300 => match content {
                Ok(content) => Ok(Answer { content, next }),
                Err(_) => Err(foreign(&action, &text)),
            },
            status => {
                let content = content.unwrap_or_default();
                Err(wrong(&action, status, is_clock_wrong, &content))
            }
        }
    }
}

/// Whether it can be asked again as it is. Whoever makes something says it with the same mark, so it is
/// not made twice.
fn is_passing(error: &Error) -> bool {
    let status = error.detail.split(": ").nth(1).unwrap_or_default();
    ["429", "500", "502", "503", "504"].contains(&status) && error.code != Code::CloudBusy
}

/// What is in the way can answer with a page of its own, and that is not a list with nothing.
fn foreign(action: &str, text: &str) -> Error {
    let start: String = text.chars().take(200).collect();
    Error::new(Code::Cloud, format!("{action}: 200: answer: {start}"))
}

/// What the cloud refuses, with its own words.
fn wrong(action: &str, status: u16, is_clock_wrong: bool, answer: &Value) -> Error {
    let text = |name: &str| answer[name].as_str().unwrap_or_default();
    let (code, message) = (text("code"), text("message"));
    let kind = match (status, code) {
        (401, _) if is_clock_wrong => Code::WrongClock,
        (401, _) => Code::NoCloudAccess,
        (403 | 404, _) => Code::NoCloudPermission,
        (_, "LimitExceeded" | "QuotaExceeded") => Code::CloudLimit,
        _ if message.contains(NO_ROOM) => Code::CloudBusy,
        _ => Code::Cloud,
    };
    Error::new(kind, format!("{action}: {status}: {code}: {message}"))
}

/// Whether one thing that was asked about by its identifier does not exist. The cloud says the same when
/// it cannot be looked at, so it is only known for sure by asking for the whole list.
pub fn is_missing(error: &Error) -> bool {
    error.detail.contains(MISSING)
}

/// Whether something is changing, or another thing still needs it. What will never be admitted is also
/// refused like that.
pub fn is_occupied(error: &Error) -> bool {
    error.detail.split(": ").nth(1) == Some("409")
        && !NEVER.iter().any(|never| error.detail.contains(never))
}

/// Something that has no content.
pub fn nothing() -> Value {
    json!(null)
}

#[cfg(test)]
mod tests {
    use web_server::Response;

    use super::*;

    #[test]
    fn a_wrong_clock_is_not_a_wrong_key() {
        let (secret, _) = oracle::make_key().unwrap();
        for (late, code) in [(0, Code::NoCloudAccess), (-3600, Code::WrongClock)] {
            let address = client::serve(move |_| Response {
                status: 401,
                ..Response::new("application/json", "{}").with("Date", moment::date(now() + late))
            });
            let signer = Signer::new("account/user/key".into(), &secret).unwrap();
            let oci = Oci::new(signer, "eu-madrid-1", Some(&address));
            assert_eq!(oci.get(CORE, "/vcns", &[]).unwrap_err().code, code);
        }
    }

    #[test]
    fn the_page_of_someone_else_is_not_a_list_with_nothing() {
        let (secret, _) = oracle::make_key().unwrap();
        for (said, is_known, is_list) in [
            ("<html>", false, false),
            ("{}", true, false),
            ("", true, false),
            ("[]", true, true),
        ] {
            let address = client::serve(move |_| Response::new("text/plain", said));
            let signer = Signer::new("account/user/key".into(), &secret).unwrap();
            let oci = Oci::new(signer, "eu-madrid-1", Some(&address));
            assert_eq!(oci.get(CORE, "/vcns", &[]).is_ok(), is_known, "{said}");
            assert_eq!(oci.delete("/vcns/one", &[]).is_ok(), is_known, "{said}");
            assert_eq!(oci.all(CORE, "/vcns", &[]).is_ok(), is_list, "{said}");
        }
    }

    #[test]
    fn what_the_cloud_refuses_is_understood() {
        let refused = |status, code: &str, message: &str| {
            let answer = json!({ "code": code, "message": message });
            wrong("POST /20160918/instances", status, false, &answer)
        };
        let busy = refused(500, "InternalError", "Out of host capacity.");
        assert_eq!(busy.code, Code::CloudBusy);
        assert!(!is_passing(&busy));
        assert!(is_passing(&refused(500, "InternalServerError", "")));
        assert!(is_passing(&refused(429, "TooManyRequests", "")));
        let limit = refused(400, "QuotaExceeded", "standard-a1-core-count");
        assert_eq!(limit.code, Code::CloudLimit);
        assert_eq!(
            refused(401, "NotAuthenticated", "").code,
            Code::NoCloudAccess
        );
        let missing = refused(404, MISSING, "");
        assert!(missing.code == Code::NoCloudPermission && is_missing(&missing));
        assert!(is_occupied(&refused(409, "IncorrectState", "")));
        for never in [
            "It can only be attached to its parent instance.",
            "Instance (id) is in Stopped state, when it was expected to be in Running state",
        ] {
            assert!(!is_occupied(&refused(409, "Conflict", never)), "{never}");
        }
    }
}
