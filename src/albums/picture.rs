// Album publishers write bare JPEG XL codestreams. Old pins keep their exact WebP bytes.
pub const NAMES: [&str; 2] = ["cover.jxl", "thumb.jxl"];
pub const LEGACY: [&str; 2] = ["cover.webp", "thumb.webp"];

pub fn valid(name: &str, data: &[u8], length: usize) -> bool {
    if length < 20 || data.len() < 20 {
        return false;
    }
    if name.ends_with(".jxl") {
        return data.starts_with(&[0xff, 0x0a]);
    }
    name.ends_with(".webp")
        && data.starts_with(b"RIFF")
        && data[4..8] == ((length - 8) as u32).to_le_bytes()
        && &data[8..12] == b"WEBP"
        && matches!(&data[12..16], b"VP8 " | b"VP8L" | b"VP8X")
        && (1..=length - 20)
            .contains(&(u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize))
}
