//! Telegram file IDs are opaque and safe to queue. Download URLs include
//! the bot credential and must never cross the provider boundary.
use super::{
    format, verify_message, with_link_retry, Address, Attachment, Attempt, Part, PostFailure,
    RemoteFile, Result, SendError, SendResult, Telegram, UNSUPPORTED,
};
use serde_json::{json, Value};
use zerus_client_core::attachments::{cache_name, sniff, MAX_ATTACHMENT_BYTES};

pub(super) const ALBUM_LIMIT: usize = 10;
const DOWNLOAD: &str = "Zerus could not download the attachment. Please resend it.";
const SIZE: &str = "Send a nonempty file up to 10 MiB.";
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

pub(super) fn remote(m: &Value) -> Option<RemoteFile> {
    let voice = m["voice"].is_object();
    let (source, default_name) = if voice {
        (&m["voice"], "voice.ogg")
    } else if let Some(photos) = m["photo"].as_array() {
        let photo = photos.iter().max_by_key(|p| {
            let dimension = |k: &str| p[k].as_u64().unwrap_or(0);
            (
                dimension("width").saturating_mul(dimension("height")),
                dimension("file_size"),
            )
        })?;
        (photo, "photo.jpg")
    } else {
        [
            ("document", "attachment"),
            ("video", "video.mp4"),
            ("audio", "audio.mp3"),
        ]
        .into_iter()
        .find_map(|(key, name)| m[key].is_object().then_some((&m[key], name)))?
    };
    Some(RemoteFile {
        voice_seconds: if voice {
            Some(source["duration"].as_u64()?)
        } else {
            None
        },
        id: source["file_id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 1024)?
            .to_owned(),
        name: cache_name(source["file_name"].as_str().unwrap_or(default_name)),
        size: source["file_size"].as_u64(),
    })
}

fn check_size(size: Option<u64>) -> Result<()> {
    if size.is_some_and(|n| n == 0 || n > MAX_ATTACHMENT_BYTES as u64) {
        return Err(SIZE);
    }
    Ok(())
}

fn file_path(metadata: &Value) -> Result<&str> {
    check_size(metadata["file_size"].as_u64())?;
    metadata["file_path"]
        .as_str()
        .filter(|s| {
            s.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
        })
        .ok_or(DOWNLOAD)
}

// A bad caption must not turn a photo into a document. Each fallback
// changes just the rejected part, at most once and only after a refusal.
fn send_media(
    mut inline: bool,
    caption: Part<'_>,
    limit: usize,
    mut send: impl FnMut(bool, &format::Formatted) -> SendResult,
) -> std::result::Result<Value, PostFailure> {
    let (sent, _) = with_link_retry(caption.text, |text, attempt| {
        let formatted = format::render(Part { text, ..caption }, limit, attempt)?;
        match send(inline, &formatted) {
            Err(SendError::Other(PostFailure::Rejected(UNSUPPORTED, _)))
                if inline && attempt == Attempt::Original =>
            {
                inline = false;
                send(inline, &formatted)
            }
            result => result,
        }
    })?;
    Ok(sent)
}

impl Telegram {
    pub(super) fn fetch(&self, file: &RemoteFile) -> Result<Attachment> {
        check_size(file.size)?;
        let metadata = self
            .call("getFile", json!({"file_id":file.id}))
            .map_err(|_| DOWNLOAD)?;
        let path = file_path(&metadata)?;
        let mut response = self
            .agent
            .get(format!("{}/file/bot{}/{path}", self.origin, self.token))
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .call()
            .map_err(|_| DOWNLOAD)?;
        if response.status() != 200 {
            return Err(DOWNLOAD);
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_ATTACHMENT_BYTES as u64 + 1)
            .read_to_vec()
            .map_err(|_| DOWNLOAD)?;
        check_size(Some(bytes.len() as u64))?;
        if metadata["file_size"]
            .as_u64()
            .or(file.size)
            .is_some_and(|n| n != bytes.len() as u64)
        {
            return Err(DOWNLOAD);
        }
        Ok(Attachment {
            name: file.name.clone(),
            mime: sniff(&bytes),
            bytes: bytes.into(),
            reference: String::new(),
        })
    }

    pub(super) fn upload_album(
        &self,
        chat: Address,
        files: &[Attachment],
        caption: Part<'_>,
    ) -> std::result::Result<Value, PostFailure> {
        use super::{REJECTED, UNAVAILABLE};
        if !(2..=ALBUM_LIMIT).contains(&files.len()) {
            return Err(PostFailure::Rejected(REJECTED, 60));
        }
        let converted: Vec<_> = files.iter().map(photo_copy).collect();
        let photos: Vec<_> = files
            .iter()
            .zip(&converted)
            .map(|(file, copy)| copy.as_ref().unwrap_or(file))
            .collect();
        // An album must contain one compatible media family. If Telegram
        // explicitly refuses a photo, keep the originals together as files.
        let inline = photos
            .iter()
            .all(|p| matches!(p.mime.as_str(), "image/png" | "image/jpeg"));
        let link = caption.link;
        let limit = link.map_or(1024, |_| super::album_caption_limit());
        let sent = send_media(inline, caption, limit, |inline, caption| {
            let boundary = uuid::Uuid::new_v4().simple().to_string();
            let kind = if inline { "photo" } else { "document" };
            let mut media = Vec::with_capacity(files.len());
            let mut body = Vec::new();
            for (i, file) in files.iter().enumerate() {
                let field = format!("item{i}");
                let mut item = json!({"type":kind,"media":format!("attach://{field}")});
                if i == 0 && !caption.text.is_empty() {
                    item["caption"] = json!(caption.text);
                    if !caption.entities.is_empty() {
                        item["caption_entities"] = json!(caption.entities);
                    }
                }
                // Telegram albums have no keyboard. A single caption keeps
                // the photos grouped, including when there was no source text.
                if i == 0 {
                    if let Some(link) = link {
                        super::append_visit(&mut item, "caption", "caption_entities", link);
                    }
                }
                media.push(item);
                file_part(
                    &mut body,
                    &boundary,
                    &field,
                    if inline { photos[i] } else { file },
                );
            }
            address_parts(&mut body, &boundary, chat);
            text_part(
                &mut body,
                &boundary,
                "media",
                &Value::Array(media).to_string(),
            );
            body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            self.send_bytes(
                "sendMediaGroup",
                &format!("multipart/form-data; boundary={boundary}"),
                &body,
                TIMEOUT,
            )
        })?;
        let items = sent
            .as_array()
            .filter(|a| a.len() == files.len())
            .ok_or(PostFailure::Unknown(UNAVAILABLE))?;
        let album = items[0]["media_group_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(PostFailure::Unknown(UNAVAILABLE))?;
        for (i, item) in items.iter().enumerate() {
            verify_message(chat, item)?;
            if item["media_group_id"] != album
                || items[..i]
                    .iter()
                    .any(|old| old["message_id"] == item["message_id"])
            {
                return Err(PostFailure::Unknown(UNAVAILABLE));
            }
        }
        Ok(items[0].clone())
    }

    pub(super) fn upload(
        &self,
        chat: Address,
        file: &Attachment,
        caption: Part<'_>,
    ) -> std::result::Result<Value, PostFailure> {
        let converted = photo_copy(file);
        let media = converted.as_ref().unwrap_or(file);
        let inline = matches!(
            media.mime.as_str(),
            "image/png" | "image/jpeg" | "image/gif"
        );
        let link = caption.link;
        let sent = send_media(inline, caption, 1024, |as_media, caption| {
            let (method, field, upload) = match (as_media, media.mime.as_str()) {
                (true, "image/gif") => ("sendAnimation", "animation", media),
                (true, _) => ("sendPhoto", "photo", media),
                (false, _) => ("sendDocument", "document", file),
            };
            let boundary = uuid::Uuid::new_v4().simple().to_string();
            let body = multipart(&boundary, chat, field, upload, caption, link);
            self.send_bytes(
                method,
                &format!("multipart/form-data; boundary={boundary}"),
                &body,
                TIMEOUT,
            )
        })?;
        verify_message(chat, &sent)?;
        Ok(sent)
    }
}

// Telegram may render WebP as a sticker and BMP as a document. Keep the
// original bytes for the document fallback, including on conversion failure.
fn photo_copy(file: &Attachment) -> Option<Attachment> {
    use image::{ImageFormat, ImageReader};
    use std::io::Cursor;
    use zerus_client_core::attachments::{image::dimensions, MAX_IMAGE_PIXELS};

    if !matches!(file.mime.as_str(), "image/webp" | "image/bmp") {
        return None;
    }
    let size = dimensions(&file.bytes)?;
    if u64::from(size.width) * u64::from(size.height) > MAX_IMAGE_PIXELS {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(&file.bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let bitmap = reader.decode().ok()?;
    let mut output = vec![0; MAX_ATTACHMENT_BYTES];
    let mut writer = Cursor::new(output.as_mut_slice());
    bitmap.write_to(&mut writer, ImageFormat::Png).ok()?;
    let len = writer.position() as usize;
    output.truncate(len);
    Some(Attachment {
        name: std::path::Path::new(&file.name)
            .with_extension("png")
            .to_string_lossy()
            .into_owned(),
        mime: "image/png".into(),
        bytes: output.into(),
        reference: String::new(),
    })
}

fn multipart(
    boundary: &str,
    chat: Address,
    field: &str,
    file: &Attachment,
    caption: &format::Formatted,
    link: Option<&crate::session_link::SessionLink>,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(file.bytes.len() + caption.text.len() + 1024);
    address_parts(&mut body, boundary, chat);
    if let Some(link) = link {
        text_part(
            &mut body,
            boundary,
            "reply_markup",
            &super::visit_markup(link).to_string(),
        );
    }
    if !caption.text.is_empty() {
        text_part(&mut body, boundary, "caption", &caption.text);
        if !caption.entities.is_empty() {
            text_part(
                &mut body,
                boundary,
                "caption_entities",
                &json!(caption.entities).to_string(),
            );
        }
    }
    file_part(&mut body, boundary, field, file);
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

pub(super) fn text_part(body: &mut Vec<u8>, boundary: &str, name: &str, value: &str) {
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        )
        .as_bytes(),
    );
}

fn address_parts(body: &mut Vec<u8>, boundary: &str, chat: Address) {
    text_part(body, boundary, "chat_id", &chat.group().to_string());
    if let Some(thread) = chat.thread() {
        text_part(body, boundary, "message_thread_id", &thread.to_string());
    }
}

pub(super) fn file_part(body: &mut Vec<u8>, boundary: &str, field: &str, file: &Attachment) {
    let name = cache_name(&file.name);
    let mime = &file.mime; // Sniffed locally from the verified attachment bytes.
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").as_bytes());
    body.extend_from_slice(&file.bytes);
    body.extend_from_slice(b"\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_rejects_empty_oversize_or_non_telegram_paths() {
        for size in [0, MAX_ATTACHMENT_BYTES as u64 + 1] {
            assert_eq!(
                file_path(&json!({"file_path":"photos/file_7.jpg", "file_size":size})),
                Err(SIZE)
            );
        }
        for path in [
            "",
            "/tmp/file",
            "../file",
            "x/%2e%2e/file",
            "file?x",
            "https://example.test/1",
        ] {
            assert_eq!(file_path(&json!({"file_path":path})), Err(DOWNLOAD));
        }
        assert_eq!(
            file_path(&json!({"file_path":"photos/file_7.jpg"})),
            Ok("photos/file_7.jpg")
        );
    }

    #[test]
    fn multipart_preserves_binary_and_caption_but_never_injects_headers() {
        let file = Attachment {
            name: "../a\"\r\nотчёт.md".into(),
            mime: "application/octet-stream".into(),
            bytes: vec![0, 255, 1].into(),
            reference: String::new(),
        };
        let body = multipart(
            "bound",
            Address::Group(-5),
            "document",
            &file,
            &format::render("Hello\n🚀".into(), 1024, Attempt::Original)
                .ok()
                .unwrap(),
            None,
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"chat_id\"\r\n\r\n-5\r\n"));
        assert!(text.contains("name=\"caption\"\r\n\r\nHello\n🚀\r\n"));
        assert!(text.contains("name=\"document\"; filename=\"a___отчёт.md\"\r\n"));
        assert!(body.ends_with(b"\r\n\r\n\x00\xff\x01\r\n--bound--\r\n"));
        let body = multipart(
            "bound",
            Address::Group(-5),
            "photo",
            &file,
            &format::Formatted::default(),
            None,
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"photo\""));
        assert!(!text.contains("caption"));
    }
}
