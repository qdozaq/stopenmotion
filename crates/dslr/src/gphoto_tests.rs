use std::mem::offset_of;

use super::*;
use crate::fake;

/// Printed by a C program that was compiled with the headers of libgphoto2 2.5.34.
#[test]
fn layouts_are_those_of_the_headers() {
    assert_eq!(size_of::<Abilities>(), 2504);
    assert_eq!(offset_of!(Abilities, port), 132);
    assert_eq!(offset_of!(Abilities, operations), 392);
    assert_eq!(offset_of!(Abilities, usb_vendor), 404);
    assert_eq!(offset_of!(Abilities, library), 424);
    assert_eq!(offset_of!(Abilities, id), 1448);
    assert_eq!(offset_of!(Abilities, device_type), 2472);
    assert_eq!(size_of::<RawPath>(), 1152);
    assert_eq!(offset_of!(RawPath, folder), 128);
    assert_eq!(size_of::<Storage>(), 808);
    assert_eq!(offset_of!(Storage, folder), 4);
    assert_eq!(offset_of!(Storage, kind), 772);
    assert_eq!(offset_of!(Storage, capacity), 784);
}

#[test]
fn the_library_that_the_user_chose_comes_first() {
    let places = places(Some(OsStr::new("/x/y.dylib")));
    assert_eq!(places[0], PathBuf::from("/x/y.dylib"));
    assert!(places[1].starts_with(if cfg!(target_os = "macos") { "/opt/homebrew/lib" } else { "/usr/local/lib" }));
    let nowhere = PathBuf::from("/nowhere/libgphoto2.dylib");
    assert!(first_that_loads(vec![nowhere.clone(), fake::library_path()]).is_ok());

    let Err(why) = first_that_loads(vec![nowhere]) else {
        panic!("loaded")
    };
    assert!(why.contains("brew install libgphoto2"), "{why}");
}

#[test]
fn a_library_that_does_not_work_is_told_from_one_that_is_missing() {
    // Something else that can be loaded, and something that cannot.
    let source = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src/fake.c"));
    let Err(why) = first_that_loads(vec![source]) else {
        panic!("loaded")
    };
    assert!(why.contains("brew reinstall libgphoto2"), "{why}");
}

#[test]
fn asking_whether_it_is_missing_is_quick() {
    let _ = crate::missing();
    let started = Instant::now();
    for _ in 0..1000 {
        let _ = crate::missing();
    }
    assert!(started.elapsed() < Duration::from_millis(500));
}
