//! The thread that does all the talking: web server, WebRTC, and who watches which phone.

use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mio::net::{TcpListener, UdpSocket};
use mio::{Events, Interest, Poll, Token, Waker};
use serde_json::json;
use str0m::net::Transmit;

use crate::news::{Ear, Messenger, Promise};
use crate::session::{Got, Identity, SILENCE, Session};
use crate::tunnel::{Tunnel, TunnelNews};
use crate::web::{Door, Refusal, Site, Welcome, own_certificate};
use crate::wire::{CameraState, Hello, Said};
use crate::{Invitation, News, Options, Phone, Photo, lan, words};

const MAX_PHONES: usize = 8;
/// Phones to remember, so that they keep their name.
const MAX_KNOWN: usize = 64;
/// Stills that one phone may still have to deliver.
const MAX_TAKES: usize = 32;

/// What tests do differently: mostly how long to wait for what.
#[derive(Clone, Copy)]
pub struct Setup {
    /// Of this computer, where phones may reach it.
    pub addresses: fn() -> Vec<IpAddr>,
    /// Whether phones are kept away from this address. May take a second.
    pub cut_off: fn(SocketAddr) -> bool,
    /// Between looks at the addresses of this computer, and tries whether it can be reached.
    pub look: Duration,
    /// For the trusted address, before doing without it.
    pub tunnel: Duration,
    /// Until cloudflared is started again when it could not make a tunnel; longer each time.
    pub retry: [Duration; 5],
    /// For a phone that has the answer to really connect.
    pub connect: Duration,
    /// For a sign of life of the still that is next.
    pub still: Duration,
    /// For a still in all.
    pub whole_still: Duration,
    /// For the next live picture.
    pub picture: Duration,
}

pub const SETUP: Setup = Setup {
    addresses: lan::addresses,
    cut_off: lan::is_cut_off,
    look: Duration::from_secs(3),
    tunnel: Duration::from_secs(25),
    // Cloudflare turns away those who ask too often.
    retry: [
        Duration::from_secs(2),
        Duration::from_secs(10),
        Duration::from_secs(30),
        Duration::from_secs(60),
        Duration::from_secs(180),
    ],
    connect: Duration::from_secs(15),
    still: Duration::from_secs(12),
    whole_still: Duration::from_secs(45),
    picture: Duration::from_secs(6),
};

pub enum Order {
    Connect(Hello, SyncSender<Result<Welcome, Refusal>>),
    Watch(u64, String, Arc<Ear>),
    Unwatch(u64),
    Take(u64, Promise),
    /// From the tunnel that was started as the given number.
    Tunnel(u64, TunnelNews),
    /// Whether phones are kept away from this address.
    Tried(SocketAddr, bool),
    Quit,
    /// As if the network was unplugged.
    #[cfg(test)]
    Cut(bool),
    /// As in a Wi-Fi that lets through only so many bytes in a second. 0 is no limit.
    #[cfg(test)]
    Slow(usize),
}

#[derive(Clone)]
pub struct Orders {
    sender: Sender<Order>,
    waker: Arc<Waker>,
}

impl Orders {
    pub fn send(&self, order: Order) {
        // If the thread is gone, the order is dropped, which tells those who wait for it.
        if self.sender.send(order).is_ok() {
            let _ = self.waker.wake();
        }
    }
}

/// What the app can ask at any time.
pub struct Board {
    invitation: Mutex<Invitation>,
    phones: Mutex<Vec<Phone>>,
}

impl Board {
    pub fn new() -> Board {
        Board {
            invitation: Mutex::new(Invitation::Starting),
            phones: Mutex::default(),
        }
    }
    pub fn invitation(&self) -> MutexGuard<'_, Invitation> {
        self.invitation.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn phones(&self) -> MutexGuard<'_, Vec<Phone>> {
        self.phones.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Starts the thread.
pub fn start(
    options: Options,
    board: Arc<Board>,
    messenger: Messenger,
    setup: Setup,
) -> io::Result<Orders> {
    let poll = Poll::new()?;
    let waker = Arc::new(Waker::new(poll.registry(), WAKER)?);
    let (sender, inbox) = channel();
    let orders = Orders { sender, waker };
    let its_orders = orders.clone();
    std::thread::Builder::new()
        .name("phones".into())
        .spawn(move || {
            let run = || Net::new(options, &board, &messenger, setup, poll, its_orders)?.run(&inbox);
            let result = catch_unwind(AssertUnwindSafe(run))
                .unwrap_or_else(|_| Err("of an internal error".into()));
            if let Err(why) = result {
                *board.invitation() = Invitation::Failed(words::broken(&why));
                board.phones().clear();
                messenger.wake();
            }
        })?;
    Ok(orders)
}

const WAKER: Token = Token(0);
const TUNNEL_DOOR: Token = Token(1);
const LAN_DOOR: Token = Token(2);
const FIRST_PORT: usize = 3;

struct Net<'a> {
    board: &'a Board,
    messenger: &'a Messenger,
    setup: Setup,
    poll: Poll,
    orders: Orders,
    site: Arc<Site>,
    identity: Identity,
    addresses: Vec<IpAddr>,
    ports: Vec<Port>,
    /// Counts ports, sessions, stills and tunnels.
    last_number: u64,
    sessions: Vec<Session>,
    known: Vec<Known>,
    watches: Vec<Watching>,
    takes: Vec<Take>,
    trusted: Option<Trusted>,
    lan: Option<Lan>,
    out: Vec<Transmit>,
    #[cfg(test)]
    cut: bool,
    /// Limit, what may still come, and when this was found out.
    #[cfg(test)]
    slow: (usize, f64, Instant),
}

/// A socket for WebRTC. One for each address, so that answers leave where questions came in.
struct Port {
    token: Token,
    address: SocketAddr,
    socket: UdpSocket,
    more: bool,
}

/// A phone that has been here, now or before.
struct Known {
    id: String,
    name: String,
    there: bool,
    camera: CameraState,
    /// When there was a sign of life of its camera.
    picture: Instant,
    /// Its watchers have heard that no pictures come.
    told: bool,
    hint: Option<&'static str>,
}

struct Watching {
    number: u64,
    id: String,
    ear: Arc<Ear>,
}

struct Take {
    number: u32,
    watch: u64,
    session: u64,
    promise: Promise,
    /// Since it is the next one of its phone.
    begun: Option<Instant>,
    moved: Instant,
}

/// The way through the tunnel.
struct Trusted {
    program: std::path::PathBuf,
    door: TcpListener,
    port: u16,
    tunnel: Option<Tunnel>,
    number: u64,
    /// The trusted address.
    address: Option<String>,
    /// How often in a row it did not work.
    failures: usize,
    /// When to stop waiting for the address.
    patience: Instant,
    again: Option<Instant>,
    /// Why phones have to do without, if they do.
    note: Option<String>,
}

/// The way without a tunnel.
struct Lan {
    door: TcpListener,
    port: u16,
    ip: Option<Ipv4Addr>,
    certificate: Option<Arc<rustls::ServerConfig>>,
    /// Whether phones are kept away from it, as far as is known.
    blocked: bool,
    trying: bool,
}

impl<'a> Net<'a> {
    fn new(
        options: Options,
        board: &'a Board,
        messenger: &'a Messenger,
        setup: Setup,
        poll: Poll,
        orders: Orders,
    ) -> Result<Net<'a>, String> {
        let identity = Identity::new().ok_or("no certificate could be made")?;
        let token = secret().ok_or("this computer gives no random numbers")?;
        let to_net = Mutex::new(orders.clone());
        let connect = move |hello| {
            let (reply, answer) = sync_channel(1);
            let orders = to_net.lock().unwrap_or_else(|e| e.into_inner()).clone();
            orders.send(Order::Connect(hello, reply));
            let answer = answer.recv_timeout(Duration::from_secs(5));
            answer.unwrap_or(Err(Refusal::Away))
        };
        let mut net = Net {
            board,
            messenger,
            setup,
            poll,
            orders,
            site: Arc::new(Site::new(token, Box::new(connect))),
            identity,
            addresses: Vec::new(),
            ports: Vec::new(),
            last_number: FIRST_PORT as u64,
            sessions: Vec::new(),
            known: Vec::new(),
            watches: Vec::new(),
            takes: Vec::new(),
            trusted: None,
            lan: None,
            out: Vec::new(),
            #[cfg(test)]
            cut: false,
            #[cfg(test)]
            slow: (0, 0.0, Instant::now()),
        };
        net.look_at_addresses();
        let now = Instant::now();
        if let Some(program) = options.cloudflared {
            let (door, port) = net
                .open_door(Ipv4Addr::LOCALHOST, TUNNEL_DOOR)
                .map_err(|e| e.to_string())?;
            net.trusted = Some(Trusted {
                program,
                door,
                port,
                tunnel: None,
                number: 0,
                address: None,
                failures: 0,
                patience: now + setup.tunnel,
                again: Some(now),
                note: None,
            });
        }
        Ok(net)
    }

    fn number(&mut self) -> u64 {
        self.last_number += 1;
        self.last_number
    }

    fn open_door(&self, ip: Ipv4Addr, token: Token) -> io::Result<(TcpListener, u16)> {
        let mut door = TcpListener::bind((ip, 0).into())?;
        let port = door.local_addr()?.port();
        self.poll.registry().register(&mut door, token, Interest::READABLE)?;
        Ok((door, port))
    }

    fn run(&mut self, inbox: &Receiver<Order>) -> Result<(), String> {
        let mut events = Events::with_capacity(64);
        let mut next_look = Instant::now() + self.setup.look;
        loop {
            let now = Instant::now();
            if now >= next_look {
                next_look = now + self.setup.look;
                self.look_at_addresses();
                self.try_the_door();
                // An earlier visitor may have been left standing if there were no free files.
                self.open_to_visitors(TUNNEL_DOOR);
                self.open_to_visitors(LAN_DOOR);
            }
            self.keep_tunnel(now);
            self.keep_sessions(now);
            self.keep_takes(now);
            self.keep_watchers(now);
            self.publish();

            let due = self.due(now).min(next_look);
            // One more, because the system counts in whole milliseconds.
            let wait = match due.saturating_duration_since(now) {
                _ if self.ports.iter().any(|p| p.more) => Duration::ZERO,
                Duration::ZERO => Duration::ZERO,
                wait => wait + Duration::from_millis(1),
            };
            match self.poll.poll(&mut events, Some(wait)) {
                Err(error) if error.kind() != ErrorKind::Interrupted => {
                    return Err(error.to_string());
                }
                _ => {}
            }
            for event in &events {
                match event.token() {
                    WAKER => {}
                    door @ (TUNNEL_DOOR | LAN_DOOR) => self.open_to_visitors(door),
                    token => {
                        if let Some(port) = self.ports.iter_mut().find(|p| p.token == token) {
                            port.more = true;
                        }
                    }
                }
            }
            while let Ok(order) = inbox.try_recv() {
                if matches!(order, Order::Quit) {
                    self.say_goodbye();
                    return Ok(());
                }
                self.obey(order);
            }
            self.receive();
        }
    }

    fn due(&self, now: Instant) -> Instant {
        let far = now + Duration::from_secs(60);
        let sessions = self.sessions.iter().flat_map(|s| {
            let patience = if s.is_open() {
                // After that it is about being forgotten, which is not urgent.
                s.is_there(now).then_some(s.heard + SILENCE)
            } else {
                Some(s.since + self.setup.connect)
            };
            [Some(s.due), patience]
        });
        let takes = self.takes.iter().filter_map(|t| {
            Some((t.moved + self.setup.still).min(t.begun? + self.setup.whole_still))
        });
        let pictures = self.known.iter().filter_map(|k| {
            let waiting = k.there && !k.told && self.is_watched(&k.id);
            waiting.then_some(k.picture + self.setup.picture)
        });
        let tunnel = self.trusted.iter().flat_map(|t| {
            let patience = (t.address.is_none() && t.note.is_none()).then_some(t.patience);
            [t.again, patience]
        });
        sessions
            .chain(tunnel)
            .flatten()
            .chain(takes)
            .chain(pictures)
            .fold(far, Instant::min)
    }

    // The network of this computer

    /// Finds out whether phones get to the page at all, as long as none has. What is in their way may be
    /// put out of it at any time.
    fn try_the_door(&mut self) {
        let there = self.known.iter().any(|k| k.there);
        let Some(lan) = self.lan.as_mut().filter(|lan| !lan.trying && !there && lan.certificate.is_some()) else { return };
        let Some(ip) = lan.ip else { return };
        let (door, cut_off, orders) = (SocketAddr::from((ip, lan.port)), self.setup.cut_off, self.orders.clone());
        let knock = move || orders.send(Order::Tried(door, cut_off(door)));
        lan.trying = std::thread::Builder::new().name("phone door".into()).spawn(knock).is_ok();
    }

    fn look_at_addresses(&mut self) {
        let addresses = (self.setup.addresses)();
        if addresses == self.addresses {
            return;
        }
        self.ports.retain(|p| addresses.contains(&p.address.ip()));
        for ip in &addresses {
            if self.ports.iter().any(|p| p.address.ip() == *ip) {
                continue;
            }
            let token = Token(self.number() as usize);
            // An address that cannot be used, such as a very new one of IPv6, is not that
            // important, and there is another chance when something changes.
            let port = UdpSocket::bind(SocketAddr::new(*ip, 0)).and_then(|mut socket| {
                self.poll.registry().register(&mut socket, token, Interest::READABLE)?;
                Ok(Port {
                    token,
                    address: socket.local_addr()?,
                    socket,
                    more: false,
                })
            });
            self.ports.extend(port.ok());
        }
        self.addresses = addresses;
    }

    fn open_to_visitors(&mut self, token: Token) {
        let (listener, door) = match (token, &self.trusted, &self.lan) {
            (TUNNEL_DOOR, Some(trusted), _) => (&trusted.door, Some(Door::Tunnel)),
            (LAN_DOOR, _, Some(lan)) => (&lan.door, lan.certificate.clone().map(Door::Lan)),
            _ => return,
        };
        while let Ok((stream, _)) = listener.accept() {
            #[cfg(test)]
            if self.cut {
                continue;
            }
            if let Some(door) = &door {
                self.site.welcome(stream.into(), door.clone());
            }
        }
    }

    fn receive(&mut self) {
        let mut buffer = [0; 2048];
        for at in 0..self.ports.len() {
            // Not without end, so that orders and the other ports get their turn.
            for _ in 0..256 {
                let port = &mut self.ports[at];
                if !port.more {
                    break;
                }
                let (count, from) = match port.socket.recv_from(&mut buffer) {
                    Ok(received) => received,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        port.more = false;
                        break;
                    }
                    // Of an earlier packet that did not arrive. Says nothing about the next.
                    Err(_) => continue,
                };
                #[cfg(test)]
                if self.cut || self.is_too_much(count) {
                    continue;
                }
                let (port, buffer) = (&self.ports[at], &buffer);
                let (packet, to) = (&buffer[..count], port.address);
                self.deliver(packet, from, to);
            }
        }
    }

    fn deliver(&mut self, packet: &[u8], from: SocketAddr, to: SocketAddr) {
        let now = Instant::now();
        for at in 0..self.sessions.len() {
            let (session, out) = (&mut self.sessions[at], &mut self.out);
            let got = guarded(session, |s| s.receive(packet, from, to, now, out));
            if let Some(got) = got {
                self.after(at, got, now);
                return;
            }
        }
    }

    /// Sends what a session wants to send, and does what its page wants.
    fn after(&mut self, at: usize, got: Vec<Got>, now: Instant) {
        for packet in self.out.drain(..) {
            #[cfg(test)]
            if self.cut {
                continue;
            }
            let port = self.ports.iter().find(|p| p.address == packet.source);
            let sent = port.map(|p| p.socket.send_to(&packet.contents, packet.destination));
            let session = &mut self.sessions[at];
            match sent {
                Some(Err(error)) => {
                    // This is what macOS says if the user has not allowed the local network. If
                    // the phone reaches us, there is no other reason why we do not reach it.
                    session.blocked |=
                        session.reached && error.kind() == ErrorKind::HostUnreachable;
                }
                Some(Ok(_)) => session.blocked = false,
                None => {}
            }
        }
        for got in got {
            self.on(at, got, now);
        }
    }

    fn say(&mut self, at: usize, message: &serde_json::Value) {
        let now = Instant::now();
        let (session, out) = (&mut self.sessions[at], &mut self.out);
        let got = guarded(session, |s| s.say(message, now, out));
        self.after(at, got, now);
    }

    // Phones

    fn session_of(&self, id: &str) -> Option<usize> {
        let now = Instant::now();
        self.sessions.iter().position(|s| s.id == id && s.is_there(now))
    }

    fn known(&mut self, id: &str) -> Option<&mut Known> {
        self.known.iter_mut().find(|k| k.id == id)
    }

    fn is_watched(&self, id: &str) -> bool {
        self.watches.iter().any(|w| w.id == id)
    }

    fn tell(&self, id: &str, news: impl Fn() -> News) {
        for watch in self.watches.iter().filter(|w| w.id == id) {
            self.messenger.tell(&watch.ear, news());
        }
    }

    fn connect(&mut self, hello: Hello) -> Result<Welcome, Refusal> {
        let now = Instant::now();
        // The page tries again only when it has given up on the last one.
        for at in (0..self.sessions.len()).rev() {
            if self.sessions[at].id == hello.id && !self.sessions[at].is_open() {
                self.forget_session(at);
            }
        }
        let mut others: Vec<&str> = self.sessions.iter().map(|s| s.id.as_str()).collect();
        others.retain(|id| *id != hello.id);
        others.sort_unstable();
        others.dedup();
        if others.len() >= MAX_PHONES {
            return Err(Refusal::Full);
        }
        let id = hello.id.clone();
        let number = self.number();
        let addresses = self.ports.iter().map(|p| p.address);
        let make = || Session::new(number, hello, &self.identity, addresses, now);
        let made = catch_unwind(AssertUnwindSafe(make));
        let (session, answer) = made.unwrap_or(Err(Refusal::Nonsense))?;
        self.remember(&session, now);
        self.sessions.push(session);
        let hint = self.known(&id).and_then(|k| k.hint);
        Ok(Welcome { answer, hint })
    }

    fn remember(&mut self, session: &Session, now: Instant) {
        if self.known(&session.id).is_some() {
            return;
        }
        if self.known.len() >= MAX_KNOWN {
            let unused = self.known.iter().position(|k| {
                !self.is_watched(&k.id) && !self.sessions.iter().any(|s| s.id == k.id)
            });
            self.known.remove(unused.unwrap_or(0));
        }
        let taken = |name: &str| self.known.iter().any(|k| k.name == name);
        let numbered = (2..).map(|n| format!("{} {n}", session.name));
        let name = std::iter::once(session.name.clone())
            .chain(numbered)
            .find(|name| !taken(name));
        self.known.push(Known {
            id: session.id.clone(),
            name: name.unwrap_or_default(),
            there: false,
            camera: CameraState::Fine,
            picture: now,
            told: false,
            hint: None,
        });
    }

    /// Something arrived from the page of session `at`.
    fn on(&mut self, at: usize, got: Got, now: Instant) {
        let session = &self.sessions[at];
        let (id, number) = (session.id.clone(), session.number);
        match got {
            Got::Open => {
                let page = session.page.clone();
                for other in 0..self.sessions.len() {
                    if other != at && self.sessions[other].id == id && !self.sessions[other].over {
                        // It is the same page that has connected again, or a second one, which
                        // must not go on trying.
                        let why = if self.sessions[other].page == page { "bye" } else { "replaced" };
                        self.close(other, why);
                    }
                }
                let home = self.trusted.as_ref().and_then(|t| t.address.clone());
                if let Some(home) = home {
                    self.say(at, &json!({ "t": "home", "url": home + &self.site.path() }));
                }
                if let Some(known) = self.known(&id) {
                    known.camera = CameraState::Fine;
                    known.hint = None;
                    known.picture = now;
                    known.told = false;
                }
                let watched = self.is_watched(&id);
                self.say(at, &json!({ "t": "watch", "on": watched }));
            }
            Got::Said(Said::Here) => self.say(at, &json!({ "t": "here" })),
            Got::Said(Said::Camera(state)) => {
                let Some(known) = self.known(&id) else { return };
                known.picture = now;
                if known.camera == state {
                    return;
                }
                known.camera = state;
                known.told = false;
                if let Some(problem) = words::camera(state) {
                    self.tell(&id, || News::Failed(problem.into()));
                }
            }
            Got::Said(Said::NoStill(still, state)) => {
                self.finish_take(number, still, Err(words::no_still(state).into()));
            }
            Got::Said(Said::Bye) => self.sessions[at].over = true,
            Got::Said(Said::Unknown) => {}
            Got::Live(jpeg) => {
                if let Some(known) = self.known(&id) {
                    known.picture = now;
                    known.told = false;
                }
                self.tell(&id, || News::Picture(jpeg.clone()));
            }
            Got::StillGrows => {
                if let Some(take) = self.takes.iter_mut().find(|t| t.session == number) {
                    take.moved = now;
                }
                if let Some(known) = self.known(&id) {
                    known.picture = now;
                }
            }
            Got::Still(still, jpeg) => self.finish_take(number, still, Ok(Photo { jpeg })),
        }
    }

    fn finish_take(&mut self, session: u64, number: u32, result: Result<Photo, String>) {
        let mut takes = self.takes.iter();
        // Not there if it came too late.
        if let Some(at) = takes.position(|t| t.session == session && t.number == number) {
            self.messenger.keep(self.takes.remove(at).promise, result);
        }
    }

    fn close(&mut self, at: usize, why: &str) {
        let (session, out) = (&mut self.sessions[at], &mut self.out);
        guarded(session, |s| s.close(why, Instant::now(), out));
        self.after(at, Vec::new(), Instant::now());
    }

    fn keep_sessions(&mut self, now: Instant) {
        for at in 0..self.sessions.len() {
            let session = &mut self.sessions[at];
            if session.due <= now && !session.over {
                let out = &mut self.out;
                let got = guarded(session, |s| s.tick(now, out));
                self.after(at, got, now);
            }
        }
        for at in (0..self.sessions.len()).rev() {
            let session = &self.sessions[at];
            let forget = if session.is_open() {
                // It may still come back if it was only the network.
                now.saturating_duration_since(session.heard) > Duration::from_secs(30)
            } else {
                now.saturating_duration_since(session.since) > self.setup.connect
            };
            if session.over || forget {
                self.forget_session(at);
            }
        }
        let mut lost = Vec::new();
        for known in &mut self.known {
            let there = self.sessions.iter().any(|s| s.id == known.id && s.is_there(now));
            if known.there && !there {
                lost.push(known.id.clone());
            }
            known.there = there;
        }
        for id in lost {
            self.tell(&id, || News::Failed(words::LOST.into()));
        }
    }

    fn forget_session(&mut self, at: usize) {
        let session = self.sessions.remove(at);
        if !session.is_open()
            && !session.over
            && let Some(known) = self.known(&session.id)
        {
            known.hint = if session.blocked {
                Some("blocked")
            } else if !session.reached {
                Some("silent")
            } else {
                None
            };
        }
    }

    fn keep_takes(&mut self, now: Instant) {
        let mut seen = Vec::new();
        for at in (0..self.takes.len()).rev() {
            let session = self.takes[at].session;
            if !self.sessions.iter().any(|s| s.number == session && s.is_there(now)) {
                seen.push(at);
            }
        }
        // They were found from the last to the first.
        let mut lost: Vec<Take> = seen.iter().map(|&at| self.takes.remove(at)).collect();
        while let Some(take) = lost.pop() {
            self.messenger.keep(take.promise, Err(words::LOST_STILL.into()));
        }

        let mut busy: Vec<u64> = Vec::new();
        let mut at = 0;
        while let Some(take) = self.takes.get_mut(at) {
            if busy.contains(&take.session) {
                at += 1;
                continue;
            }
            let begun = *take.begun.get_or_insert_with(|| {
                take.moved = now;
                now
            });
            if now - take.moved > self.setup.still || now - begun > self.setup.whole_still {
                let take = self.takes.remove(at);
                self.messenger.keep(take.promise, Err(words::SLOW_STILL.into()));
            } else {
                busy.push(take.session);
                at += 1;
            }
        }
    }

    fn keep_watchers(&mut self, now: Instant) {
        let mut silent = Vec::new();
        for at in 0..self.known.len() {
            let known = &self.known[at];
            let waited = now.saturating_duration_since(known.picture) > self.setup.picture;
            if waited && known.there && !known.told && self.is_watched(&known.id) {
                self.known[at].told = true;
                // Otherwise the watchers know the reason already.
                if self.known[at].camera == CameraState::Fine {
                    silent.push(self.known[at].id.clone());
                }
            }
        }
        for id in silent {
            self.tell(&id, || News::Failed(words::NO_PICTURES.into()));
        }
    }

    // The app

    fn obey(&mut self, order: Order) {
        match order {
            Order::Connect(hello, reply) => {
                // Fails only if the visitor has left.
                let _ = reply.send(self.connect(hello));
            }
            Order::Tried(door, blocked) => {
                if let Some(lan) = &mut self.lan {
                    lan.trying = false;
                    if lan.ip.is_some_and(|ip| door == SocketAddr::from((ip, lan.port))) {
                        lan.blocked = blocked;
                    }
                }
            }
            Order::Watch(number, id, ear) => {
                let news = match self.session_of(&id) {
                    None => Some(words::NOT_THERE),
                    Some(at) => {
                        if !self.is_watched(&id) {
                            self.say(at, &json!({ "t": "watch", "on": true }));
                            if let Some(known) = self.known(&id) {
                                known.picture = Instant::now();
                                known.told = false;
                            }
                        }
                        self.known(&id).and_then(|k| words::camera(k.camera))
                    }
                };
                if let Some(news) = news {
                    self.messenger.tell(&ear, News::Failed(news.into()));
                }
                self.watches.push(Watching { number, id, ear });
            }
            Order::Unwatch(number) => {
                let Some(at) = self.watches.iter().position(|w| w.number == number) else {
                    return;
                };
                let id = self.watches.remove(at).id;
                while let Some(at) = self.takes.iter().position(|t| t.watch == number) {
                    let take = self.takes.remove(at);
                    self.messenger.keep(take.promise, Err(words::NOT_WANTED.into()));
                }
                if !self.is_watched(&id)
                    && let Some(at) = self.session_of(&id)
                {
                    self.say(at, &json!({ "t": "watch", "on": false }));
                }
            }
            Order::Take(watch, promise) => {
                let watching = self.watches.iter().find(|w| w.number == watch);
                let Some(at) = watching.and_then(|w| self.session_of(&w.id)) else {
                    self.messenger.keep(promise, Err(words::NOT_THERE.into()));
                    return;
                };
                let session = self.sessions[at].number;
                if self.takes.iter().filter(|t| t.session == session).count() >= MAX_TAKES {
                    self.messenger.keep(promise, Err(words::TOO_MANY.into()));
                    return;
                }
                // Four billion are enough.
                let number = self.number() as u32;
                self.takes.push(Take {
                    number,
                    watch,
                    session,
                    promise,
                    begun: None,
                    moved: Instant::now(),
                });
                self.say(at, &json!({ "t": "take", "n": number }));
            }
            Order::Tunnel(number, news) => self.on_tunnel(number, news),
            Order::Quit => {}
            #[cfg(test)]
            Order::Cut(cut) => self.cut = cut,
            #[cfg(test)]
            Order::Slow(limit) => self.slow = (limit, 0.0, Instant::now()),
        }
    }

    #[cfg(test)]
    fn is_too_much(&mut self, count: usize) -> bool {
        let (limit, may_come, since) = &mut self.slow;
        if *limit == 0 {
            return false;
        }
        let more = since.elapsed().as_secs_f64() * *limit as f64;
        // What a router holds back for a moment.
        *may_come = (*may_come + more).min(100_000.0);
        *since = Instant::now();
        if *may_come < count as f64 {
            return true;
        }
        *may_come -= count as f64;
        false
    }

    fn say_goodbye(&mut self) {
        for at in 0..self.sessions.len() {
            self.close(at, "bye");
        }
        self.board.phones().clear();
    }

    // The way to the page

    fn on_tunnel(&mut self, number: u64, news: TunnelNews) {
        let Some(trusted) = &mut self.trusted else { return };
        if trusted.number != number {
            return;
        }
        match news {
            TunnelNews::Ready(address) => {
                trusted.note = None;
                trusted.failures = 0;
                trusted.again = None;
                let home = address.clone() + &self.site.path();
                trusted.address = Some(address);
                for at in 0..self.sessions.len() {
                    if self.sessions[at].is_open() {
                        self.say(at, &json!({ "t": "home", "url": home }));
                    }
                }
            }
            TunnelNews::Gone => self.tunnel_failed(words::NO_TUNNEL),
        }
    }

    fn tunnel_failed(&mut self, note: &str) {
        let Some(trusted) = &mut self.trusted else { return };
        let now = Instant::now();
        trusted.tunnel = None;
        if trusted.address.take().is_some() {
            // It has worked so far, so a new one will most likely work too.
            trusted.patience = now + self.setup.tunnel;
        } else {
            trusted.note = Some(note.into());
        }
        let wait = self.setup.retry[trusted.failures.min(self.setup.retry.len() - 1)];
        trusted.failures += 1;
        trusted.again = Some(now + wait);
    }

    fn keep_tunnel(&mut self, now: Instant) {
        let number = self.last_number + 1;
        let Some(trusted) = &mut self.trusted else { return };
        if trusted.again.is_some_and(|again| again <= now) {
            // Also ends one that is still trying.
            trusted.tunnel = None;
            self.last_number = number;
            trusted.number = number;
            let orders = self.orders.clone();
            let news = move |news| orders.send(Order::Tunnel(number, news));
            match Tunnel::start(&trusted.program, trusted.port, news) {
                Ok(tunnel) => {
                    trusted.tunnel = Some(tunnel);
                    // If nothing is heard from it for a very long time.
                    trusted.again = Some(now + 4 * self.setup.tunnel);
                }
                Err(_) => self.tunnel_failed(words::NO_CLOUDFLARED),
            }
        }
        let Some(trusted) = &mut self.trusted else { return };
        if trusted.address.is_none() && trusted.note.is_none() && trusted.patience <= now {
            trusted.note = Some(words::NO_TUNNEL.into());
        }
    }

    fn publish(&mut self) {
        let invitation = match &self.trusted {
            Some(Trusted { address: Some(address), .. }) => Invitation::Ready {
                url: address.clone() + &self.site.path(),
                warns: false,
                note: None,
                blocked: false,
            },
            Some(Trusted { note: None, .. }) => Invitation::Starting,
            Some(Trusted { note, .. }) => {
                let note = note.clone();
                self.lan_invitation(note)
            }
            None => self.lan_invitation(None),
        };
        let mut changed = false;
        {
            let mut shown = self.board.invitation();
            if *shown != invitation {
                *shown = invitation;
                changed = true;
            }
        }
        {
            let mut shown = self.board.phones();
            let there = || self.known.iter().filter(|k| k.there);
            if !there().map(|k| &k.id).eq(shown.iter().map(|p| &p.id)) {
                *shown = there()
                    .map(|k| Phone {
                        id: k.id.clone(),
                        name: k.name.clone(),
                    })
                    .collect();
                changed = true;
            }
        }
        if changed {
            self.messenger.wake();
        }
    }

    fn lan_invitation(&mut self, note: Option<String>) -> Invitation {
        if self.lan.is_none() {
            match self.open_door(Ipv4Addr::UNSPECIFIED, LAN_DOOR) {
                Ok((door, port)) => {
                    self.lan = Some(Lan {
                        door,
                        port,
                        ip: None,
                        certificate: None,
                        blocked: false,
                        trying: false,
                    });
                }
                Err(error) => return Invitation::Failed(words::broken(&error.to_string())),
            }
        }
        let ip = lan::page_address(&self.addresses);
        let (Some(lan), Some(ip)) = (&mut self.lan, ip) else {
            return Invitation::Failed(words::NO_NETWORK.into());
        };
        if lan.ip != Some(ip) {
            match own_certificate(ip) {
                Ok(certificate) => lan.certificate = Some(certificate),
                Err(error) => return Invitation::Failed(words::broken(&error)),
            }
            (lan.ip, lan.blocked) = (Some(ip), false);
            self.try_the_door();
        }
        let Some(lan) = &self.lan else { return Invitation::Starting };
        // One that is here has found the way.
        let blocked = lan.blocked && !self.known.iter().any(|k| k.there);
        Invitation::Ready {
            url: format!("https://{ip}:{}{}", lan.port, self.site.path()),
            warns: true,
            note,
            blocked,
        }
    }
}

/// str0m is meant never to panic, but if it does, it is over only for this phone.
fn guarded<T: Default>(session: &mut Session, call: impl FnOnce(&mut Session) -> T) -> T {
    catch_unwind(AssertUnwindSafe(|| call(session))).unwrap_or_else(|_| {
        session.over = true;
        T::default()
    })
}

/// 130 random bits in letters and digits that are easy to tell apart.
fn secret() -> Option<String> {
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut random = [0; 26];
    aws_lc_rs::rand::fill(&mut random).ok()?;
    Some(random.iter().map(|b| char::from(LETTERS[usize::from(b % 32)])).collect())
}
