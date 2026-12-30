//! Asks the cloud of Amazon, with the key of the learner. Only the application does it: neither the
//! certifications nor the machines receive the key.

use std::time::{Duration, Instant};
use std::{fmt, thread};

use codes::form;
use serde_json::{Value, json};
use signatures::{aws, moment};
use ureq::Agent;

use crate::client::{self, Trust};
use crate::error::{Code, Error, Result};
use crate::paths::now;
use crate::system::keys::Secret;

const PATIENCE: Duration = Duration::from_secs(60);
/// How long it goes on asking when the answer is to ask later.
const INSISTENCE: Duration = Duration::from_secs(60);
const FIRST_PAUSE: Duration = Duration::from_millis(500);
/// Where what belongs to no region is.
const CENTRE: &str = "us-east-1";

/// Names of the elements that are the parts of a list in the answers.
const PARTS: [&str; 2] = ["item", "member"];

/// What it says when it does not accept a key or its signature.
const REFUSED: [&str; 8] = [
    "AuthFailure",
    "InvalidClientTokenId",
    "SignatureDoesNotMatch",
    "InvalidSignatureException",
    "UnrecognizedClientException",
    "InvalidAccessKeyId",
    "ExpiredToken",
    "IncompleteSignature",
];

/// Who asks.
#[derive(Clone, Debug)]
pub struct Key {
    pub id: String,
    pub secret: Secret,
    /// Only those that end by themselves have it.
    pub session: Option<Secret>,
}

/// A service, and how it is spoken to.
#[derive(Clone, Copy)]
pub struct Service {
    name: &'static str,
    /// Start of its address.
    host: &'static str,
    /// Version of its questions, or start of their names.
    version: &'static str,
    has_regions: bool,
}

pub const MACHINES: Service = Service {
    name: "ec2",
    host: "ec2",
    version: "2016-11-15",
    has_regions: true,
};
pub const IDENTITIES: Service = Service {
    name: "iam",
    host: "iam",
    version: "2010-05-08",
    has_regions: false,
};
pub const SESSIONS: Service = Service {
    name: "sts",
    host: "sts",
    version: "2011-06-15",
    has_regions: true,
};
pub const RESOURCES: Service = Service {
    name: "cloudcontrolapi",
    host: "cloudcontrolapi",
    version: "CloudApiService",
    has_regions: true,
};
pub const TYPES: Service = Service {
    name: "cloudformation",
    host: "cloudformation",
    version: "2010-05-15",
    has_regions: true,
};
pub const PRICES: Service = Service {
    name: "pricing",
    host: "api.pricing",
    version: "AWSPriceListService",
    has_regions: false,
};
pub const BALANCE: Service = Service {
    name: "freetier",
    host: "freetier",
    version: "AWSFreeTierService",
    has_regions: false,
};

/// Names and values of a question, as `Filter.1.Name`.
pub type Fields<'a> = &'a [(&'a str, &'a str)];

pub struct Aws {
    agent: Agent,
    key: Key,
    pub region: String,
    /// The tests ask a server that behaves like the cloud.
    endpoint: Option<String>,
}

struct Answer {
    status: u16,
    text: String,
    /// No signature is accepted then.
    is_clock_wrong: bool,
}

impl fmt::Debug for Aws {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Aws({})", self.region)
    }
}

impl Aws {
    pub fn new(key: Key, region: &str, endpoint: Option<&str>) -> Self {
        Aws {
            agent: client::agent(&Trust::System, PATIENCE),
            key,
            region: region.into(),
            endpoint: endpoint.map(str::to_string),
        }
    }

    /// The same with another key.
    pub fn with_key(&self, key: Key) -> Self {
        Aws::new(key, &self.region, self.endpoint.as_deref())
    }

    /// Whether it asks something that only behaves like the cloud.
    pub fn is_simulated(&self) -> bool {
        self.endpoint.is_some()
    }

    fn address(&self, service: Service) -> (String, &str) {
        let region = match service.has_regions {
            true => self.region.as_str(),
            false => CENTRE,
        };
        let address = match (&self.endpoint, service.name) {
            (Some(endpoint), _) => endpoint.clone(),
            (None, "iam") => "https://iam.amazonaws.com".into(),
            (None, "freetier") => format!("https://{}.{region}.api.aws", service.host),
            (None, _) => format!("https://{}.{region}.amazonaws.com", service.host),
        };
        (address, region)
    }

    /// Asks one of the services that answer in XML.
    pub fn ask(&self, service: Service, action: &str, fields: Fields) -> Result<Value> {
        let own = [("Action", action), ("Version", service.version)];
        let body = form(own.iter().chain(fields));
        let kind = "application/x-www-form-urlencoded; charset=utf-8";
        self.insist(action, || {
            let answer = self.send(service, action, &[("content-type", kind)], &body)?;
            let content = xml::read(&answer.text, &PARTS);
            if answer.status == 200 {
                // This one admits a quarter of an hour, and those that come later only five minutes.
                if answer.is_clock_wrong && service.name == SESSIONS.name {
                    return Err(Error::new(Code::WrongClock, action));
                }
                return content.ok_or_else(|| answer.wrong(action, "answer", &answer.text));
            }
            let content = content.unwrap_or_default();
            let error = match &content["Errors"] {
                Value::Array(all) => all.first().cloned().unwrap_or_default(),
                Value::Object(all) => all["Error"].clone(),
                _ => content["Error"].clone(),
            };
            let of = |name: &str| error[name].as_str().unwrap_or_default().to_string();
            Err(answer.wrong(action, &of("Code"), &of("Message")))
        })
    }

    pub fn machines(&self, action: &str, fields: Fields) -> Result<Value> {
        self.ask(MACHINES, action, fields)
    }

    /// Asks one of the services that speak JSON.
    pub fn tell(&self, service: Service, action: &str, content: &Value) -> Result<Value> {
        let target = format!("{}.{action}", service.version);
        let kind = match service.name {
            "pricing" => "application/x-amz-json-1.1",
            _ => "application/x-amz-json-1.0",
        };
        let headers = [("content-type", kind), ("x-amz-target", target.as_str())];
        let body = content.to_string();
        self.insist(action, || {
            let answer = self.send(service, action, &headers, &body)?;
            let content = serde_json::from_str::<Value>(&answer.text);
            if answer.status == 200 {
                // What is in the way can answer with a page of its own, and that is not a list with nothing.
                return content.map_err(|_| answer.wrong(action, "answer", &answer.text));
            }
            let content = content.unwrap_or_default();
            let code = content["__type"].as_str().or(content["code"].as_str());
            let code = code.unwrap_or_default().rsplit('#').next();
            let text = content["message"].as_str().or(content["Message"].as_str());
            Err(answer.wrong(action, code.unwrap_or_default(), text.unwrap_or_default()))
        })
    }

    fn send(
        &self,
        service: Service,
        action: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<Answer> {
        let (address, region) = self.address(service);
        let host = address.split("//").nth(1).unwrap_or_default();
        let time = moment::stamp(now());
        let mut signed: Vec<(&str, &str)> = headers.to_vec();
        signed.extend([("host", host), ("x-amz-date", time.as_str())]);
        if let Some(session) = &self.key.session {
            signed.push(("x-amz-security-token", session.reveal()));
        }
        let key = aws::Key {
            id: &self.key.id,
            secret: self.key.secret.reveal(),
        };
        let place = aws::Place {
            time: &time,
            region,
            service: service.name,
        };
        let proof = aws::sign(&key, &place, ("POST", "/", ""), &signed, body);
        let mut request = self.agent.post(format!("{address}/"));
        // The client writes the host itself.
        for (name, value) in signed.iter().filter(|(name, _)| *name != "host") {
            request = request.header(*name, *value);
        }
        let answer = request.header("Authorization", proof).send(body);
        let unreachable = |error| Error::new(Code::Unreachable, format!("{action}: {error}"));
        let mut answer = answer.map_err(unreachable)?;
        let is_clock_wrong = client::is_clock_wrong(answer.headers());
        let text = answer.body_mut().with_config().limit(64 * 1024 * 1024);
        let text = text.read_to_string().map_err(unreachable)?;
        Ok(Answer {
            status: answer.status().as_u16(),
            text,
            is_clock_wrong,
        })
    }

    /// Asks again when the cloud says that it was too much, that it failed by itself, or that it does
    /// not know yet what it has just made.
    fn insist<T>(&self, action: &str, ask: impl Fn() -> Result<T>) -> Result<T> {
        let may_pass = |error: &Error| is_passing(error) || (builds(action) && is_missing(error));
        let start = Instant::now();
        let mut pause = FIRST_PAUSE;
        loop {
            match ask() {
                Err(error) if may_pass(&error) && start.elapsed() < INSISTENCE => {
                    thread::sleep(pause);
                    pause = (pause * 2).min(Duration::from_secs(8));
                }
                result => return result,
            }
        }
    }

    /// Everything that a question gives, which can come in several parts.
    pub fn all(&self, action: &str, fields: Fields, list: &str) -> Result<Vec<Value>> {
        let mut found = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let mut fields = fields.to_vec();
            if let Some(next) = &next {
                fields.push(("NextToken", next));
            }
            let mut answer = self.machines(action, &fields)?;
            if let Value::Array(items) = answer[list].take() {
                found.extend(items);
            }
            next = answer["nextToken"].as_str().map(str::to_string);
            if next.is_none() {
                return Ok(found);
            }
        }
    }

    /// The account and the name of who asks.
    pub fn identity(&self) -> Result<(String, String)> {
        let answer = self.ask(SESSIONS, "GetCallerIdentity", &[])?;
        let answer = &answer["GetCallerIdentityResult"];
        let of = |name: &str| answer[name].as_str().unwrap_or_default().to_string();
        Ok((of("Account"), of("Arn")))
    }
}

/// Whether an action needs that what it names exists, instead of asking for it or taking it away.
/// <https://docs.aws.amazon.com/ec2/latest/devguide/eventual-consistency.html>
fn builds(action: &str) -> bool {
    const VERBS: [&str; 9] = [
        "Associate",
        "Attach",
        "Authorize",
        "Create",
        "Modify",
        "Put",
        "Run",
        "Start",
        "RevokeSecurityGroupEgress",
    ];
    VERBS.iter().any(|verb| action.starts_with(verb))
}

fn is_passing(error: &Error) -> bool {
    let code = error.detail.split(": ").nth(1).unwrap_or_default();
    [
        "RequestLimitExceeded",
        "Throttling",
        "ThrottlingException",
        "TooManyRequestsException",
        "InternalError",
        "InternalFailure",
        "ServiceUnavailable",
        "Unavailable",
        "ServiceInternalErrorException",
        // Each disk admits one copy every few seconds.
        "SnapshotCreationPerVolumeRateExceeded",
        // Without a code of the cloud.
        "429",
        "500",
        "502",
        "503",
        "504",
    ]
    .contains(&code)
}

impl Answer {
    /// What the cloud refuses, with its own words. What there is on the way to it can also answer, and then
    /// there is only a status.
    fn wrong(&self, action: &str, code: &str, text: &str) -> Error {
        let status = self.status.to_string();
        let code = if code.is_empty() { &status } else { code };
        let is_refused = REFUSED.contains(&code);
        let kind = match code {
            _ if self.is_clock_wrong && (is_refused || code == "RequestExpired") => {
                Code::WrongClock
            }
            _ if is_refused => Code::NoCloudAccess,
            "UnauthorizedOperation" | "AccessDenied" | "AccessDeniedException" => {
                Code::NoCloudPermission
            }
            // Those that ask another service, such as that of the files, say it as any other failure of it.
            _ if text.contains("is not authorized to perform") => Code::NoCloudPermission,
            _ if code.ends_with("LimitExceeded") => Code::CloudLimit,
            _ => Code::Cloud,
        };
        Error::new(kind, format!("{action}: {code}: {text}"))
    }
}

/// Whether what was asked about does not exist, which is what whoever deletes wants.
pub fn is_missing(error: &Error) -> bool {
    let code = error.detail.split(": ").nth(1).unwrap_or_default();
    code.ends_with(".NotFound") || code.ends_with("NotFoundException") || code == "NoSuchEntity"
}

/// The same, as the result of a deletion.
pub fn gone(result: Result<Value>) -> Result<()> {
    match result {
        Err(error) if !is_missing(&error) => Err(error),
        _ => Ok(()),
    }
}

/// Whether something has the name of a tag.
pub fn tag<'a>(facts: &'a Value, name: &str) -> &'a str {
    let tags = standard::certification::list(&facts["tagSet"]).iter();
    let mut own = tags.filter(|tag| tag["key"] == name);
    let found = own.next().and_then(|tag| tag["value"].as_str());
    found.unwrap_or_default()
}

/// Reads the text of a policy or of a resource, that comes inside of another text.
pub fn inside(text: &Value) -> Value {
    let text = text.as_str().unwrap_or_default();
    serde_json::from_str(text).unwrap_or_else(|_| json!({}))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use web_server::Response;

    use super::*;

    /// A cloud that gives these answers, one to each question: the status and the text. It also
    /// gives what it has been asked.
    pub fn cloud(answers: &[(u16, &str)]) -> (Aws, Arc<Mutex<Vec<String>>>) {
        cloud_at(now(), answers)
    }

    /// The same, with its own clock.
    fn cloud_at(moment: i64, answers: &[(u16, &str)]) -> (Aws, Arc<Mutex<Vec<String>>>) {
        let answers = answers
            .iter()
            .map(|(status, text)| (*status, text.to_string()));
        let answers: Vec<_> = answers.collect();
        let questions = Arc::new(Mutex::new(Vec::new()));
        let asked = questions.clone();
        let address = client::serve(move |request| {
            let mut asked = asked.lock().unwrap();
            let (status, text) = answers[asked.len()].clone();
            asked.push(String::from_utf8(request.content.read(4096).unwrap()).unwrap());
            Response {
                status,
                ..Response::new("text/plain", text).with("Date", moment::date(moment))
            }
        });
        let key = Key {
            id: "one".into(),
            secret: Secret::new("a secret"),
            session: None,
        };
        (Aws::new(key, "eu-west-1", Some(&address)), questions)
    }

    #[test]
    fn the_page_of_someone_else_is_not_an_answer_with_nothing() {
        let (aws, _) = cloud(&[(200, "<html>"), (200, "{}")]);
        let told = aws.tell(BALANCE, "Look", &json!({})).unwrap_err();
        assert_eq!(told.code, Code::Cloud);
        assert_eq!(aws.tell(BALANCE, "Look", &json!({})).unwrap(), json!({}));
    }

    #[test]
    fn a_wrong_clock_is_not_a_wrong_key() {
        let refused = |late: i64, code: &str| {
            let xml =
                format!("<Response><Errors><Error><Code>{code}</Code></Error></Errors></Response>");
            let json = format!("{{\"__type\":\"{code}\"}}");
            let (aws, _) = cloud_at(now() + late, &[(400, &xml), (400, &json)]);
            let asked = aws.machines("DescribeVpcs", &[]).unwrap_err();
            let told = aws.tell(BALANCE, "Look", &json!({})).unwrap_err();
            assert_eq!(asked.code, told.code);
            told.code
        };
        for code in [
            "AuthFailure",
            "SignatureDoesNotMatch",
            "InvalidSignatureException",
        ] {
            assert_eq!(refused(0, code), Code::NoCloudAccess);
            assert_eq!(refused(-3600, code), Code::WrongClock);
        }
        assert_eq!(refused(3600, "RequestExpired"), Code::WrongClock);
        // It is not to blame for the rest.
        assert_eq!(
            refused(3600, "UnauthorizedOperation"),
            Code::NoCloudPermission
        );
        // The first one that is asked admits more than the others.
        let known = "<Answer><GetCallerIdentityResult><Account>1</Account></GetCallerIdentityResult></Answer>";
        let entered = |late: i64| cloud_at(now() + late, &[(200, known)]).0.identity();
        assert_eq!(entered(-240).unwrap().0, "1");
        for late in [-600, 600] {
            assert_eq!(entered(late).unwrap_err().code, Code::WrongClock);
        }
    }

    #[test]
    fn what_is_in_the_way_of_the_cloud_can_also_ask_for_patience() {
        const DONE: (u16, &str) = (200, "<Answer><a>1</a></Answer>");
        let html = "<html><body><h1>Service Unavailable</h1></body></html>";
        let (aws, asked) = cloud(&[(503, html), (429, ""), DONE]);
        assert_eq!(aws.machines("DescribeVpcs", &[]).unwrap()["a"], "1");
        assert_eq!(asked.lock().unwrap().len(), 3);
        let (aws, _) = cloud(&[(502, ""), (200, "{\"a\":1}")]);
        assert_eq!(aws.tell(BALANCE, "Look", &json!({})).unwrap()["a"], 1);
        // What the cloud says decides, although it also says that it is its fault.
        let full = "<Response><Errors><Error><Code>InsufficientInstanceCapacity</Code></Error></Errors></Response>";
        let (aws, asked) = cloud(&[(500, full), DONE]);
        assert_eq!(
            aws.machines("RunInstances", &[]).unwrap_err().code,
            Code::Cloud
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
        let (aws, _) = cloud(&[(404, "")]);
        let error = aws.machines("DescribeVpcs", &[]).unwrap_err();
        assert_eq!(error.detail, "DescribeVpcs: 404: ");
    }

    #[test]
    fn some_services_only_say_with_words_that_there_is_no_permission() {
        let said = r#"{"__type":"GeneralServiceException","Message":"AWS::S3::Bucket Handler returned status FAILED: User: arn:aws:iam::1:user/a is not authorized to perform: s3:ListAllMyBuckets"}"#;
        let (aws, _) = cloud(&[(400, said)]);
        let error = aws.tell(RESOURCES, "ListResources", &json!({}));
        assert_eq!(error.unwrap_err().code, Code::NoCloudPermission);
    }
}
