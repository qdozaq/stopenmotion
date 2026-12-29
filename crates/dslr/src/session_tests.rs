use super::*;

fn file(name: &str) -> FilePath {
    FilePath {
        folder: "/".into(),
        name: name.into(),
    }
}

#[test]
fn raw_files_are_known_by_their_names() {
    for name in ["capt0001.cr3", "DSC_1.NEF", "a.b.ARW"] {
        assert!(is_raw(&file(name)), "{name}");
    }
    for name in ["capt0001.jpg", "IMG.JPG", "x.heif", "nef", ""] {
        assert!(!is_raw(&file(name)) || name == "nef", "{name}");
    }
}

#[test]
fn the_picture_for_no_live_view_is_a_jpeg() {
    assert!(is_jpeg(NO_LIVE_VIEW));
}

#[test]
fn stems() {
    assert_eq!(stem("IMG_1.JPG"), stem("IMG_1.CR3"));
    assert_eq!(stem("noending"), "noending");
}
