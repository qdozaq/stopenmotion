use super::*;

fn device(vendor: u16, product: u16, text: &str, plugged: u64) -> Device {
    Device {
        vendor,
        product,
        product_text: text.into(),
        plugged,
        ..Device::default()
    }
}

fn name_of(vendor: u16, product: u16, maker: &str, text: &str) -> String {
    let mut device = device(vendor, product, text, 1);
    device.maker_text = maker.into();
    name(&device)
}

#[test]
fn names_say_maker_and_model() {
    let canon = "Canon Digital Camera";
    assert_eq!(name_of(CANON, 0x32f5, "Canon Inc.", canon), "Canon EOS R6");
    assert_eq!(name_of(CANON, 0xffff, "Canon Inc.", canon), "Canon camera");
    assert_eq!(
        name_of(CANON, 0xffff, "Canon Inc.", "Canon EOS R9"),
        "Canon EOS R9"
    );
    assert_eq!(
        name_of(NIKON, 0x0437, "NIKON", "NIKON DSC D750"),
        "Nikon D750"
    );
    assert_eq!(
        name_of(NIKON, 0x0450, "Nikon Corporation", "NIKON DSC Z 6_2"),
        "Nikon Z 6 2"
    );
    assert_eq!(name_of(SONY, 1, "Sony", "ILCE-7M3"), "Sony ILCE-7M3");
    assert_eq!(
        name_of(FUJIFILM, 0x02fc, "FUJIFILM", "USB PTP Camera"),
        "Fujifilm X-T5"
    );
    assert_eq!(
        name_of(FUJIFILM, 0xffff, "FUJIFILM", "USB PTP Camera"),
        "Fujifilm camera"
    );
    assert_eq!(
        name_of(0x1234, 1, " Acme\0", "Best Camera 3"),
        "Acme Best 3"
    );
    assert_eq!(name_of(0x1234, 1, "", ""), "camera");
}

#[test]
fn tables_are_sorted() {
    for table in [names::CANON, names::FUJIFILM] {
        assert!(table.is_sorted_by(|a, b| a.0 < b.0));
    }
}

#[test]
fn phones_and_players_are_left_out() {
    for (vendor, text, camera) in [
        (CANON, "Canon Digital Camera", true),
        (NIKON, "NIKON DSC D750", true),
        (SONY, "ILCE-7M3", true),
        (SONY, "WALKMAN", false),
        (SONY, "NW-A45", false),
        (0x05ac, "iPhone", false),
        (0x05ac, "Apple Camera", false),
        (0x18d1, "Pixel 9", false),
        (0x04e8, "SAMSUNG_Android", false),
        (0x04e8, "Galaxy S24", false),
        (0x0fce, "Xperia 1 (Camera)", false),
        (0x2717, "Redmi Note", false),
        (0x04e8, "NX1 Camera", true),
        (0x1234, "USB PTP Camera", true),
        (0x1234, "", false),
    ] {
        assert_eq!(is_camera(&device(vendor, 1, text, 1)), camera, "{text}");
    }
}

fn ids(found: &[(Found, Device)]) -> Vec<(&str, u64)> {
    let ids = found.iter().map(|(f, d)| (f.id.as_str(), d.plugged));
    ids.collect()
}

#[test]
fn ids_come_from_the_serial_number() {
    let mut camera = device(CANON, 0x32f5, "", 5);
    camera.serial = "0123".into();
    camera.port = "usb:001,002".into();
    let first = identify(vec![camera.clone()], &mut HashMap::new());
    assert_eq!(first[0].0.id, "04a9:32f5:0123");
    // Another port, another day.
    camera.port = "usb:002,009".into();
    camera.plugged = 77;
    let second = identify(vec![camera], &mut HashMap::new());
    assert_eq!(first[0].0, second[0].0);
}

#[test]
fn cameras_without_serial_numbers_do_not_collide_or_swap() {
    let [a, b, c] = [3, 8, 9].map(|plugged| device(CANON, 1, "", plugged));
    let mut known = HashMap::new();
    let found = identify(vec![b.clone(), a.clone()], &mut known);
    assert_eq!(ids(&found), [("04a9:0001:", 3), ("04a9:0001:#2", 8)]);
    // The first one is unplugged: the other keeps its id.
    let found = identify(vec![b.clone()], &mut known);
    assert_eq!(ids(&found), [("04a9:0001:#2", 8)]);
    // One is plugged in again, and gets the id that is free.
    let found = identify(vec![b, c], &mut known);
    assert_eq!(ids(&found), [("04a9:0001:#2", 8), ("04a9:0001:", 9)]);
    assert_eq!(known.len(), 2);
}

/// There may be no USB device at all, but what is there must be readable.
#[cfg(target_os = "macos")]
#[test]
fn devices_are_read() {
    let started = std::time::Instant::now();
    for device in everything() {
        assert!(device.vendor != 0 && device.plugged != 0, "{device:?}");
        assert!(device.port.starts_with("usb:"), "{device:?}");
    }
    let _ = cameras();
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}
