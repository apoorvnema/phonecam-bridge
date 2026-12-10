//! Saving one frame as a picture (camera photo). Written only when the user asks (ADR 0008).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

/// Saves an NV12 frame as a PNG file.
pub fn save_png(path: &Path, nv12: &[u8], width: u32, height: u32) -> std::io::Result<()> {
    let rgb = crate::nv12::to_rgb(nv12, width, height);
    let file = BufWriter::new(File::create(path)?);
    let mut png = png::Encoder::new(file, width, height);
    png.set_color(png::ColorType::Rgb);
    png.set_depth(png::BitDepth::Eight);
    png.set_compression(png::Compression::Fast);
    let mut writer = png.write_header().map_err(std::io::Error::other)?;
    writer
        .write_image_data(&rgb)
        .map_err(std::io::Error::other)?;
    writer.finish().map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_png_file() {
        let dir = std::env::temp_dir().join(format!("pcb-png-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.png");
        let mut frame = vec![235u8; 4 * 2];
        frame.extend_from_slice(&[128; 4]);
        save_png(&path, &frame, 4, 2).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
