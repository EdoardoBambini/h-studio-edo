use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::Read;
pub fn validate(value: &str) -> Result<String, String> {
    let (header, body) = value
        .split_once(",")
        .ok_or("Choose a PNG, JPEG, WebP or GIF icon")?;
    let mime = header
        .strip_prefix("data:")
        .and_then(|header| header.strip_suffix(";base64"))
        .ok_or("Choose a raster image icon")?;
    if body.len() > 350_000 {
        return Err("Choose an icon smaller than 256 KiB".into());
    }
    let bytes = STANDARD.decode(body).map_err(|_| "Invalid icon image")?;
    if bytes.len() > 256 * 1024 {
        return Err("Choose an icon smaller than 256 KiB".into());
    }
    let detected = detect(&bytes).ok_or("Unsupported icon image")?;
    if mime != detected {
        return Err("Icon format does not match its contents".into());
    }
    Ok(format!("data:{detected};base64,{}", STANDARD.encode(bytes)))
}
pub fn from_path(path: &std::path::Path) -> Result<String, String> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| "Cannot read the selected icon")?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 256 * 1024 {
        return Err("Choose a regular PNG, JPEG, WebP or GIF image smaller than 256 KiB".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "Cannot read the selected icon")?
        .take(256 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read the selected icon")?;
    if bytes.len() > 256 * 1024 {
        return Err("Choose an icon smaller than 256 KiB".into());
    }
    from_bytes(&bytes)
}
pub(crate) fn from_bytes(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > 256 * 1024 {
        return Err("Choose an icon smaller than 256 KiB".into());
    }
    let mime = detect(bytes).ok_or("Unsupported icon image")?;
    validate(&format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}
fn detect(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_icons_are_bounded_raster_content_not_svg_or_remote_requests() {
        let valid = format!(
            "data:image/png;base64,{}",
            STANDARD.encode(b"\x89PNG\r\n\x1a\n")
        );
        assert!(validate(&valid).is_ok());
        for bad in [
            "https://example.com/icon.png",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/png;base64,PHN2Zz4=",
        ] {
            assert!(validate(bad).is_err());
        }
    }
}
