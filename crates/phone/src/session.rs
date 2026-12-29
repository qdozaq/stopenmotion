//! One WebRTC connection to a page. Does no networking: gets packets and gives packets.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use str0m::change::SdpOffer;
use str0m::channel::{ChannelData, ChannelId};
use str0m::config::{CryptoProvider, DtlsCert};
use str0m::net::{Protocol, Receive, Transmit};
use str0m::{Candidate, Event, Input, Output, Rtc};

use crate::web::Refusal;
use crate::wire::{Hello, LivePictures, Said, Stills};

/// The page says something every second.
pub const SILENCE: Duration = Duration::from_millis(4500);

/// Expensive to make, and the same for all sessions.
#[derive(Clone)]
pub struct Identity {
    crypto: Arc<CryptoProvider>,
    certificate: DtlsCert,
}

impl Identity {
    pub fn new() -> Option<Identity> {
        let crypto = str0m::crypto::from_feature_flags();
        let certificate = crypto.dtls_provider.generate_certificate()?;
        Some(Identity {
            crypto: Arc::new(crypto),
            certificate,
        })
    }
}

/// What came out of a session.
#[derive(Debug, PartialEq, Eq)]
pub enum Got {
    /// The page can be talked to from now on.
    Open,
    Said(Said),
    /// A JPEG of the live view.
    Live(Vec<u8>),
    /// Something of a still has arrived.
    StillGrows,
    Still(u32, Vec<u8>),
}

pub struct Session {
    pub number: u64,
    pub id: String,
    pub page: String,
    pub name: String,
    rtc: Rtc,
    control: Option<ChannelId>,
    live: Option<ChannelId>,
    still: Option<ChannelId>,
    pictures: LivePictures,
    stills: Stills,
    /// When `tick` is due.
    pub due: Instant,
    pub since: Instant,
    /// When the page last said something.
    pub heard: Instant,
    /// Something has arrived from the phone, whatever it was.
    pub reached: bool,
    /// The system does not let us send to the phone.
    pub blocked: bool,
    pub over: bool,
}

impl Session {
    /// The session and the answer for the page.
    pub fn new(
        number: u64,
        hello: Hello,
        identity: &Identity,
        addresses: impl Iterator<Item = SocketAddr>,
        now: Instant,
    ) -> Result<(Session, String), Refusal> {
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .set_crypto_provider(identity.crypto.clone())
            .set_dtls_cert(identity.certificate.clone())
            .build(now);
        let mut none = true;
        for address in addresses {
            if let Ok(candidate) = Candidate::host(address, "udp") {
                none &= rtc.add_local_candidate(candidate).is_none();
            }
        }
        if none {
            return Err(Refusal::NoNetwork);
        }
        let offer = SdpOffer::from_sdp_string(&hello.offer).map_err(|_| Refusal::Nonsense)?;
        let answer = rtc.sdp_api().accept_offer(offer);
        let answer = answer.map_err(|_| Refusal::Nonsense)?.to_sdp_string();
        let session = Session {
            number,
            id: hello.id,
            page: hello.page,
            name: hello.name,
            rtc,
            control: None,
            live: None,
            still: None,
            pictures: LivePictures::default(),
            stills: Stills::default(),
            due: now,
            since: now,
            heard: now,
            reached: false,
            blocked: false,
            over: false,
        };
        Ok((session, answer))
    }

    pub fn is_open(&self) -> bool {
        self.control.is_some() && !self.over
    }

    /// Whether the page has said something lately.
    pub fn is_there(&self, now: Instant) -> bool {
        self.is_open() && now.saturating_duration_since(self.heard) < SILENCE
    }

    /// Takes a packet. None if it is not for this session.
    pub fn receive(
        &mut self,
        packet: &[u8],
        from: SocketAddr,
        to: SocketAddr,
        now: Instant,
        out: &mut Vec<Transmit>,
    ) -> Option<Vec<Got>> {
        if self.over {
            return None;
        }
        let input = Input::Receive(
            now,
            Receive {
                proto: Protocol::Udp,
                source: from,
                destination: to,
                contents: packet.try_into().ok()?,
            },
        );
        if !self.rtc.accepts(&input) {
            return None;
        }
        self.reached = true;
        if self.rtc.handle_input(input).is_err() {
            self.over = true;
        }
        Some(self.drain(now, out))
    }

    /// To be called when `due`.
    pub fn tick(&mut self, now: Instant, out: &mut Vec<Transmit>) -> Vec<Got> {
        if self.rtc.handle_input(Input::Timeout(now)).is_err() {
            self.over = true;
        }
        self.drain(now, out)
    }

    /// Tells the page something.
    pub fn say(&mut self, message: &Value, now: Instant, out: &mut Vec<Transmit>) -> Vec<Got> {
        let channel = self.control.and_then(|id| self.rtc.channel(id));
        let said = channel.map(|mut c| c.write(false, message.to_string().as_bytes()));
        // A page that has let so much pile up is gone.
        if !matches!(said, Some(Ok(true))) {
            self.over = true;
        }
        self.drain(now, out)
    }

    /// Tells the page that this is over, so that it does not have to find out.
    pub fn close(&mut self, why: &str, now: Instant, out: &mut Vec<Transmit>) {
        if self.is_open() {
            self.say(&json!({ "t": why }), now, out);
        }
        if self.rtc.close().is_ok() {
            self.drain(now, out);
        }
        self.over = true;
    }

    fn drain(&mut self, now: Instant, out: &mut Vec<Transmit>) -> Vec<Got> {
        let mut got = Vec::new();
        while !self.over {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(due)) => {
                    self.due = due;
                    break;
                }
                Ok(Output::Transmit(packet)) => out.push(packet),
                Ok(Output::Event(event)) => self.on_event(event, now, &mut got),
                Err(_) => self.over = true,
            }
        }
        if !self.rtc.is_alive() {
            self.over = true;
        }
        got
    }

    fn on_event(&mut self, event: Event, now: Instant, got: &mut Vec<Got>) {
        match event {
            Event::ChannelOpen(id, label) => {
                let place = match label.as_str() {
                    "control" => &mut self.control,
                    "live" => &mut self.live,
                    "still" => &mut self.still,
                    _ => {
                        self.over = true;
                        return;
                    }
                };
                if place.replace(id).is_some() {
                    self.over = true;
                } else if label == "control" {
                    self.heard = now;
                    got.push(Got::Open);
                }
            }
            Event::ChannelData(data) => match self.read(data, now) {
                Some(Some(what)) => got.push(what),
                Some(None) => {}
                None => self.over = true,
            },
            Event::ChannelClose(_) | Event::Closed => self.over = true,
            _ => {}
        }
    }

    /// None if it makes no sense.
    fn read(&mut self, message: ChannelData, now: Instant) -> Option<Option<Got>> {
        let from = Some(message.id);
        if from == self.control {
            self.heard = now;
            Some(Some(Got::Said(Said::read(&message.data).ok()?)))
        } else if from == self.live {
            let done = self.pictures.add(&message.data).ok()?;
            Some(done.map(|(number, jpeg)| {
                // So that the page knows how far behind we are.
                self.answer(&json!({ "t": "got", "n": number }));
                Got::Live(jpeg)
            }))
        } else if from == self.still && !message.binary {
            // In this channel, so that it does not overtake the stills before it.
            Some(Some(Got::Said(Said::read(&message.data).ok()?)))
        } else if from == self.still {
            let done = self.stills.add(&message.data).ok()?;
            Some(Some(match done {
                Some((number, jpeg)) => Got::Still(number, jpeg),
                None => Got::StillGrows,
            }))
        } else {
            None
        }
    }

    /// Like `say`, for use while draining.
    fn answer(&mut self, message: &Value) {
        if let Some(mut channel) = self.control.and_then(|id| self.rtc.channel(id)) {
            // One that is lost does no harm.
            let _ = channel.write(false, message.to_string().as_bytes());
        }
    }
}
