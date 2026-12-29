//! Which of a camera's video formats to use.

/// Stills matter more than frame rate, but the live view must stay usable.
const MIN_FPS: u32 = 15;
const MAX_WIDTH: u32 = 3840;
/// Rates above this bring nothing, so they do not count in a format's favour.
pub const TARGET_FPS: u32 = 30;

#[derive(Debug, Clone, Copy)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub max_fps: f64,
    /// Ordinary 8-bit video, as opposed to e.g. 10-bit HDR.
    pub eight_bit: bool,
}

/// Index of the best format: the widest that is fast enough and not too large. Of equally wide
/// ones it is the 16:9 one, or else the tallest.
///
/// Width goes first because some built-in cameras offer square formats with slightly more pixels
/// than 1920x1080, which are the wrong shape for a film. iPhones offer 1920x1440 as well.
pub fn best_format(formats: &[Format]) -> Option<usize> {
    let fps = |format: &Format| format.max_fps.round() as u32;
    let fits = |format: &Format| format.width <= MAX_WIDTH;
    let usable = |format: &Format| fits(format) && fps(format) >= MIN_FPS;
    let size = |format: &Format| (format.width, is_16_9(format), format.height);
    let indexed = || formats.iter().enumerate();
    let best = indexed()
        .filter(|(_, format)| usable(format))
        .max_by_key(|(_, f)| (size(f), fps(f).min(TARGET_FPS), f.eight_bit));
    // Only slow or oversized formats: prefer a sensible size, then speed.
    let fallback = || indexed().max_by_key(|(_, f)| (fits(f), fps(f), size(f)));
    best.or_else(fallback).map(|(index, _)| index)
}

/// Within 1%, because heights such as 1088 or 766 are rounded to suit the encoder.
fn is_16_9(format: &Format) -> bool {
    let (width, height) = (u64::from(format.width) * 9, u64::from(format.height) * 16);
    width.abs_diff(height) * 100 <= height
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(width: u32, height: u32, max_fps: f64) -> Format {
        Format {
            width,
            height,
            max_fps,
            eight_bit: true,
        }
    }

    #[test]
    fn picks_the_largest_that_is_fast_enough() {
        let formats = [
            format(640, 480, 60.0),
            format(1920, 1080, 30.0),
            format(2592, 1944, 15.0),
            format(3264, 2448, 8.0),
            format(4096, 2160, 30.0),
        ];
        assert_eq!(best_format(&formats), Some(2));
    }

    /// The formats of a MacBook Pro's built-in camera.
    #[test]
    fn prefers_a_wide_format_to_a_square_or_upright_one() {
        let formats = [
            (640, 480),
            (1280, 720),
            (1760, 1328),
            (1328, 1760),
            (1552, 1552),
            (1920, 1080),
            (1080, 1920),
        ]
        .map(|(width, height)| format(width, height, 30.0));
        assert_eq!(best_format(&formats), Some(5));
    }

    #[test]
    fn of_equally_wide_formats_prefers_16_9_then_the_tallest() {
        let best = |sizes: &[(u32, u32)]| {
            let formats: Vec<Format> = sizes.iter().map(|&(w, h)| format(w, h, 30.0)).collect();
            sizes[best_format(&formats).unwrap()]
        };
        let iphone = [(1280, 720), (1920, 1440), (1920, 1080), (1440, 1440)];
        assert_eq!(best(&iphone), (1920, 1080));
        assert_eq!(best(&[(1920, 1440), (1920, 1088)]), (1920, 1088));
        assert_eq!(
            best(&[(1600, 900), (1920, 1200), (1920, 1440)]),
            (1920, 1440)
        );

        // Also when every format is slow.
        let slow = [format(1920, 1440, 10.0), format(1920, 1080, 10.0)];
        assert_eq!(best_format(&slow), Some(1));
    }

    #[test]
    fn breaks_ties_by_speed_up_to_the_target_then_bit_depth() {
        let hdr = Format {
            eight_bit: false,
            ..format(1920, 1080, 60.0)
        };
        let formats = [format(1920, 1080, 15.0), hdr, format(1920, 1080, 30.0), hdr];
        assert_eq!(best_format(&formats), Some(2));
    }

    #[test]
    fn falls_back_when_nothing_is_ideal() {
        assert_eq!(best_format(&[]), None);
        let formats = [
            format(4096, 2160, 30.0),
            format(1600, 1200, 5.0),
            format(1280, 720, 10.0),
        ];
        assert_eq!(best_format(&formats), Some(2));
    }
}
