//! Pixel conversions between ProBS's pictures (RGBA from the render thread,
//! BGRA for the GPU's video textures) and the DeckLink's layouts.
//!
//! YUV is Rec. 709 at video range (Y 16–235, chroma 16–240), what SDI
//! carries in HD and UHD. The canvas's sRGB-encoded values are sent as the
//! signal's R'G'B' as they are, as other broadcast software does.

/// Fixed-point (16 fractional bits) factor, rounded.
const fn fixed(x: f64) -> i32 {
    (x * 65536.0 + if x >= 0.0 { 0.5 } else { -0.5 }) as i32
}

const KR: f64 = 0.2126;
const KB: f64 = 0.0722;
const KG: f64 = 1.0 - KR - KB;
const Y_RANGE: f64 = 219.0 / 255.0;
const C_RANGE: f64 = 224.0 / 255.0;

// R'G'B' (0–255) → Y'CbCr (video range).
const Y_R: i32 = fixed(KR * Y_RANGE);
const Y_G: i32 = fixed(KG * Y_RANGE);
const Y_B: i32 = fixed(KB * Y_RANGE);
const CB_R: i32 = fixed(-KR / (2.0 * (1.0 - KB)) * C_RANGE);
const CB_G: i32 = fixed(-KG / (2.0 * (1.0 - KB)) * C_RANGE);
const CB_B: i32 = fixed(0.5 * C_RANGE);
const CR_R: i32 = fixed(0.5 * C_RANGE);
const CR_G: i32 = fixed(-KG / (2.0 * (1.0 - KR)) * C_RANGE);
const CR_B: i32 = fixed(-KB / (2.0 * (1.0 - KR)) * C_RANGE);

// Y'CbCr (video range) → R'G'B' (0–255).
const RGB_Y: i32 = fixed(1.0 / Y_RANGE);
const R_CR: i32 = fixed(2.0 * (1.0 - KR) / C_RANGE);
const G_CB: i32 = fixed(2.0 * KB * (1.0 - KB) / KG / C_RANGE);
const G_CR: i32 = fixed(2.0 * KR * (1.0 - KR) / KG / C_RANGE);
const B_CB: i32 = fixed(2.0 * (1.0 - KB) / C_RANGE);

const HALF: i32 = 1 << 15;

fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Copies an RGBA picture (`width` × `height`, rows packed) into a BGRA
/// frame whose rows are `dst_row` bytes apart.
pub fn rgba_into_bgra(src: &[u8], width: usize, height: usize, dst: &mut [u8], dst_row: usize) {
    let row = width * 4;
    for (from, to) in src
        .chunks_exact(row)
        .zip(dst.chunks_mut(dst_row))
        .take(height)
    {
        for (p, q) in from
            .as_chunks::<4>()
            .0
            .iter()
            .zip(to[..row].as_chunks_mut::<4>().0)
        {
            *q = [p[2], p[1], p[0], 255];
        }
    }
}

/// Converts an RGBA picture into an 8-bit 4:2:2 frame (`2vuy`: Cb Y0 Cr Y1
/// per two pixels) whose rows are `dst_row` bytes apart. Each pair's
/// colour is the average of its two pixels.
pub fn rgba_into_uyvy(src: &[u8], width: usize, height: usize, dst: &mut [u8], dst_row: usize) {
    let row = width * 4;
    for (from, to) in src
        .chunks_exact(row)
        .zip(dst.chunks_mut(dst_row))
        .take(height)
    {
        for (p, q) in from
            .as_chunks::<8>()
            .0
            .iter()
            .zip(to.as_chunks_mut::<4>().0)
        {
            let [r0, g0, b0] = [i32::from(p[0]), i32::from(p[1]), i32::from(p[2])];
            let [r1, g1, b1] = [i32::from(p[4]), i32::from(p[5]), i32::from(p[6])];
            let luma = |r: i32, g: i32, b: i32| {
                clamp_u8(((Y_R * r + Y_G * g + Y_B * b + HALF) >> 16) + 16)
            };
            let [r, g, b] = [r0 + r1, g0 + g1, b0 + b1];
            // The sums are twice the average: one more bit to shift.
            let cb = clamp_u8(((CB_R * r + CB_G * g + CB_B * b + (1 << 16)) >> 17) + 128);
            let cr = clamp_u8(((CR_R * r + CR_G * g + CR_B * b + (1 << 16)) >> 17) + 128);
            *q = [cb, luma(r0, g0, b0), cr, luma(r1, g1, b1)];
        }
    }
}

/// Converts an 8-bit 4:2:2 frame (`2vuy`) into BGRA, rows packed.
pub fn uyvy_to_bgra(src: &[u8], width: usize, height: usize, src_row: usize) -> Vec<u8> {
    let mut out = vec![0; width * height * 4];
    for (from, to) in src
        .chunks(src_row)
        .zip(out.chunks_exact_mut(width * 4))
        .take(height)
    {
        for (p, q) in from
            .as_chunks::<4>()
            .0
            .iter()
            .zip(to.as_chunks_mut::<8>().0)
        {
            let cb = i32::from(p[0]) - 128;
            let cr = i32::from(p[2]) - 128;
            let (rv, gv, bv) = (R_CR * cr, -(G_CB * cb) - G_CR * cr, B_CB * cb);
            let px = |y: u8| {
                let y = RGB_Y * (i32::from(y) - 16) + HALF;
                [
                    clamp_u8((y + bv) >> 16),
                    clamp_u8((y + gv) >> 16),
                    clamp_u8((y + rv) >> 16),
                    255,
                ]
            };
            let [a, b] = [px(p[1]), px(p[3])];
            *q = [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]];
        }
    }
    out
}

/// Copies an `ARGB` or `BGRA` frame into BGRA, rows packed.
pub fn rgb_to_bgra(src: &[u8], width: usize, height: usize, src_row: usize, argb: bool) -> Vec<u8> {
    let row = width * 4;
    let mut out = vec![0; row * height];
    for (from, to) in src
        .chunks(src_row)
        .zip(out.chunks_exact_mut(row))
        .take(height)
    {
        if argb {
            for (p, q) in from
                .as_chunks::<4>()
                .0
                .iter()
                .zip(to.as_chunks_mut::<4>().0)
            {
                *q = [p[3], p[2], p[1], 255];
            }
        } else if from.len() >= row {
            to.copy_from_slice(&from[..row]);
            for px in to.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uyvy_of(rgba: [u8; 4]) -> [u8; 4] {
        let src: Vec<u8> = [rgba, rgba].concat();
        let mut dst = [0; 4];
        rgba_into_uyvy(&src, 2, 1, &mut dst, 4);
        dst
    }

    #[test]
    fn colours_land_on_rec709_video_levels() {
        assert_eq!(uyvy_of([0, 0, 0, 255]), [128, 16, 128, 16]);
        assert_eq!(uyvy_of([255, 255, 255, 255]), [128, 235, 128, 235]);
        // Rec. 709 red, green and blue at 8 bits (ITU-R BT.709 table 4).
        assert_eq!(uyvy_of([255, 0, 0, 255]), [102, 63, 240, 63]);
        assert_eq!(uyvy_of([0, 255, 0, 255]), [42, 173, 26, 173]);
        assert_eq!(uyvy_of([0, 0, 255, 255]), [240, 32, 118, 32]);
    }

    #[test]
    fn yuv_comes_back_to_the_same_colours() {
        for rgba in [
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [200, 30, 90, 255],
            [12, 140, 250, 255],
        ] {
            let uyvy = uyvy_of(rgba);
            let back = uyvy_to_bgra(&uyvy, 2, 1, 4);
            let bgr = [rgba[2], rgba[1], rgba[0]];
            for (got, want) in back[..3].iter().zip(bgr) {
                assert!(got.abs_diff(want) <= 2, "{rgba:?} came back as {back:?}");
            }
            assert_eq!(back[3], 255);
        }
    }

    #[test]
    fn rows_keep_their_padding() {
        // 2×2 RGBA into BGRA rows 12 bytes apart.
        let src = [1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0, 10, 11, 12, 0];
        let mut dst = [99; 24];
        rgba_into_bgra(&src, 2, 2, &mut dst, 12);
        assert_eq!(
            dst,
            [
                3, 2, 1, 255, 6, 5, 4, 255, 99, 99, 99, 99, //
                9, 8, 7, 255, 12, 11, 10, 255, 99, 99, 99, 99
            ]
        );
        let argb = [0, 1, 2, 3, 0, 4, 5, 6, 0xEE, 0xEE];
        assert_eq!(
            rgb_to_bgra(&argb, 2, 1, 10, true),
            [3, 2, 1, 255, 6, 5, 4, 255]
        );
    }
}
