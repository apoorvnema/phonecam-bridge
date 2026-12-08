//! Synthetic NV12 test frames: four colored quadrants, a luma gradient, and a white square moving
//! around. Used by `phonecam-cli vcam` to prove frames flow from this process into apps.

/// First 8 luma bytes of every test-pattern frame, so a probe can tell it apart from the placeholder.
pub const FEED_SIGNATURE: [u8; 8] = *b"PCB-FEED";

pub fn test_pattern(width: u32, height: u32, frame: u64) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut data = vec![0u8; w * h * 3 / 2];
    let (luma, chroma) = data.split_at_mut(w * h);

    let side = (h / 5).max(2);
    let t = frame as usize * 8;
    let sq_x = t % (w.saturating_sub(side).max(1));
    let sq_y = (t / 2) % (h.saturating_sub(side).max(1));

    for y in 0..h {
        let row = &mut luma[y * w..(y + 1) * w];
        for (x, px) in row.iter_mut().enumerate() {
            let inside = x >= sq_x && x < sq_x + side && y >= sq_y && y < sq_y + side;
            *px = if inside {
                235
            } else {
                (60 + x * 120 / w.max(1)) as u8
            };
        }
    }
    luma[..FEED_SIGNATURE.len().min(w)]
        .copy_from_slice(&FEED_SIGNATURE[..FEED_SIGNATURE.len().min(w)]);

    // (U, V) per quadrant: red, green, blue, yellow.
    const QUADRANTS: [[(u8, u8); 2]; 2] = [[(90, 200), (60, 60)], [(200, 110), (40, 150)]];
    for y in 0..h / 2 {
        let qy = usize::from(y >= h / 4);
        for x in (0..w).step_by(2) {
            let (u, v) = QUADRANTS[qy][usize::from(x >= w / 2)];
            chroma[y * w + x] = u;
            chroma[y * w + x + 1] = v;
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_signature_and_nv12_size() {
        let f = test_pattern(64, 32, 3);
        assert_eq!(f.len(), 64 * 32 * 3 / 2);
        assert_eq!(&f[..8], &FEED_SIGNATURE);
    }

    #[test]
    fn moves_over_time() {
        assert_ne!(test_pattern(64, 32, 0), test_pattern(64, 32, 1));
    }
}
