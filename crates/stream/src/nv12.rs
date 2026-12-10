//! NV12 frame operations: rotate, scale and letterbox. NV12 = `w*h` luma bytes, then `w*h/2`
//! interleaved U,V bytes at half resolution. Widths and heights are even.

/// Black in limited-range YUV.
const BLACK_Y: u8 = 16;
const NEUTRAL_UV: u8 = 128;

/// Rotates clockwise by `degrees` (0, 90, 180 or 270; anything else is treated as 0).
/// Returns the new frame and its size (width and height swap for 90 and 270).
pub fn rotate(src: &[u8], w: u32, h: u32, degrees: u32) -> (Vec<u8>, u32, u32) {
    let (wu, hu) = (w as usize, h as usize);
    let (luma, chroma) = src.split_at(wu * hu);
    match degrees % 360 {
        90 | 180 | 270 => {}
        _ => return (src.to_vec(), w, h),
    }
    let (nw, nh) = if degrees % 180 == 90 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; src.len()];
    let (out_y, out_uv) = out.split_at_mut(wu * hu);
    rotate_plane::<1>(luma, wu, hu, degrees % 360, out_y);
    rotate_plane::<2>(chroma, wu / 2, hu / 2, degrees % 360, out_uv);
    (out, nw, nh)
}

/// Rotates a plane of `w`x`h` elements, each `N` bytes (1 for luma, 2 for a UV pair).
fn rotate_plane<const N: usize>(src: &[u8], w: usize, h: usize, degrees: u32, dst: &mut [u8]) {
    let (dw, _) = if degrees == 180 { (w, h) } else { (h, w) };
    for y in 0..h {
        for x in 0..w {
            // Where source pixel (x, y) lands.
            let (dx, dy) = match degrees {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x), // 270
            };
            let s = (y * w + x) * N;
            let d = (dy * dw + dx) * N;
            dst[d..d + N].copy_from_slice(&src[s..s + N]);
        }
    }
}

/// Nearest-neighbour resize to exactly `dw`x`dh` (may distort). Returns a copy if sizes match.
pub fn scale(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    if (sw, sh) == (dw, dh) {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw * dh * 3 / 2];
    let (dst_y, dst_uv) = out.split_at_mut(dw * dh);
    let (src_y, src_uv) = src.split_at(sw * sh);

    let xmap: Vec<usize> = (0..dw).map(|x| x * sw / dw).collect();
    for y in 0..dh {
        let sy = y * sh / dh;
        let (s, d) = (&src_y[sy * sw..], &mut dst_y[y * dw..(y + 1) * dw]);
        for (x, px) in d.iter_mut().enumerate() {
            *px = s[xmap[x]];
        }
    }
    let (sw2, sh2, dw2, dh2) = (sw / 2, sh / 2, dw / 2, dh / 2);
    for y in 0..dh2 {
        let sy = y * sh2 / dh2;
        for x in 0..dw2 {
            let sx = x * sw2 / dw2;
            dst_uv[y * dw + 2 * x] = src_uv[sy * sw + 2 * sx];
            dst_uv[y * dw + 2 * x + 1] = src_uv[sy * sw + 2 * sx + 1];
        }
    }
    out
}

/// Scales to fit inside `dw`x`dh` keeping the aspect ratio, centred on black bars.
pub fn fit(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    if (sw, sh) == (dw, dh) {
        return src.to_vec();
    }
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    let f = (dw as f64 / sw as f64).min(dh as f64 / sh as f64);
    let (iw, ih) = (even(sw as f64 * f).min(dw), even(sh as f64 * f).min(dh));
    if (iw, ih) == (dw, dh) {
        return scale(src, sw, sh, dw, dh);
    }
    let inner = scale(src, sw, sh, iw, ih);
    let (ox, oy) = (((dw - iw) / 4 * 2) as usize, ((dh - ih) / 4 * 2) as usize);
    let (dw, dh, iw, ih) = (dw as usize, dh as usize, iw as usize, ih as usize);

    let mut out = vec![BLACK_Y; dw * dh];
    out.resize(dw * dh * 3 / 2, NEUTRAL_UV);
    let (out_y, out_uv) = out.split_at_mut(dw * dh);
    let (in_y, in_uv) = inner.split_at(iw * ih);
    for y in 0..ih {
        let d = (oy + y) * dw + ox;
        out_y[d..d + iw].copy_from_slice(&in_y[y * iw..(y + 1) * iw]);
    }
    for y in 0..ih / 2 {
        let d = (oy / 2 + y) * dw + ox;
        out_uv[d..d + iw].copy_from_slice(&in_uv[y * iw..(y + 1) * iw]);
    }
    out
}

/// Converts to packed 8-bit RGB (`w*h*3` bytes). The phone's encoder and Windows' decoder use
/// limited-range BT.601, so that's what this assumes.
pub fn to_rgb(src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let (luma, chroma) = src.split_at(w * h);
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let c = (y / 2) * w + (x / 2) * 2;
            let yy = (i32::from(luma[y * w + x]) - 16) * 298;
            let (u, v) = (i32::from(chroma[c]) - 128, i32::from(chroma[c + 1]) - 128);
            let px = |n: i32| ((n + 128) >> 8).clamp(0, 255) as u8;
            out.extend_from_slice(&[
                px(yy + 409 * v),
                px(yy - 100 * u - 208 * v),
                px(yy + 516 * u),
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_rgb_maps_limited_range_black_white_and_red() {
        // 2x2 frames, one UV pair each.
        assert_eq!(to_rgb(&[16, 16, 16, 16, 128, 128], 2, 2), vec![0; 12]);
        assert_eq!(to_rgb(&[235, 235, 235, 235, 128, 128], 2, 2), vec![255; 12]);
        let red = to_rgb(&[81, 81, 81, 81, 90, 240], 2, 2);
        assert!(red[0] > 250 && red[1] < 5 && red[2] < 5, "{red:?}");
    }

    /// 4x2 frame with distinct luma values 0..8 and two UV pairs.
    fn sample() -> Vec<u8> {
        vec![0, 1, 2, 3, 4, 5, 6, 7, 10, 11, 20, 21]
    }

    #[test]
    fn rotate_quarter_turns() {
        // Y plane:  0 1 2 3      90° cw:  4 0      270° cw:  3 7
        //           4 5 6 7               5 1                2 6
        //                                 6 2                1 5
        //                                 7 3                0 4
        let (r, w, h) = rotate(&sample(), 4, 2, 90);
        assert_eq!((w, h), (2, 4));
        assert_eq!(&r[..8], &[4, 0, 5, 1, 6, 2, 7, 3]);
        // UV plane is 2x1 pairs: (10,11) (20,21) -> 1x2 column, first pair on top.
        assert_eq!(&r[8..], &[10, 11, 20, 21]);

        let (r, w, h) = rotate(&sample(), 4, 2, 270);
        assert_eq!((w, h), (2, 4));
        assert_eq!(&r[..8], &[3, 7, 2, 6, 1, 5, 0, 4]);
        assert_eq!(&r[8..], &[20, 21, 10, 11]);

        let (r, w, h) = rotate(&sample(), 4, 2, 180);
        assert_eq!((w, h), (4, 2));
        assert_eq!(&r[..8], &[7, 6, 5, 4, 3, 2, 1, 0]);
        assert_eq!(&r[8..], &[20, 21, 10, 11]);

        assert_eq!(rotate(&sample(), 4, 2, 0).0, sample());
    }

    #[test]
    fn four_quarter_turns_are_identity() {
        let src: Vec<u8> = (0..(8 * 6 * 3 / 2) as u8).collect();
        let (mut f, mut w, mut h) = (src.clone(), 8, 6);
        for _ in 0..4 {
            (f, w, h) = rotate(&f, w, h, 90);
        }
        assert_eq!((f, w, h), (src, 8, 6));
    }

    #[test]
    fn scale_identity_and_upscale() {
        // 2x2 frame: Y = [10,20,30,40], UV = [100,200]
        let src = [10, 20, 30, 40, 100, 200];
        assert_eq!(scale(&src, 2, 2, 2, 2), src);
        let up = scale(&src, 2, 2, 4, 4);
        assert_eq!(up.len(), 4 * 4 * 3 / 2);
        assert_eq!(&up[..4], &[10, 10, 20, 20]);
        assert_eq!(&up[12..16], &[30, 30, 40, 40]);
        assert!(up[16..].chunks(2).all(|uv| uv == [100, 200]));
    }

    #[test]
    fn fit_portrait_into_landscape_adds_side_bars() {
        // 4x8 white portrait frame into 16x8: 4 columns of picture centred, black elsewhere.
        let mut src = vec![235u8; 4 * 8];
        src.resize(4 * 8 * 3 / 2, 128);
        let out = fit(&src, 4, 8, 16, 8);
        assert_eq!(out.len(), 16 * 8 * 3 / 2);
        let row: Vec<u8> = out[..16].to_vec();
        assert_eq!(&row[..6], &[BLACK_Y; 6]);
        assert_eq!(&row[6..10], &[235; 4]);
        assert_eq!(&row[10..], &[BLACK_Y; 6]);
    }

    #[test]
    fn fit_same_aspect_is_plain_scale() {
        let src = vec![50u8; 8 * 4 * 3 / 2];
        assert_eq!(fit(&src, 8, 4, 16, 8), scale(&src, 8, 4, 16, 8));
    }
}
