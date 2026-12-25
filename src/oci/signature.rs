//! Proves who asks without sending the key: the signature of HTTP requests that Oracle admits, with a key
//! of RSA of which it only has the public part.

use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der, PublicKeyX509Der};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::RSA_PKCS1_SHA256;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

use crate::aws::signature::stamp;
use crate::error::{Code, Error, Result};
use crate::system::keys::Secret;

/// A new key: the part that stays here, and the one that is given, as everyone writes it.
pub fn make_key() -> Result<(Secret, String)> {
    let failed = |_| Error::new(Code::NoKeyStore, "RSA");
    let pair = KeyPair::generate(KeySize::Rsa2048).map_err(failed)?;
    let secret: Pkcs8V1Der = pair.as_der().map_err(failed)?;
    let public: PublicKeyX509Der = aws_lc_rs::signature::KeyPair::public_key(&pair)
        .as_der()
        .map_err(failed)?;
    let public = STANDARD.encode(public.as_ref());
    let lines = public.as_bytes().chunks(64).map(String::from_utf8_lossy);
    let lines: Vec<_> = lines.collect();
    let public = format!(
        "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----",
        lines.join("\n")
    );
    // Without anything around it, it fits in the credential store of any system.
    Ok((Secret::new(STANDARD.encode(secret.as_ref())), public))
}

pub struct Signer {
    /// Who signs: the account, the user and which one of its keys.
    who: String,
    pair: KeyPair,
}

/// What a request has that is signed.
pub struct Request<'a> {
    pub method: &'a str,
    pub host: &'a str,
    /// With its question.
    pub path: &'a str,
    pub date: &'a str,
    /// Those that only read or delete do not have it.
    pub body: Option<&'a str>,
}

pub fn digest(body: &str) -> String {
    STANDARD.encode(Sha256::digest(body))
}

impl Signer {
    pub fn new(who: String, secret: &Secret) -> Result<Self> {
        let refused = |detail: &dyn std::fmt::Display| Error::new(Code::NoKey, detail);
        let key = STANDARD.decode(secret.reveal());
        let key = key.map_err(|error| refused(&error))?;
        let pair = KeyPair::from_pkcs8(&key).map_err(|error| refused(&error))?;
        Ok(Signer { who, pair })
    }

    /// The header that proves a request.
    pub fn sign(&self, request: &Request) -> Result<String> {
        let mut parts = vec![
            ("date", request.date.to_string()),
            (
                "(request-target)",
                format!("{} {}", request.method.to_lowercase(), request.path),
            ),
            ("host", request.host.to_string()),
        ];
        if let Some(body) = request.body {
            parts.extend([
                ("content-length", body.len().to_string()),
                ("content-type", "application/json".into()),
                ("x-content-sha256", digest(body)),
            ]);
        }
        let names: Vec<_> = parts.iter().map(|(name, _)| *name).collect();
        let lines = parts.iter().map(|(name, value)| format!("{name}: {value}"));
        let text = lines.collect::<Vec<_>>().join("\n");
        let mut signature = vec![0; self.pair.public_modulus_len()];
        self.pair
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                text.as_bytes(),
                &mut signature,
            )
            .map_err(|_| Error::new(Code::NoKey, &self.who))?;
        Ok(format!(
            "Signature version=\"1\",keyId=\"{}\",algorithm=\"rsa-sha256\",headers=\"{}\",signature=\"{}\"",
            self.who,
            names.join(" "),
            STANDARD.encode(signature)
        ))
    }
}

/// A moment, in seconds, as the web writes it: `Sun, 06 Nov 1994 08:49:37 GMT`.
pub fn date(seconds: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let day = DAYS[seconds.div_euclid(86_400).rem_euclid(7) as usize];
    let whole = stamp(seconds);
    let part = |from: usize, size: usize| &whole[from..from + size];
    let month = part(4, 2).parse::<usize>().unwrap_or(1) - 1;
    format!(
        "{day}, {} {} {} {}:{}:{} GMT",
        part(6, 2),
        MONTHS[month],
        part(0, 4),
        part(9, 2),
        part(11, 2),
        part(13, 2)
    )
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};

    use super::*;

    #[test]
    fn moments_are_written_as_the_web_does() {
        assert_eq!(date(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(date(1_798_203_757), "Fri, 25 Dec 2026 13:02:37 GMT");
    }

    #[test]
    fn whoever_has_the_public_part_can_check_a_request() {
        let (secret, public) = make_key().unwrap();
        // The credential store of Windows does not admit more.
        assert!(secret.reveal().len() < 2560);
        let signer = Signer::new("account/user/key".into(), &secret).unwrap();
        let request = Request {
            method: "POST",
            host: "iaas.example.com",
            path: "/20160918/vcns?a=b",
            date: "Thu, 01 Jan 1970 00:00:00 GMT",
            body: Some("{}"),
        };
        let header = signer.sign(&request).unwrap();
        let names = "date (request-target) host content-length content-type x-content-sha256";
        assert!(header.contains(&format!("headers=\"{names}\"")));
        let signature = header.split("signature=\"").nth(1).unwrap();
        let signature = STANDARD.decode(signature.trim_end_matches('"')).unwrap();
        let text = "date: Thu, 01 Jan 1970 00:00:00 GMT\n\
                    (request-target): post /20160918/vcns?a=b\n\
                    host: iaas.example.com\n\
                    content-length: 2\n\
                    content-type: application/json\n\
                    x-content-sha256: RBNvo1WzZ4oRRq0W9+hknpT7T8If536DEMBg9hyq/4o=";
        let public: String = public
            .lines()
            .filter(|line| !line.starts_with('-'))
            .collect();
        let public = STANDARD.decode(public).unwrap();
        let public = UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public);
        public.verify(text.as_bytes(), &signature).unwrap();
        assert!(Signer::new(String::new(), &Secret::new("other")).is_err());
    }
}
