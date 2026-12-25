//! Talks with a server of this computer that is not reached by any network, but by the internal channel
//! of the machine in which it is.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fmt, io};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use ureq::Agent;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, Transport,
};

use super::{Check, Exact, Fingerprint, PATIENCE_TO_CONNECT, verifying};
use crate::labs::console::is_silence;
use crate::labs::provider::Stream;

/// Opens a connection with a server that is not reached by a network. It receives the longest silence.
pub type Door = Arc<dyn Fn(Duration) -> io::Result<Box<dyn Stream>> + Send + Sync>;

/// An agent for only this server, as that of the others.
pub fn agent(door: Door, wanted: Fingerprint, patience: Duration) -> Agent {
    let check = Check {
        wanted: Some(wanted),
        seen: Arc::default(),
    };
    let config = Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(patience))
        .build();
    let connector = Behind { door, patience }.chain(Exact(verifying(check)));
    Agent::with_parts(config, connector, Nowhere)
}

/// The certificate of a server behind a door. Nobody else can be there, so it does not need to be compared.
pub fn fingerprint(door: &Door) -> io::Result<Fingerprint> {
    let seen: Arc<Mutex<Option<Fingerprint>>> = Arc::default();
    let check = Check {
        wanted: None,
        seen: seen.clone(),
    };
    let failure = secure(door(PATIENCE_TO_CONNECT)?, verifying(check), "server");
    let seen = *seen.lock().unwrap_or_else(|broken| broken.into_inner());
    match (seen, failure) {
        (Some(seen), _) => Ok(seen),
        (None, Err(error)) => Err(error),
        (None, Ok(_)) => Err(io::Error::other("without a certificate")),
    }
}

/// A connection of its own with a server behind a door, as `connect` gives it.
pub fn connect(door: &Door, wanted: Fingerprint, wait: Duration) -> io::Result<Box<dyn Stream>> {
    let check = Check {
        wanted: Some(wanted),
        seen: Arc::default(),
    };
    Ok(Box::new(secure(door(wait)?, verifying(check), "server")?))
}

fn secure(
    stream: Box<dyn Stream>,
    config: Arc<ClientConfig>,
    name: &'static str,
) -> io::Result<StreamOwned<ClientConnection, Box<dyn Stream>>> {
    let name = ServerName::try_from(name).map_err(io::Error::other)?;
    let connection = ClientConnection::new(config, name).map_err(io::Error::other)?;
    let mut stream = StreamOwned::new(connection, stream);
    let start = Instant::now();
    while stream.conn.is_handshaking() {
        match stream.conn.complete_io(&mut stream.sock) {
            // Its silences can be much shorter than what it takes.
            Err(error) if is_silence(&error) && start.elapsed() < PATIENCE_TO_CONNECT => {}
            done => drop(done?),
        }
    }
    Ok(stream)
}

/// A server behind a door has no address.
#[derive(Debug)]
struct Nowhere;

impl Resolver for Nowhere {
    fn resolve(
        &self,
        _: &ureq::http::Uri,
        _: &ureq::config::Config,
        _: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addresses = self.empty();
        addresses.push(([127, 0, 0, 1], 443).into());
        Ok(addresses)
    }
}

struct Behind {
    door: Door,
    patience: Duration,
}

impl fmt::Debug for Behind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Behind")
    }
}

impl<In: Transport> Connector<In> for Behind {
    type Out = Passage;

    fn connect(
        &self,
        details: &ConnectionDetails,
        _: Option<In>,
    ) -> Result<Option<Passage>, ureq::Error> {
        let config = details.config;
        Ok(Some(Passage {
            buffers: LazyBuffers::new(config.input_buffer_size(), config.output_buffer_size()),
            stream: Mutex::new((self.door)(self.patience)?),
        }))
    }
}

/// Its silences are those with which it was opened.
struct Passage {
    buffers: LazyBuffers,
    stream: Mutex<Box<dyn Stream>>,
}

impl fmt::Debug for Passage {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Passage")
    }
}

impl Passage {
    fn stream(&mut self) -> &mut dyn Stream {
        let stream = self.stream.get_mut();
        &mut **stream.unwrap_or_else(|broken| broken.into_inner())
    }
}

impl Transport for Passage {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, _: NextTimeout) -> Result<(), ureq::Error> {
        let output = self.buffers.output()[..amount].to_vec();
        io::Write::write_all(self.stream(), &output)?;
        Ok(())
    }

    fn await_input(&mut self, _: NextTimeout) -> Result<bool, ureq::Error> {
        let stream = self.stream.get_mut();
        let stream = stream.unwrap_or_else(|broken| broken.into_inner());
        let amount = io::Read::read(stream, self.buffers.input_append_buf())?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        // There is no way to know it without waiting, so each question opens its own.
        false
    }
}
