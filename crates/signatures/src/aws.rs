//! Proves who asks without sending the key: version 4 of the signature of AWS.

use codes::hexadecimal;
use sha2::{Digest, Sha256};

/// Who asks.
pub struct Key<'a> {
    pub id: &'a str,
    pub secret: &'a str,
}

/// Where and when a signature is worth something.
pub struct Place<'a> {
    pub time: &'a str,
    pub region: &'a str,
    pub service: &'a str,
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
/// has. Their names are in lower case, and those of the question in order.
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
    let secret = format!("AWS4{}", key.secret);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples that AWS publishes to test a signature.
    #[test]
    fn it_signs_as_the_examples_of_aws() {
        let key = Key {
            id: "AKIDEXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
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
        let asked = "Param1=value1&Param2=value2";
        let signed = sign(&key, &place, ("GET", "/", asked), &headers[..2], "");
        assert!(
            signed.ends_with("b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500")
        );
    }
}
