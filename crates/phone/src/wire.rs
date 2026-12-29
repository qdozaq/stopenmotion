//! What a phone sends over the data channels. All of it is untrusted.
//!
//! Pictures come in pieces, because browsers do not send big messages reliably. A piece is the
//! number of the picture (4 bytes), its own place (2), how many there are (2), then JPEG data.

use serde_json::Value;

const HEADER: usize = 8;

/// Largest live picture. One of 1280 x 960 with a lot of detail has 0.5 MB.
const MAX_LIVE: usize = 2 << 20;
const MAX_LIVE_PIECES: u16 = 256;
/// Largest side of a live picture.
const MAX_LIVE_SIDE: u32 = 2048;

/// Largest still. One of 3840 x 2160 that is nothing but noise has 12 MB.
const MAX_STILL: usize = 48 << 20;
/// Most pixels of a still, so that nobody can have the app unpack gigabytes.
const MAX_STILL_PIXELS: u64 = 64_000_000;

const MAX_TEXT: usize = 2048;

/// The phone broke the rules, so there is no point in listening to it any longer.
#[derive(Debug, PartialEq, Eq)]
pub struct Nonsense;

struct Piece<'a> {
    number: u32,
    index: u16,
    count: u16,
    data: &'a [u8],
}

impl Piece<'_> {
    fn read(message: &[u8]) -> Result<Piece<'_>, Nonsense> {
        let (header, data) = message.split_first_chunk::<HEADER>().ok_or(Nonsense)?;
        let [n0, n1, n2, n3, i0, i1, c0, c1] = *header;
        let piece = Piece {
            number: u32::from_be_bytes([n0, n1, n2, n3]),
            index: u16::from_be_bytes([i0, i1]),
            count: u16::from_be_bytes([c0, c1]),
            data,
        };
        if piece.index < piece.count && !data.is_empty() {
            Ok(piece)
        } else {
            Err(Nonsense)
        }
    }
}

/// Puts live pictures together. Their pieces may come in any order or not at all.
#[derive(Default)]
pub struct LivePictures {
    /// Number of the last complete picture. Older ones are of no use any more.
    done: Option<u32>,
    open: Vec<Open>,
}

struct Open {
    number: u32,
    pieces: Vec<Option<Vec<u8>>>,
    missing: usize,
    size: usize,
}

impl LivePictures {
    /// The number of the picture and its JPEG, if this piece completes it.
    pub fn add(&mut self, message: &[u8]) -> Result<Option<(u32, Vec<u8>)>, Nonsense> {
        let piece = Piece::read(message)?;
        if piece.count > MAX_LIVE_PIECES {
            return Err(Nonsense);
        }
        if self.done.is_some_and(|done| piece.number <= done) {
            return Ok(None);
        }
        let at = match self.open.iter().position(|o| o.number == piece.number) {
            Some(at) => at,
            None => {
                // The phone has no more than three on their way.
                if self.open.len() >= 4 {
                    let oldest = (0..self.open.len()).min_by_key(|&i| self.open[i].number);
                    self.open.swap_remove(oldest.unwrap_or(0));
                }
                self.open.push(Open {
                    number: piece.number,
                    pieces: vec![None; piece.count.into()],
                    missing: piece.count.into(),
                    size: 0,
                });
                self.open.len() - 1
            }
        };
        let open = &mut self.open[at];
        if open.pieces.len() != usize::from(piece.count) {
            return Err(Nonsense);
        }
        let place = &mut open.pieces[usize::from(piece.index)];
        if place.is_some() {
            return Err(Nonsense);
        }
        open.missing -= 1;
        open.size += piece.data.len();
        *place = Some(piece.data.to_vec());
        if open.size > MAX_LIVE {
            return Err(Nonsense);
        }
        if open.missing > 0 {
            return Ok(None);
        }
        let pieces: Vec<Vec<u8>> = open.pieces.iter_mut().filter_map(Option::take).collect();
        let jpeg = pieces.concat();
        self.done = Some(piece.number);
        self.open.retain(|o| o.number > piece.number);
        let (width, height) = jpeg_size(&jpeg).ok_or(Nonsense)?;
        if width.max(height) > MAX_LIVE_SIDE {
            return Err(Nonsense);
        }
        Ok(Some((piece.number, jpeg)))
    }
}

/// Puts stills together. Their pieces come in order.
#[derive(Default)]
pub struct Stills {
    number: u32,
    next: u16,
    count: u16,
    jpeg: Vec<u8>,
}

impl Stills {
    /// The number of the still and its JPEG, if this piece completes it.
    pub fn add(&mut self, message: &[u8]) -> Result<Option<(u32, Vec<u8>)>, Nonsense> {
        let piece = Piece::read(message)?;
        if piece.index == 0 {
            self.number = piece.number;
            self.count = piece.count;
            self.jpeg = Vec::new();
        } else if (piece.number, piece.index, piece.count) != (self.number, self.next, self.count) {
            return Err(Nonsense);
        }
        self.jpeg.extend_from_slice(piece.data);
        if self.jpeg.len() > MAX_STILL {
            return Err(Nonsense);
        }
        // At the last piece this is `count`, which no index can have.
        self.next = piece.index + 1;
        if self.next < self.count {
            return Ok(None);
        }
        let jpeg = std::mem::take(&mut self.jpeg);
        let (width, height) = jpeg_size(&jpeg).ok_or(Nonsense)?;
        if u64::from(width) * u64::from(height) > MAX_STILL_PIXELS {
            return Err(Nonsense);
        }
        Ok(Some((self.number, jpeg)))
    }
}

/// Width and height of a JPEG that has a beginning and an end. Does not look at the picture.
pub fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    if !jpeg.ends_with(&[0xff, 0xd9]) {
        return None;
    }
    let mut rest = jpeg.strip_prefix(&[0xff, 0xd8])?;
    loop {
        let [0xff, marker, high, low, after @ ..] = rest else {
            return None;
        };
        match marker {
            // Start of frame, apart from three others in the same range.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                let [_bits, h1, h0, w1, w0, ..] = after else {
                    return None;
                };
                let width = u16::from_be_bytes([*w1, *w0]);
                let height = u16::from_be_bytes([*h1, *h0]);
                return (width > 0 && height > 0).then_some((width.into(), height.into()));
            }
            // The picture data starts without a frame.
            0xda => return None,
            _ => {
                let length = usize::from(u16::from_be_bytes([*high, *low]));
                rest = after.get(length.checked_sub(2)?..)?;
            }
        }
    }
}

/// How the camera of a phone is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraState {
    Fine,
    /// The page is not on the screen, so the browser gives it no pictures.
    Hidden,
    /// The user or the browser does not let the page use the camera.
    Denied,
    Busy,
    Missing,
    /// Gives no pictures for another reason.
    Stopped,
}

/// Short messages of the page.
#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    /// Sent all the time to show that the phone is there.
    Here,
    Camera(CameraState),
    /// It could not take the still with this number.
    NoStill(u32, CameraState),
    /// The page is being closed or loaded again.
    Bye,
    /// Something of a newer or older page. Harmless.
    Unknown,
}

impl Said {
    pub fn read(text: &[u8]) -> Result<Said, Nonsense> {
        if text.len() > MAX_TEXT {
            return Err(Nonsense);
        }
        let message: Value = serde_json::from_slice(text).map_err(|_| Nonsense)?;
        let camera = || match message["camera"].as_str() {
            Some("fine") => CameraState::Fine,
            Some("hidden") => CameraState::Hidden,
            Some("denied") => CameraState::Denied,
            Some("busy") => CameraState::Busy,
            Some("missing") => CameraState::Missing,
            _ => CameraState::Stopped,
        };
        Ok(match message["t"].as_str().ok_or(Nonsense)? {
            "here" => Said::Here,
            "camera" => Said::Camera(camera()),
            "nostill" => {
                let number = message["n"].as_u64().and_then(|n| n.try_into().ok());
                Said::NoStill(number.ok_or(Nonsense)?, camera())
            }
            "bye" => Said::Bye,
            _ => Said::Unknown,
        })
    }
}

/// What the page sends to connect.
#[derive(Debug, PartialEq, Eq)]
pub struct Hello {
    /// Of the phone; stays the same.
    pub id: String,
    /// Of the page; another one each time it is loaded.
    pub page: String,
    pub name: String,
    /// The WebRTC offer.
    pub offer: String,
}

pub const MAX_HELLO: usize = 48 << 10;

impl Hello {
    pub fn read(body: &[u8]) -> Result<Hello, Nonsense> {
        if body.len() > MAX_HELLO {
            return Err(Nonsense);
        }
        let hello: Value = serde_json::from_slice(body).map_err(|_| Nonsense)?;
        let text = |key: &str| hello[key].as_str().ok_or(Nonsense);
        let id = |key: &str| {
            let id = text(key)?;
            let fine = (16..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric());
            fine.then(|| id.to_owned()).ok_or(Nonsense)
        };
        let offer = text("offer")?;
        // Only data channels: a phone has no business to send sound or video.
        let mut media = offer.lines().filter(|line| line.starts_with("m="));
        if !media.next().is_some_and(|m| m.starts_with("m=application ")) || media.next().is_some() {
            return Err(Nonsense);
        }
        Ok(Hello {
            id: id("id")?,
            page: id("page")?,
            name: clean_name(hello["name"].as_str().unwrap_or_default()),
            offer: offer.to_owned(),
        })
    }
}

/// Letters, digits and what is usual in names of phones, not too long.
fn clean_name(name: &str) -> String {
    let words: String = name
        .chars()
        .take(200)
        .map(|c| if c.is_alphanumeric() || "-_.+()'".contains(c) { c } else { ' ' })
        .collect();
    let mut clean = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = clean.char_indices().nth(30) {
        clean.truncate(end);
    }
    let clean = clean.trim_end();
    if clean.is_empty() { "Phone".into() } else { clean.into() }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
