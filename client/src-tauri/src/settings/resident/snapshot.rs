//! A single reviewed text copy or a bounded comparison. Keep the path private
//! to the native picker and never reopen it to reconstruct an interrupted action.
use super::{Result, UNAVAILABLE};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use zerus_client_core::send::snapshot::{Document, MAX_BYTES};

pub(super) struct Selection {
    path: PathBuf,
    version: Version,
    sample: Vec<u8>,
}

// Device, inode, length and last metadata change (including content writes).
type Version = (u64, u64, u64, i64, i64);

impl Selection {
    pub(super) fn read(path: PathBuf) -> Result<Self> {
        let (version, sample) = read(&path).ok_or("document")?;
        Ok(Self {
            path,
            version,
            sample,
        })
    }

    // Only the send path needs a valid text document. An empty, binary or
    // larger file is still evidence that the selected bytes differ.
    pub(super) fn document(&self) -> Result<Document> {
        Document::new(String::from_utf8(self.sample.clone()).map_err(|_| "document")?)
            .ok_or("document")
    }

    pub(super) fn matches(&self, digest: &str) -> bool {
        self.sample.len() <= MAX_BYTES && format!("{:x}", Sha256::digest(&self.sample)) == digest
    }

    pub(super) fn recheck(self) -> Result<Vec<u8>> {
        let (current, reread) = read(&self.path).ok_or("document")?;
        if current != self.version || reread != self.sample {
            return Err("document");
        }
        Ok(self.sample)
    }
}

#[cfg(target_os = "linux")]
fn read(path: &Path) -> Option<(Version, Vec<u8>)> {
    use std::fs::{File, Metadata};
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

    if !path.is_absolute() {
        return None;
    }
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // O_PATH checks the file type before opening a FIFO or device for I/O.
    // Reject links in every component and fail closed on unsupported kernels.
    // SAFETY: open_how consists of integers and a zero mode is valid here.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_PATH | libc::O_CLOEXEC) as u64;
    how.resolve = libc::RESOLVE_NO_SYMLINKS;
    // SAFETY: both pointers are live for the syscall. Neither is retained.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            libc::AT_FDCWD,
            name.as_ptr(),
            &how as *const libc::open_how,
            std::mem::size_of::<libc::open_how>(),
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: openat2 returned a new descriptor owned only by this handle.
    let pinned = unsafe { File::from_raw_fd(fd as libc::c_int) };
    let stamp = |m: &Metadata| (m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec());
    let before = pinned.metadata().ok()?;
    if !before.is_file() {
        return None;
    }
    let input = File::open(format!("/proc/self/fd/{}", pinned.as_raw_fd())).ok()?;
    // One byte beyond the limit distinguishes an exact match from a file
    // that starts with the entire sent copy. Never read a large file in full.
    let limit = MAX_BYTES as u64 + 1;
    let mut sample = Vec::new();
    (&input).take(limit).read_to_end(&mut sample).ok()?;
    let after = input.metadata().ok()?;
    if stamp(&before) != stamp(&after) || sample.len() as u64 != before.len().min(limit) {
        return None;
    }
    Some((stamp(&before), sample))
}

#[cfg(not(target_os = "linux"))]
fn read(_: &Path) -> Option<(Version, Vec<u8>)> {
    None
}

pub(super) fn pick(app: &tauri::AppHandle, comparing: bool) -> Result<Selection> {
    use tauri_plugin_dialog::DialogExt;
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let title = if comparing {
        zerus_client_core::text!("Choose a file to compare")
    } else {
        zerus_client_core::text!("Choose a text file")
    };
    let file = app
        .dialog()
        .file()
        .set_title(crate::native_text::render(&title))
        .set_parent(&window)
        .blocking_pick_file()
        .ok_or("cancelled")?;
    Selection::read(file.into_path().map_err(|_| "document")?)
}

#[cfg(target_os = "linux")]
struct Preview {
    saving: bool,
    recipient: String,
    message: String,
    contents: String,
    digest: String,
    details: String,
}

// The ordinary message box cannot scroll. Keep recipient and consent visible
// beside a readable file preview, with the exact wire text in Details. No
// document or proposal is interpreted as markup or as a format string.
#[cfg(target_os = "linux")]
fn show(parent: &gtk::ApplicationWindow, preview: Preview, send: std::sync::mpsc::Sender<bool>) {
    use crate::native_text::render;
    use gtk::{prelude::*, ResponseType};
    use zerus_client_core::text;

    let (title, button, tab, note) = if preview.saving {
        (text!("Save matching copy?"), text!("Save copy"), text!("Destination file"),
         text!("Zerus will save the exact text sent to this recipient. If the file already exists, Zerus will leave it unchanged."))
    } else {
        (text!("Send a copy of the text?"), text!("Send text"), text!("Preview"),
         text!("The recipient will receive the text and may keep it in the session history. The extension cannot read the file."))
    };
    let dialog = gtk::Dialog::with_buttons(
        Some(&render(&title)),
        Some(parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        &[
            (&render(&text!("Cancel")), ResponseType::Cancel),
            (&render(&button), ResponseType::Accept),
        ],
    );
    dialog.set_default_response(ResponseType::Cancel);
    dialog.set_default_size(700, if preview.saving { 370 } else { 520 });

    let line = |value: &str| {
        gtk::Label::builder()
            .label(value)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(72)
            .xalign(0.0)
            .build()
    };
    let scroll = |value: &str| {
        let buffer = gtk::TextBuffer::new(None::<&gtk::TextTagTable>);
        buffer.set_text(value);
        let text = gtk::TextView::builder()
            .buffer(&buffer)
            .editable(false)
            .cursor_visible(false)
            .left_margin(14)
            .right_margin(14)
            .top_margin(12)
            .bottom_margin(12)
            .wrap_mode(gtk::WrapMode::WordChar)
            .build();
        let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
        scroll.add(&text);
        scroll
    };
    let area = dialog.content_area();
    area.set_border_width(14);
    area.set_spacing(12);
    area.add(&line(&format!(
        "{}: {}",
        render(&text!("Recipient")),
        preview.recipient
    )));
    let tabs = gtk::Notebook::new();
    let pane = gtk::Box::new(gtk::Orientation::Vertical, 10);
    pane.set_border_width(12);
    pane.add(&line(&preview.message));
    pane.add(&scroll(&preview.contents));
    pane.add(&line(&format!("SHA-256: {}", preview.digest)));
    tabs.append_page(&pane, Some(&gtk::Label::new(Some(&render(&tab)))));
    tabs.append_page(
        &scroll(&preview.details),
        Some(&gtk::Label::new(Some(&render(&text!("Details"))))),
    );
    area.add(&tabs);
    area.add(&line(&render(&note)));

    let closed = send.clone();
    dialog.connect_destroy(move |_| {
        let _ = closed.send(false);
    });
    dialog.connect_response(move |dialog, response| {
        let _ = send.send(response == ResponseType::Accept);
        if response != ResponseType::DeleteEvent {
            dialog.close();
        }
    });
    dialog.show_all();
}

#[cfg(target_os = "linux")]
pub(super) fn confirm(
    app: &tauri::AppHandle,
    entry: &super::Entry,
    doc: &Document,
    details: String,
) -> Result<bool> {
    let mut message = format!(
        "{}: {}",
        entry.id,
        entry.pending.as_ref().ok_or("stale")?.text
    );
    if let Some(note) = entry.comparison_note() {
        message.push('\n');
        message.push_str(&note);
    }
    let preview = Preview {
        saving: false,
        recipient: entry.review_targets(true).0.name.clone(),
        message,
        contents: doc.text.clone(),
        digest: doc.sha256.clone(),
        details,
    };
    confirm_preview(app, preview)
}

#[cfg(target_os = "linux")]
impl Preview {
    fn export(entry: &super::Entry, copy: super::export::CopyReview<'_>) -> Self {
        Self {
            saving: true,
            recipient: copy.recipient.name.clone(),
            message: format!(
                "{}: {}",
                crate::native_text::render(&zerus_client_core::text!("Package")),
                entry.id
            ),
            contents: copy.destination.to_owned(),
            digest: copy.digest.to_owned(),
            details: copy.body(entry),
        }
    }
}

#[cfg(target_os = "linux")]
pub(super) fn confirm_export(
    app: &tauri::AppHandle,
    entry: &super::Entry,
    copy: super::export::CopyReview<'_>,
) -> Result<bool> {
    confirm_preview(app, Preview::export(entry, copy))
}

#[cfg(target_os = "linux")]
fn confirm_preview(app: &tauri::AppHandle, preview: Preview) -> Result<bool> {
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let (send, receive) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        if let Ok(parent) = window.gtk_window() {
            show(&parent, preview, send);
        }
    })
    .map_err(|_| UNAVAILABLE)?;
    Ok(receive.recv().map_err(|_| UNAVAILABLE)? && crate::main_window(app).is_some())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn confirm(
    _: &tauri::AppHandle,
    _: &super::Entry,
    _: &Document,
    _: String,
) -> Result<bool> {
    Err(UNAVAILABLE)
}
