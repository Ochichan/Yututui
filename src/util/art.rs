use std::path::Path;

use image::DynamicImage;

pub const LOCAL_ART_MAX_BYTES: usize = 32 * 1024 * 1024;

const MAX_DECODE_DIM: u32 = 16_384;
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;

pub fn local_cover_bytes(path: &Path) -> Option<Vec<u8>> {
    use lofty::file::TaggedFileExt;
    let tagged = lofty::read_from_path(path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    let pic = tag.pictures().first()?;
    let data = pic.data();
    if data.len() > LOCAL_ART_MAX_BYTES {
        tracing::warn!(bytes = data.len(), "embedded artwork too large; skipping");
        return None;
    }
    Some(data.to_vec())
}

pub fn decode_untrusted(bytes: &[u8]) -> Option<DynamicImage> {
    use std::io::Cursor;
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let limits = {
        let mut l = image::Limits::default();
        l.max_image_width = Some(MAX_DECODE_DIM);
        l.max_image_height = Some(MAX_DECODE_DIM);
        l.max_alloc = Some(MAX_DECODE_ALLOC);
        l
    };
    reader.limits(limits);
    reader.decode().ok()
}
