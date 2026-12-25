//! Proves who asks without sending the key: version 4 of the signature of AWS.

use sha2::{Digest, Sha256};

use super::Key;
use crate::client::encode;
use crate::paths::hexadecimal;

/// Where and when a signature is worth something.
pub struct Place<'a> {
    pub time: &'a str,
    pub region: &'a str,
    pub service: &'a str,
}

/// A moment, in seconds, as AWS writes it: `20150830T123600Z`.
pub fn stamp(seconds: i64) -> String {
    let (days, left) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // The days since the first of March of the year 0, so that the leap day is the last one.
    let days = days + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, next) = match month < 10 {
        true => (month + 3, 0),
        false => (month - 9, 1),
    };
    let year = year + era * 400 + next;
    let (hour, minute, second) = (left / 3600, left / 60 % 60, left % 60);
    format!("{year:04}{month:02}{date:02}T{hour:02}{minute:02}{second:02}Z")
}

fn digest(content: &[u8]) -> Vec<u8> {
    Sha256::digest(content).to_vec()
}

/// A digest that only whoever has the key can make.
fn keyed(key: &[u8], content: &str) -> Vec<u8> {
    const BLOCK: usize = 64;
    let mut block = match key.len() > BLOCK {
        true => digest(key),
        false => key.to_vec(),
    };
    block.resize(BLOCK, 0);
    let mixed = |with: u8| block.iter().map(|byte| byte ^ with).collect::<Vec<_>>();
    let inside = digest(&[&mixed(0x36), content.as_bytes()].concat());
    digest(&[mixed(0x5c), inside].concat())
}

/// The header that proves a request: its method, its path and its question, and the headers that it
/// has. Their names are in lower case.
pub fn sign(
    key: &Key,
    place: &Place,
    (method, path, question): (&str, &str, &str),
    headers: &[(&str, &str)],
    body: &str,
) -> String {
    let mut headers = headers.to_vec();
    headers.sort_unstable();
    let names: Vec<_> = headers.iter().map(|(name, _)| *name).collect();
    let names = names.join(";");
    let written = headers.iter();
    let written = written.map(|(name, value)| format!("{name}:{}\n", value.trim()));
    let request = format!(
        "{method}\n{path}\n{question}\n{}\n{names}\n{}",
        written.collect::<String>(),
        hexadecimal(&digest(body.as_bytes()))
    );
    let Place {
        time,
        region,
        service,
    } = place;
    let date = time.split('T').next().unwrap_or_default();
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let text = format!(
        "AWS4-HMAC-SHA256\n{time}\n{scope}\n{}",
        hexadecimal(&digest(request.as_bytes()))
    );
    let secret = format!("AWS4{}", key.secret.reveal());
    let steps = [date, region, service, "aws4_request"];
    let own = steps
        .iter()
        .fold(secret.into_bytes(), |key, part| keyed(&key, part));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}",
        key.id,
        hexadecimal(&keyed(&own, &text))
    )
}

/// A question with its names in order, as it has to be signed.
pub fn question(fields: &[(&str, &str)]) -> String {
    let fields = fields.iter();
    let fields = fields.map(|(name, value)| format!("{}={}", encode(name), encode(value)));
    let mut fields: Vec<_> = fields.collect();
    fields.sort_unstable();
    fields.join("&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::keys::Secret;

    #[test]
    fn moments_are_written_as_everyone_does() {
        assert_eq!(stamp(0), "19700101T000000Z");
        assert_eq!(stamp(951_782_400), "20000229T000000Z");
        assert_eq!(stamp(1_440_938_160), "20150830T123600Z");
        assert_eq!(stamp(4_102_444_799), "20991231T235959Z");
    }

    /// The examples that AWS publishes to test a signature.
    #[test]
    fn it_signs_as_the_examples_of_aws() {
        let key = Key {
            id: "AKIDEXAMPLE".into(),
            secret: Secret::new("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY"),
            session: None,
        };
        let place = Place {
            time: "20150830T123600Z",
            region: "us-east-1",
            service: "service",
        };
        let headers = [
            ("host", "example.amazonaws.com"),
            ("x-amz-date", place.time),
        ];
        let signed = sign(&key, &place, ("GET", "/", ""), &headers, "");
        let start = "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=";
        assert_eq!(
            signed,
            format!(
                "{start}host;x-amz-date, Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
            )
        );
        let kind = ("content-type", "application/x-www-form-urlencoded");
        let headers = [headers[0], headers[1], kind];
        let signed = sign(&key, &place, ("POST", "/", ""), &headers, "Param1=value1");
        assert_eq!(
            signed,
            format!(
                "{start}content-type;host;x-amz-date, Signature=ff11897932ad3f4e8b18135d722051e5ac45fc38421b1da7b9d196a0fe09473a"
            )
        );
        let asked = question(&[("Param2", "value2"), ("Param1", "value1")]);
        let signed = sign(&key, &place, ("GET", "/", &asked), &headers[..2], "");
        assert!(
            signed.ends_with("b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500")
        );
    }
}
