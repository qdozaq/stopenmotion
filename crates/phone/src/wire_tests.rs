use super::*;
use crate::testing::jpeg;

fn piece(number: u32, index: u16, count: u16, data: &[u8]) -> Vec<u8> {
    let mut piece = number.to_be_bytes().to_vec();
    piece.extend(index.to_be_bytes());
    piece.extend(count.to_be_bytes());
    piece.extend(data);
    piece
}

fn pieces(number: u32, jpeg: &[u8], size: usize) -> Vec<Vec<u8>> {
    let count = jpeg.len().div_ceil(size) as u16;
    let parts = jpeg.chunks(size).enumerate();
    parts.map(|(i, part)| piece(number, i as u16, count, part)).collect()
}

/// Always the same numbers, so that a failure can be repeated.
fn numbers(mut seed: u64) -> impl FnMut() -> u64 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    }
}

#[test]
fn live_pieces_may_come_in_any_order() {
    let mut live = LivePictures::default();
    let one = jpeg(1280, 720, 500);
    let mut parts = pieces(7, &one, 100);
    parts.reverse();
    let last = parts.pop().unwrap();
    for part in parts {
        assert_eq!(live.add(&part), Ok(None));
    }
    assert_eq!(live.add(&last), Ok(Some((7, one))));
}

#[test]
fn a_late_live_picture_is_dropped() {
    let mut live = LivePictures::default();
    let (old, new) = (jpeg(640, 360, 300), jpeg(640, 360, 400));
    let (old_parts, new_parts) = (pieces(1, &old, 200), pieces(2, &new, 1000));
    assert_eq!(live.add(&old_parts[0]), Ok(None));
    assert_eq!(live.add(&new_parts[0]), Ok(Some((2, new))));
    for part in &old_parts {
        assert_eq!(live.add(part), Ok(None));
    }
    assert!(live.open.is_empty());
}

#[test]
fn unfinished_live_pictures_do_not_pile_up() {
    let mut live = LivePictures::default();
    for number in 0..10_000 {
        assert_eq!(live.add(&piece(number, 0, 200, &[1; 1000])), Ok(None));
    }
    assert!(live.open.len() <= 4);
    // The newest one is still among them.
    assert!(live.open.iter().any(|o| o.number == 9999));
}

#[test]
fn live_nonsense_is_refused() {
    let add = |message: &[u8]| LivePictures::default().add(message);
    assert_eq!(add(&[]), Err(Nonsense));
    assert_eq!(add(&[0; 8]), Err(Nonsense));
    assert_eq!(add(&piece(1, 0, 1, &[])), Err(Nonsense));
    assert_eq!(add(&piece(1, 1, 1, &[1])), Err(Nonsense));
    assert_eq!(add(&piece(1, 0, u16::MAX, &[1])), Err(Nonsense));
    // Not a JPEG, and one that is far too large when unpacked.
    assert_eq!(add(&piece(1, 0, 1, b"hello")), Err(Nonsense));
    assert_eq!(add(&piece(1, 0, 1, &jpeg(65535, 65535, 0))), Err(Nonsense));
    assert_eq!(add(&piece(1, 0, 1, &jpeg(0, 10, 0))), Err(Nonsense));

    let mut live = LivePictures::default();
    assert_eq!(live.add(&piece(1, 0, 3, &[1])), Ok(None));
    assert_eq!(live.add(&piece(1, 0, 3, &[1])), Err(Nonsense), "the same again");
    assert_eq!(live.add(&piece(1, 1, 4, &[1])), Err(Nonsense), "another count");

    let mut live = LivePictures::default();
    let big = vec![0; 200_000];
    let result = (0..20).map(|i| live.add(&piece(1, i, 20, &big))).find(Result::is_err);
    assert_eq!(result, Some(Err(Nonsense)));
}

#[test]
fn stills_come_whole_and_in_order() {
    let mut stills = Stills::default();
    for number in [3, 4, 9] {
        let one = jpeg(3840, 2160, 50_000 + number as usize);
        let parts = pieces(number, &one, 16_384);
        let (last, first) = parts.split_last().unwrap();
        for part in first {
            assert_eq!(stills.add(part), Ok(None));
        }
        assert_eq!(stills.add(last), Ok(Some((number, one))));
    }
}

#[test]
fn still_nonsense_is_refused() {
    let add = |messages: &[Vec<u8>]| {
        let mut stills = Stills::default();
        messages.iter().map(|m| stills.add(m)).find(Result::is_err)
    };
    assert_eq!(add(&[piece(1, 1, 3, &[1])]), Some(Err(Nonsense)), "starts in the middle");
    let gap = [piece(1, 0, 3, &[1]), piece(1, 2, 3, &[1])];
    assert_eq!(add(&gap), Some(Err(Nonsense)));
    let other = [piece(1, 0, 3, &[1]), piece(2, 1, 3, &[1])];
    assert_eq!(add(&other), Some(Err(Nonsense)));
    assert_eq!(add(&[piece(1, 0, 1, &jpeg(20_000, 20_000, 0))]), Some(Err(Nonsense)));
    let endless: Vec<_> = (0..300).map(|i| piece(1, i, u16::MAX, &[0; 200_000])).collect();
    assert_eq!(add(&endless), Some(Err(Nonsense)));
}

#[test]
fn random_bytes_do_no_harm() {
    let mut next = numbers(42);
    let mut live = LivePictures::default();
    let mut stills = Stills::default();
    for _ in 0..200_000 {
        let length = next() % 40;
        let mut message: Vec<u8> = (0..length).map(|_| next() as u8).collect();
        if next().is_multiple_of(2) && message.len() > 8 {
            // Close to something that makes sense.
            message[..4].copy_from_slice(&(next() as u32 % 4).to_be_bytes());
            message[4..8].copy_from_slice(&[0, next() as u8 % 3, 0, next() as u8 % 4]);
        }
        let _ = live.add(&message);
        let _ = stills.add(&message);
        let _ = jpeg_size(&message);
        let _ = Said::read(&message);
        let _ = Hello::read(&message);
    }
    // And JPEGs with something wrong.
    let good = jpeg(1920, 1080, 100);
    for _ in 0..200_000 {
        let mut bad = good.clone();
        for _ in 0..next() % 4 + 1 {
            let at = next() as usize % bad.len();
            bad[at] = next() as u8;
        }
        bad.truncate(next() as usize % (bad.len() + 1));
        let _ = jpeg_size(&bad);
    }
}

#[test]
fn reads_the_size_of_a_jpeg() {
    assert_eq!(jpeg_size(&jpeg(3840, 2160, 10)), Some((3840, 2160)));
    let whole = jpeg(3840, 2160, 10);
    for end in 0..whole.len() {
        assert_eq!(jpeg_size(&whole[..end]), None, "cut at {end}");
    }
}

#[test]
fn reads_what_the_page_says() {
    let read = |text: &str| Said::read(text.as_bytes());
    assert_eq!(read(r#"{"t":"here"}"#), Ok(Said::Here));
    let hidden = r#"{"t":"camera","camera":"hidden"}"#;
    assert_eq!(read(hidden), Ok(Said::Camera(CameraState::Hidden)));
    assert_eq!(read(r#"{"t":"camera"}"#), Ok(Said::Camera(CameraState::Stopped)));
    let none = r#"{"t":"nostill","n":5,"camera":"fine"}"#;
    assert_eq!(read(none), Ok(Said::NoStill(5, CameraState::Fine)));
    assert_eq!(read(r#"{"t":"something new"}"#), Ok(Said::Unknown));
    for bad in ["", "7", "[]", "{}", r#"{"t":7}"#, r#"{"t":"nostill"}"#, r#"{"t":"nostill","n":-1}"#,
        r#"{"t":"nostill","n":99999999999}"#, "{\"t\":\"here\"", "\u{0}"] {
        assert_eq!(read(bad), Err(Nonsense), "{bad}");
    }
    assert_eq!(read(&"[".repeat(2000)), Err(Nonsense));
    assert_eq!(read(&format!(r#"{{"t":"{}"}}"#, "x".repeat(3000))), Err(Nonsense));
}

#[test]
fn reads_a_hello() {
    let hello = |id: &str, offer: &str| {
        let text = json(id, offer);
        Hello::read(text.as_bytes())
    };
    fn json(id: &str, offer: &str) -> String {
        serde_json::json!({ "id": id, "page": "p".repeat(32), "name": "Pixel 9", "offer": offer })
            .to_string()
    }
    let id = "a".repeat(32);
    let data = "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n";
    assert_eq!(hello(&id, data).unwrap().name, "Pixel 9");
    assert_eq!(hello("short", data), Err(Nonsense));
    assert_eq!(hello("../../../../etc/passwd", data), Err(Nonsense));
    assert_eq!(hello(&"a".repeat(65), data), Err(Nonsense));
    assert_eq!(hello(&id, ""), Err(Nonsense));
    let video = format!("{data}m=video 9 UDP/TLS/RTP/SAVPF 96\r\n");
    assert_eq!(hello(&id, &video), Err(Nonsense));
    assert_eq!(hello(&id, &format!("{data}{}", "a=x\r\n".repeat(20_000))), Err(Nonsense));
}

#[test]
fn cleans_names() {
    for (name, clean) in [
        ("iPhone", "iPhone"),
        ("  Pixel   9 Pro ", "Pixel 9 Pro"),
        ("", "Phone"),
        ("\u{202e}\n\t", "Phone"),
        ("<b>Hi</b>\0", "b Hi b"),
        ("Mein Händi (2)", "Mein Händi (2)"),
        ("電話", "電話"),
    ] {
        assert_eq!(clean_name(name), clean);
    }
    assert_eq!(clean_name(&"é".repeat(5000)), "é".repeat(30));
}
