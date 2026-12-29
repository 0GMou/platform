//! Talks with the servers of the learner: how each one proves which one it is, and what it answers.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fmt, io};

use codes::hexadecimal;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use rustls_platform_verifier::BuilderVerifierExt;
use sha2::{Digest, Sha256};
use signatures::moment;
use ureq::Agent;
use ureq::http::HeaderMap;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, LazyBuffers, NextTimeout,
    TcpConnector, Transport, TransportAdapter,
};

use crate::paths::now;

pub mod behind;

const PATIENCE_TO_CONNECT: Duration = Duration::from_secs(10);
/// It includes checking the certificate. Windows asks whether it has been revoked, and if nobody answers
/// it goes on after 10 seconds.
pub const PATIENCE_TO_TRUST: Duration = Duration::from_secs(30);

/// How far two clocks can be for a cloud to accept a signature, in seconds.
const CLOCK_LIMIT: u64 = 5 * 60;

/// How a server proves which one it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// With a certificate that the system of this computer accepts.
    System,
    /// With one exact certificate, which the learner has compared.
    Exact(Fingerprint),
}

/// SHA-256 of a certificate.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    fn of(certificate: &CertificateDer) -> Self {
        Fingerprint(Sha256::digest(certificate).into())
    }

    /// As two digits after each colon, or without them.
    pub fn parse(written: &str) -> Option<Self> {
        let digits: String = written.trim().split(':').collect();
        if digits.len() != 64 || !digits.is_ascii() {
            return None;
        }
        let mut parts = [0; 32];
        for (index, part) in parts.iter_mut().enumerate() {
            *part = u8::from_str_radix(&digits[index * 2..index * 2 + 2], 16).ok()?;
        }
        Some(Fingerprint(parts))
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let digits = hexadecimal(&self.0).to_uppercase();
        let pairs = digits.as_bytes().chunks(2).map(String::from_utf8_lossy);
        f.write_str(&pairs.collect::<Vec<_>>().join(":"))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// An agent for one server. It also returns those that are not successful, with what they say, and
/// it never follows a server to another one, which would receive the key.
pub fn agent(trust: &Trust, patience: Duration) -> Agent {
    // It fails when it is already installed, which is what matters.
    let _ = aws_lc_rs::default_provider().install_default();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let config = Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(patience));
    match trust {
        Trust::System => {
            let config = config.timeout_connect(Some(PATIENCE_TO_TRUST)).build();
            Agent::with_parts(config, DefaultConnector::default(), InTurns::default())
        }
        Trust::Exact(wanted) => {
            let connector = TcpConnector::default().chain(Exact(verifying(Check {
                wanted: Some(*wanted),
                seen: Arc::default(),
            })));
            // One that proves itself like this is in the network of the learner.
            let config = config.proxy(None);
            let config = config.timeout_connect(Some(PATIENCE_TO_CONNECT)).build();
            Agent::with_parts(config, connector, InTurns::default())
        }
    }
}

/// Gives the addresses of a server one of each kind at a time. The library tries them in order, and each
/// one leaves half of the time to the next: where IPv6 does not work, a server with several addresses
/// of that kind would leave no time to those that do.
#[derive(Debug, Default)]
pub struct InTurns(DefaultResolver);

impl Resolver for InTurns {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addresses = self.empty();
        for address in in_turns(&self.0.resolve(uri, config, timeout)?) {
            addresses.push(address);
        }
        Ok(addresses)
    }
}

fn in_turns(addresses: &[SocketAddr]) -> Vec<SocketAddr> {
    let (old, new): (Vec<_>, Vec<_>) = addresses.iter().partition(|address| address.is_ipv4());
    let turns = (0..addresses.len()).flat_map(|turn| [old.get(turn), new.get(turn)]);
    turns.flatten().copied().collect()
}

/// The certificate that a server shows, without sending it anything. The learner has to compare it.
pub fn fingerprint(address: &str) -> Result<Fingerprint, ureq::Error> {
    let seen: Arc<Mutex<Option<Fingerprint>>> = Arc::default();
    let check = Check {
        wanted: None,
        seen: seen.clone(),
    };
    let connector = TcpConnector::default().chain(Exact(verifying(check)));
    let config = Agent::config_builder()
        .proxy(None)
        .timeout_global(Some(PATIENCE_TO_CONNECT))
        .build();
    let agent = Agent::with_parts(config, connector, InTurns::default());
    // It is refused before asking for anything.
    let answer = agent.get(address).call();
    let seen = *seen.lock().unwrap_or_else(|broken| broken.into_inner());
    match (seen, answer) {
        (Some(seen), _) => Ok(seen),
        (None, Err(error)) => Err(error),
        (None, Ok(_)) => Err(ureq::Error::Tls("without a certificate")),
    }
}

/// A connection of its own with a server, for what is not a question and its answer. `wait` is the
/// longest silence.
pub fn connect(
    url: &str,
    trust: &Trust,
    wait: Duration,
) -> io::Result<StreamOwned<ClientConnection, TcpStream>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, url);
    let address: ureq::http::Uri = url.parse().map_err(|_| invalid())?;
    let host = address.host().ok_or_else(invalid)?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let config = match trust {
        Trust::System => ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .and_then(BuilderVerifierExt::with_platform_verifier)
            .map(|builder| Arc::new(builder.with_no_client_auth()))
            .map_err(io::Error::other)?,
        Trust::Exact(wanted) => verifying(Check {
            wanted: Some(*wanted),
            seen: Arc::default(),
        }),
    };
    let name = ServerName::try_from(host.to_string()).map_err(|_| invalid())?;
    let mut failure = invalid();
    for place in (host, address.port_u16().unwrap_or(443)).to_socket_addrs()? {
        match TcpStream::connect_timeout(&place, PATIENCE_TO_CONNECT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(PATIENCE_TO_CONNECT))?;
                stream.set_write_timeout(Some(PATIENCE_TO_CONNECT))?;
                stream.set_nodelay(true)?;
                let connection = ClientConnection::new(config, name).map_err(io::Error::other)?;
                let mut stream = StreamOwned::new(connection, stream);
                stream.conn.complete_io(&mut stream.sock)?;
                stream.sock.set_read_timeout(Some(wait))?;
                return Ok(stream);
            }
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

/// Accepts one exact certificate, or none if it only looks at it.
#[derive(Debug)]
struct Check {
    wanted: Option<Fingerprint>,
    seen: Arc<Mutex<Option<Fingerprint>>>,
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

fn verifying(check: Check) -> Arc<ClientConfig> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("the provider has them")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(check))
        .with_no_client_auth();
    Arc::new(config)
}

impl ServerCertVerifier for Check {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let found = Fingerprint::of(certificate);
        *self
            .seen
            .lock()
            .unwrap_or_else(|broken| broken.into_inner()) = Some(found);
        match self.wanted == Some(found) {
            true => Ok(ServerCertVerified::assertion()),
            false => Err(rustls::CertificateError::ApplicationVerificationFailure.into()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = provider().signature_verification_algorithms;
        verify_tls12_signature(message, certificate, signature, &known)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let known = provider().signature_verification_algorithms;
        verify_tls13_signature(message, certificate, signature, &known)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Puts the connection inside TLS with these settings.
#[derive(Debug)]
struct Exact(Arc<ClientConfig>);

impl<In: Transport> Connector<In> for Exact {
    type Out = Secure;

    fn connect(
        &self,
        details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Secure>, ureq::Error> {
        let Some(transport) = chained else {
            return Ok(None);
        };
        if !details.needs_tls() {
            return Err(ureq::Error::Tls("only with HTTPS"));
        }
        let host = details.uri.host().unwrap_or_default();
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let name = ServerName::try_from(host.to_string());
        let name = name.map_err(|_| ureq::Error::Tls("invalid name"))?;
        let mut connection = ClientConnection::new(self.0.clone(), name)?;
        let mut inner = TransportAdapter::new(transport.boxed(), details.current_time.clone());
        inner.set_timeout(details.timeout);
        connection.complete_io(&mut inner)?;
        let config = details.config;
        Ok(Some(Secure {
            buffers: LazyBuffers::new(config.input_buffer_size(), config.output_buffer_size()),
            stream: StreamOwned::new(connection, inner),
        }))
    }
}

struct Secure {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl fmt::Debug for Secure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Secure")
    }
}

impl Transport for Secure {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.stream.get_mut().set_timeout(timeout);
        let output = &self.buffers.output()[..amount];
        std::io::Write::write_all(&mut self.stream, output)?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.stream.get_mut().set_timeout(timeout);
        let amount = std::io::Read::read(&mut self.stream, self.buffers.input_append_buf())?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.get_mut().get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}

/// Whether the clock of this computer is wrong, by that of a server, which says its time in its answers.
pub fn is_clock_wrong(headers: &HeaderMap) -> bool {
    let written = headers.get("date").and_then(|date| date.to_str().ok());
    let moment = written.and_then(moment::read);
    moment.is_some_and(|moment| moment.abs_diff(now()) > CLOCK_LIMIT)
}

/// A server of this computer for the tests, which says what they want. Returns its address.
#[cfg(test)]
pub fn serve(
    respond: impl Fn(&web_server::Request) -> web_server::Response + Send + Sync + 'static,
) -> String {
    let listener = web_server::bind(0).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || web_server::serve(listener, respond));
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_addresses_of_one_kind_do_not_take_all_the_time() {
        let all = |written: &[&str]| -> Vec<SocketAddr> {
            written.iter().map(|one| one.parse().unwrap()).collect()
        };
        for (found, expected) in [
            (
                &[
                    "[fd00::1]:1",
                    "[fd00::2]:1",
                    "[fd00::3]:1",
                    "10.0.0.1:1",
                    "10.0.0.2:1",
                ][..],
                &[
                    "10.0.0.1:1",
                    "[fd00::1]:1",
                    "10.0.0.2:1",
                    "[fd00::2]:1",
                    "[fd00::3]:1",
                ][..],
            ),
            (
                &["[fd00::1]:1", "[fd00::2]:1"],
                &["[fd00::1]:1", "[fd00::2]:1"],
            ),
            (&["10.0.0.2:1", "10.0.0.1:1"], &["10.0.0.2:1", "10.0.0.1:1"]),
        ] {
            assert_eq!(in_turns(&all(found)), all(expected));
        }
    }
}
