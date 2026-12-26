//! Copy only an image already granted to the viewer. Keep file access,
//! decoding and clipboard ownership native, including for downloaded media.
use super::{lock, Grant, SessionFiles, PREVIEW_LIMIT};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::fs::{File, Metadata};
use std::io::{Cursor, Read};
use std::sync::Arc;
use std::time::SystemTime;
use tauri_plugin_clipboard_manager::ClipboardExt;

const MAX_PIXELS: u64 = 32_000_000;
const FAILED: &str = "failed";
const CHANGED: &str = "changed";

// A tile can outlive a file or be replaced while its viewer stays open.
#[derive(Clone, PartialEq)]
pub(super) struct Version {
    size: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    file: (u64, u64),
}

impl From<&Metadata> for Version {
    fn from(m: &Metadata) -> Self {
        Self {
            size: m.len(),
            modified: m.modified().ok(),
            #[cfg(unix)]
            file: {
                use std::os::unix::fs::MetadataExt;
                (m.dev(), m.ino())
            },
        }
    }
}

fn decode(bytes: &[u8]) -> Option<tauri::image::Image<'static>> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    use ImageFormat::*;
    if !matches!(reader.format(), Some(Png | Jpeg | WebP | Bmp | Gif)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let rgba = image.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(tauri::image::Image::new_owned(
        rgba.into_raw(),
        width,
        height,
    ))
}

fn read(grant: Grant) -> Result<tauri::image::Image<'static>, &'static str> {
    let version = grant.picture.ok_or(CHANGED)?;
    if version.size == 0 || version.size > PREVIEW_LIMIT {
        return Err(FAILED);
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        // A replaced path must not hold the copy worker on a named pipe.
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(grant.path).map_err(|_| CHANGED)?;
    let unchanged = || {
        file.metadata()
            .is_ok_and(|m| m.is_file() && Version::from(&m) == version)
    };
    if !unchanged() {
        return Err(CHANGED);
    }
    let mut bytes = Vec::with_capacity(version.size as usize);
    (&file)
        .take(version.size)
        .read_to_end(&mut bytes)
        .map_err(|_| CHANGED)?;
    if bytes.len() as u64 != version.size || !unchanged() {
        return Err(CHANGED);
    }
    decode(&bytes).ok_or(FAILED)
}

#[tauri::command]
pub async fn session_media_copy_image(
    app: tauri::AppHandle,
    files: tauri::State<'_, Arc<SessionFiles>>,
    token: String,
) -> Result<(), &'static str> {
    let grant = lock(&files.media)
        .paths
        .get(&token)
        .cloned()
        .ok_or(CHANGED)?;
    // Bound the whole request, including time waiting for a worker.
    static COPYING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = COPYING.try_acquire().map_err(|_| FAILED)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        let image = read(grant)?;
        app.clipboard().write_image(&image).map_err(|_| FAILED)
    })
    .await
    .map_err(|_| FAILED)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_files::media::{local_answer, Grants};
    use image::{RgbImage, RgbaImage};
    use std::sync::Mutex;

    fn sample() -> RgbaImage {
        RgbaImage::from_raw(2, 1, vec![215, 72, 10, 255, 18, 30, 42, 127]).unwrap()
    }

    #[test]
    fn formats_use_original_dimensions_and_png_preserves_alpha() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Bmp,
            ImageFormat::WebP,
            ImageFormat::Gif,
        ] {
            let mut data = Cursor::new(Vec::new());
            if format == ImageFormat::Jpeg {
                RgbImage::new(2, 1).write_to(&mut data, format).unwrap();
            } else {
                sample().write_to(&mut data, format).unwrap();
            }
            let image = decode(data.get_ref()).unwrap();
            assert_eq!((image.width(), image.height()), (2, 1));
            if format == ImageFormat::Png {
                assert_eq!(image.rgba(), sample().as_raw());
            }
        }
        assert!(decode(b"not an image").is_none());
    }

    #[test]
    fn only_a_current_picture_grant_can_supply_pixels() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preview.png");
        let grants = Mutex::new(Grants::default());
        sample().save(&path).unwrap();
        for remote in [false, true] {
            let answer = local_answer(1, &path, true, remote, &grants);
            let grant = lock(&grants).paths[&answer.token].clone();
            assert_eq!(read(grant).unwrap().rgba(), sample().as_raw());
        }
        let answer = local_answer(2, &path, true, false, &grants);
        let original = lock(&grants).paths[&answer.token].clone();
        let video = root.path().join("video.mp4");
        std::fs::copy(&path, &video).unwrap();
        let movie = local_answer(3, &video, true, false, &grants);
        assert!(read(lock(&grants).paths[&movie.token].clone()).is_err());
        std::fs::write(&path, b"changed").unwrap();
        assert_eq!(read(original).err(), Some(CHANGED));
        let next = local_answer(4, &path, true, false, &grants);
        assert_ne!(next.token, answer.token);
        assert_eq!(
            read(lock(&grants).paths[&next.token].clone()).err(),
            Some(FAILED)
        );
        File::create(&path)
            .unwrap()
            .set_len(PREVIEW_LIMIT + 1)
            .unwrap();
        let big = local_answer(5, &path, true, false, &grants);
        assert_eq!(
            read(lock(&grants).paths[&big.token].clone()).err(),
            Some(FAILED)
        );
    }

    // Exercise the plugin's arboard image format against Zerus's GTK paste
    // path. Never claim clipboard ownership on a normal test run.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires an isolated Xvfb and private D-Bus"]
    fn clipboard_round_trip_on_private_display() {
        assert_eq!(
            std::env::var("ZERUS_TEST_PRIVATE_CLIPBOARD").as_deref(),
            Ok("1")
        );
        gtk::init().unwrap();
        let mut data = Cursor::new(Vec::new());
        sample().write_to(&mut data, ImageFormat::Png).unwrap();
        let image = decode(data.get_ref()).unwrap();
        let mut clipboard = arboard::Clipboard::new().unwrap();
        clipboard
            .set_image(arboard::ImageData {
                bytes: std::borrow::Cow::Borrowed(image.rgba()),
                width: image.width() as usize,
                height: image.height() as usize,
            })
            .unwrap();
        let gtk = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
        let png = gtk
            .wait_for_contents(&gtk::gdk::Atom::intern("image/png"))
            .unwrap();
        assert_eq!(decode(&png.data()).unwrap().rgba(), sample().as_raw());
    }
}
