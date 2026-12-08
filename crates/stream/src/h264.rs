//! Minimal H.264 Annex-B inspection: enough to sanity-check a stream without decoding it.

/// NAL unit types we care about.
pub mod nal {
    pub const NON_IDR_SLICE: u8 = 1;
    pub const IDR_SLICE: u8 = 5;
    pub const SEI: u8 = 6;
    pub const SPS: u8 = 7;
    pub const PPS: u8 = 8;
}

/// Returns the NAL unit type of every NAL unit in an Annex-B buffer (3- or 4-byte start codes).
pub fn nal_types(data: &[u8]) -> Vec<u8> {
    let mut types = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            if let Some(&header) = data.get(i + 3) {
                types.push(header & 0x1F);
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    types
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_sps_pps_and_idr() {
        let data = [
            0, 0, 0, 1, 0x67, 0x42, 0x00, // SPS (4-byte start code)
            0, 0, 0, 1, 0x68, 0xCE, // PPS
            0, 0, 1, 0x65, 0x88, 0x84, // IDR (3-byte start code)
        ];
        assert_eq!(nal_types(&data), vec![nal::SPS, nal::PPS, nal::IDR_SLICE]);
    }

    #[test]
    fn empty_and_garbage_yield_nothing() {
        assert!(nal_types(&[]).is_empty());
        assert!(nal_types(&[1, 2, 3, 4, 5]).is_empty());
        assert!(nal_types(&[0, 0, 1]).is_empty()); // start code with no header
    }
}
