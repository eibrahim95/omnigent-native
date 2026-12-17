//! The images a user message was sent with, as the official bubble shows
//! them (`SessionImage` and `InlineImage`, variant `userAttachment`): an
//! uploaded one read from the session's stored file, an inline one from its
//! `data:image/…` URL. Each is read and decoded once, on the background
//! executor, and kept in GPUI's asset cache, so a long transcript reads
//! only the images it draws. One that cannot be read or decoded stays
//! unavailable, as the official bubble latches a failed image.

use std::future::Future;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::{
    App, Asset, Image, ImageCacheError, ImageFormat, ImageSource, RenderImage, SvgRenderer, Window,
};

use crate::sessions::SessionSource;

/// The largest stored image read for a bubble.
const LIMIT: u64 = 32 << 20;

/// A stored file of a session, read through the window's server.
#[derive(Clone)]
pub struct Stored {
    source: SessionSource,
    session: Arc<str>,
    file: Arc<str>,
}

impl Hash for Stored {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.source.server().as_str().hash(state);
        self.session.hash(state);
        self.file.hash(state);
    }
}

enum ReadStored {}

impl Asset for ReadStored {
    type Source = Stored;
    type Output = Option<Arc<RenderImage>>;

    fn load(stored: Stored, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move {
            let (kind, bytes) = stored
                .source
                .file_content(&stored.session, &stored.file, LIMIT)
                .ok()?;
            decode(&kind, bytes, svg)
        }
    }
}

enum ReadInline {}

impl Asset for ReadInline {
    type Source = Arc<str>;
    type Output = Option<Arc<RenderImage>>;

    fn load(url: Arc<str>, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let svg = cx.svg_renderer();
        async move {
            let (kind, bytes) = inline_bytes(&url)?;
            decode(kind, bytes, svg)
        }
    }
}

fn decode(kind: &str, bytes: Vec<u8>, svg: SvgRenderer) -> Option<Arc<RenderImage>> {
    let mime = kind.split(';').next().unwrap_or_default().trim();
    let format =
        ImageFormat::from_mime_type(&mime.to_ascii_lowercase()).or_else(|| sniff(&bytes))?;
    Image::from_bytes(format, bytes).to_image_data(svg).ok()
}

fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xFF, 0xD8, 0xFF, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        [b'B', b'M', ..] => Some(ImageFormat::Bmp),
        _ => None,
    }
}

fn unavailable() -> ImageCacheError {
    ImageCacheError::Other(Arc::new(anyhow::anyhow!("image unavailable")))
}

/// A sent image, wherever its bytes are.
#[derive(Clone)]
pub enum Sent {
    /// A stored file of the session.
    Stored(Box<Stored>),
    /// A `data:image/…` URL the message carries.
    Inline(Arc<str>),
}

impl Sent {
    /// The stored file `file` of the session `session`.
    pub fn stored(source: SessionSource, session: &str, file: &str) -> Self {
        Self::Stored(Box::new(Stored {
            source,
            session: session.into(),
            file: file.into(),
        }))
    }

    /// An image sent inline as a `data:image/…` URL.
    pub fn inline(url: &str) -> Self {
        Self::Inline(url.into())
    }

    /// The image to draw, read and decoded once for every element that draws it.
    pub fn source(&self) -> ImageSource {
        let sent = self.clone();
        ImageSource::Custom(Arc::new(move |window, cx| {
            sent.image(window, cx)
                .map(|image| image.ok_or_else(unavailable))
        }))
    }

    /// The decoded image: `None` while it is read, `Some(None)` when it
    /// cannot be.
    pub fn image(&self, window: &mut Window, cx: &mut App) -> Option<Option<Arc<RenderImage>>> {
        match self {
            Self::Stored(stored) => window.use_asset::<ReadStored>(&**stored, cx),
            Self::Inline(url) => window.use_asset::<ReadInline>(url, cx),
        }
    }

    /// The image's bytes as they were sent, to save them. Blocking: run it
    /// in `cx.background_spawn`.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            Self::Stored(stored) => stored
                .source
                .file_content(&stored.session, &stored.file, LIMIT)
                .ok()
                .map(|(_, bytes)| bytes),
            Self::Inline(url) => inline_bytes(url).map(|(_, bytes)| bytes),
        }
    }
}

fn inline_bytes(url: &str) -> Option<(&str, Vec<u8>)> {
    let (head, data) = url.split_once(',')?;
    let kind = head.get(5..)?.strip_suffix(";base64")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .ok()?;
    Some((kind, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_without_a_known_type_is_told_by_its_first_bytes() {
        assert_eq!(sniff(b"\x89PNG\r\n"), Some(ImageFormat::Png));
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE0"), Some(ImageFormat::Jpeg));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some(ImageFormat::Webp));
        assert_eq!(sniff(b"hello"), None);
    }
}
