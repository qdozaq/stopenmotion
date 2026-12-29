//! BGRA to RGBA through Accelerate, whose speed does not depend on our own optimisation level.

use std::ffi::c_void;

#[repr(C)]
struct VImageBuffer {
    data: *mut c_void,
    height: usize,
    width: usize,
    row_bytes: usize,
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vImagePermuteChannelsWithMaskedInsert_ARGB8888(
        src: *const VImageBuffer,
        dest: *const VImageBuffer,
        permute_map: *const u8,
        copy_mask: u8,
        background_color: *const u8,
        flags: u32,
    ) -> isize;
}

/// Converts rows that are `stride` bytes apart into tightly packed opaque RGBA.
/// Returns false, leaving `rgba` unspecified, if the sizes do not fit together.
pub fn bgra_to_rgba(
    bgra: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    rgba: &mut [u8],
) -> bool {
    let row = width * 4;
    if width == 0
        || height == 0
        || stride < row
        || bgra.len() < stride * (height - 1) + row
        || rgba.len() != row * height
    {
        return false;
    }
    let src = VImageBuffer {
        data: bgra.as_ptr().cast_mut().cast(),
        height,
        width,
        row_bytes: stride,
    };
    let dest = VImageBuffer {
        data: rgba.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: row,
    };
    // Mask bit 0 takes the fourth channel (alpha) from the background colour.
    // SAFETY: both buffers cover the described rows (checked above), and `src` is only read.
    let error = unsafe {
        vImagePermuteChannelsWithMaskedInsert_ARGB8888(
            &src,
            &dest,
            [2, 1, 0, 3].as_ptr(),
            0b0001,
            [0, 0, 0, 255].as_ptr(),
            0,
        )
    };
    error == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_channels_skips_padding_and_forces_alpha() {
        let (width, height, stride) = (37, 5, 37 * 4 + 12);
        let mut bgra = vec![0xEE; stride * height];
        let mut expected = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let (r, g, b) = (x as u8, y as u8 + 100, (x * y) as u8);
                bgra[y * stride + x * 4..][..4].copy_from_slice(&[b, g, r, 7]);
                expected.extend([r, g, b, 255]);
            }
        }
        let mut rgba = vec![0; width * height * 4];
        assert!(bgra_to_rgba(&bgra, stride, width, height, &mut rgba));
        assert_eq!(rgba, expected);

        // The last row need not be padded.
        let short = &bgra[..stride * height - 12];
        assert!(bgra_to_rgba(short, stride, width, height, &mut rgba));
        assert_eq!(rgba, expected);
    }

    #[test]
    fn rejects_sizes_that_do_not_fit() {
        let mut rgba = vec![0; 4 * 4 * 4];
        assert!(!bgra_to_rgba(&[0; 63], 16, 4, 4, &mut rgba));
        assert!(!bgra_to_rgba(&[0; 64], 12, 4, 4, &mut rgba));
        assert!(!bgra_to_rgba(&[0; 64], 16, 4, 3, &mut rgba));
        assert!(!bgra_to_rgba(&[], 0, 0, 0, &mut []));
    }
}
