//! Plays the page on the phone for tests that have no browser.

use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use str0m::change::SdpAnswer;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

use crate::testing::accept_any_certificate;

pub struct FakePhone {
    rtc: Rtc,
    socket: UdpSocket,
    control: ChannelId,
    live: ChannelId,
    still: ChannelId,
    open: usize,
    /// Everything that the app said, apart from "here".
    pub told: Vec<Value>,
    pub closed: bool,
    /// Says "here" every second, as the page does.
    pub alive: bool,
    said_here: Instant,
}

/// Sends the hello of the page to an address that starts with https. Status and answer.
pub fn post(url: &str, body: &str) -> (u16, Value) {
    let (host, path) = url.strip_prefix("https://").unwrap().split_once('/').unwrap();
    let stream = TcpStream::connect(host).unwrap();
    let mut stream = accept_any_certificate(host.split(':').next().unwrap(), stream);
    let length = body.len();
    let head = format!("POST /{path}connect HTTP/1.1\r\nContent-Length: {length}\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap_or_default())
}

pub fn id(letter: char) -> String {
    letter.to_string().repeat(32)
}

impl FakePhone {
    /// Connects as the phone `letter`, with a page of its own each time.
    pub fn join(url: &str, letter: char, name: &str) -> FakePhone {
        let mut phone = FakePhone::ask_to_join(url, letter, name, &|sdp| sdp).unwrap();
        phone.until("the channels", |phone| phone.open == 3);
        phone
    }

    /// Without waiting until it works. `change` may spoil the offer.
    pub fn ask_to_join(
        url: &str,
        letter: char,
        name: &str,
        change: &dyn Fn(String) -> String,
    ) -> Result<FakePhone, (u16, Value)> {
        let now = Instant::now();
        let mut rtc = Rtc::builder().clear_codecs().build(now);
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        rtc.add_local_candidate(Candidate::host(address, "udp").unwrap());
        let mut api = rtc.sdp_api();
        let control = api.add_channel("control".into());
        let live = api.add_channel_with_config(ChannelConfig {
            label: "live".into(),
            ordered: false,
            reliability: Reliability::MaxPacketLifetime { lifetime: 250 },
            ..ChannelConfig::default()
        });
        let still = api.add_channel("still".into());
        let (offer, pending) = api.apply().unwrap();
        let page = format!("{letter}{:031}", now.elapsed().as_nanos() + u128::from(address.port()));
        let offer = change(offer.to_sdp_string());
        let hello = json!({ "id": id(letter), "page": page, "name": name, "offer": offer });
        let (status, answer) = post(url, &hello.to_string());
        let Some(answer) = answer["answer"].as_str().filter(|_| status == 200) else {
            return Err((status, answer));
        };
        let answer = SdpAnswer::from_sdp_string(answer).unwrap();
        rtc.sdp_api().accept_answer(pending, answer).unwrap();
        Ok(FakePhone {
            rtc,
            socket,
            control,
            live,
            still,
            open: 0,
            told: Vec::new(),
            closed: false,
            alive: true,
            said_here: now,
        })
    }

    #[track_caller]
    pub fn until(&mut self, what: &str, mut check: impl FnMut(&FakePhone) -> bool) {
        let end = Instant::now() + Duration::from_secs(15);
        while !check(self) {
            assert!(Instant::now() < end, "the phone waits for {what}, was told {:?}", self.told);
            self.step(Duration::from_millis(5));
        }
    }

    /// Goes on for a while.
    pub fn live_on(&mut self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.step(Duration::from_millis(5));
        }
    }

    /// Waits for a message of this kind and takes it out.
    #[track_caller]
    pub fn hear(&mut self, kind: &str) -> Value {
        self.until(kind, |phone| phone.told.iter().any(|m| m["t"] == kind));
        let at = self.told.iter().position(|m| m["t"] == kind).unwrap();
        self.told.remove(at)
    }

    pub fn say(&mut self, message: Value) {
        self.send(self.control, false, message.to_string().as_bytes());
    }

    pub fn say_after_stills(&mut self, message: Value) {
        self.send(self.still, false, message.to_string().as_bytes());
    }

    pub fn send_control(&mut self, bytes: &[u8]) {
        self.send(self.control, true, bytes);
    }

    pub fn send_live(&mut self, number: u32, jpeg: &[u8]) {
        self.send_pieces(self.live, number, jpeg);
    }

    pub fn send_still(&mut self, number: u32, jpeg: &[u8]) {
        self.send_pieces(self.still, number, jpeg);
    }

    /// Only the first pieces.
    pub fn send_part_of_still(&mut self, number: u32, jpeg: &[u8], pieces: u16) {
        self.send_some(self.still, number, jpeg, pieces);
    }

    fn send_pieces(&mut self, channel: ChannelId, number: u32, jpeg: &[u8]) {
        self.send_some(channel, number, jpeg, u16::MAX);
    }

    fn send_some(&mut self, channel: ChannelId, number: u32, jpeg: &[u8], pieces: u16) {
        let size = 16 << 10;
        let count = jpeg.len().div_ceil(size) as u16;
        for (index, data) in (0..pieces).zip(jpeg.chunks(size)) {
            let mut piece = number.to_be_bytes().to_vec();
            piece.extend(index.to_be_bytes());
            piece.extend(count.to_be_bytes());
            piece.extend(data);
            self.send(channel, true, &piece);
        }
    }

    pub fn send_raw_live(&mut self, bytes: &[u8]) {
        self.send(self.live, true, bytes);
    }

    pub fn send_raw_still(&mut self, bytes: &[u8]) {
        self.send(self.still, true, bytes);
    }

    fn send(&mut self, id: ChannelId, binary: bool, bytes: &[u8]) {
        let end = Instant::now() + Duration::from_secs(10);
        while !self.closed {
            let Some(mut channel) = self.rtc.channel(id) else { return };
            let sent = channel.write(binary, bytes).unwrap_or(false);
            self.step(Duration::ZERO);
            if sent {
                return;
            }
            assert!(Instant::now() < end, "the app takes nothing more");
            self.step(Duration::from_millis(1));
        }
    }

    pub fn open_another_channel(&mut self, label: &str) {
        let config = ChannelConfig { label: label.into(), ..ChannelConfig::default() };
        self.rtc.direct_api().create_data_channel(config);
        self.step(Duration::ZERO);
    }

    fn step(&mut self, longest: Duration) {
        if self.alive && self.open == 3 && self.said_here.elapsed() > Duration::from_secs(1) {
            self.said_here = Instant::now();
            if let Some(mut control) = self.rtc.channel(self.control) {
                let _ = control.write(false, br#"{"t":"here"}"#);
            }
        }
        let due = self.drain();
        let wait = due.saturating_duration_since(Instant::now()).min(longest);
        self.socket.set_nonblocking(wait.is_zero()).unwrap();
        self.socket.set_read_timeout(Some(wait.max(Duration::from_micros(100)))).unwrap();
        let mut buffer = [0; 2000];
        let received = self.socket.recv_from(&mut buffer);
        let now = Instant::now();
        let input = match &received {
            Ok((count, source)) => match buffer[..*count].try_into() {
                Ok(contents) => Input::Receive(
                    now,
                    Receive {
                        proto: Protocol::Udp,
                        source: *source,
                        destination: self.socket.local_addr().unwrap(),
                        contents,
                    },
                ),
                Err(_) => Input::Timeout(now),
            },
            Err(_) => Input::Timeout(now),
        };
        if self.rtc.handle_input(input).is_err() {
            self.closed = true;
        }
        self.drain();
    }

    fn drain(&mut self) -> Instant {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(due)) => {
                    self.closed |= !self.rtc.is_alive();
                    return due;
                }
                Ok(Output::Transmit(packet)) => {
                    let _ = self.socket.send_to(&packet.contents, packet.destination);
                }
                Ok(Output::Event(event)) => match event {
                    Event::ChannelOpen(..) => self.open += 1,
                    Event::ChannelClose(_) | Event::Closed => self.closed = true,
                    Event::ChannelData(data) => {
                        let message: Value = serde_json::from_slice(&data.data).unwrap();
                        if message["t"] != "here" {
                            self.told.push(message);
                        }
                    }
                    _ => {}
                },
                Err(_) => {
                    self.closed = true;
                    return Instant::now();
                }
            }
        }
    }
}
