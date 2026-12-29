//! A single reviewed text copy. Keep the path private to the native picker
//! and never consult it to reconstruct an interrupted submission.
use super::{Result, UNAVAILABLE};
use std::path::{Path, PathBuf};
use zerus_client_core::send::snapshot::Document;

pub(super) struct Selection {
    path: PathBuf,
    version: Version,
    pub(super) document: Document,
}

// Device, inode and last metadata change (including content writes).
type Version = (u64, u64, i64, i64);

impl Selection {
    pub(super) fn read(path: PathBuf) -> Result<Self> {
        let (version, document) = read(&path).ok_or("document")?;
        Ok(Self {
            path,
            version,
            document,
        })
    }

    pub(super) fn recheck(self) -> Result<Document> {
        let (current, reread) = read(&self.path).ok_or("document")?;
        if current != self.version || reread.text != self.document.text {
            return Err("document");
        }
        // Only send the captured bytes even if the source changes again.
        Ok(self.document)
    }
}

#[cfg(target_os = "linux")]
fn read(path: &Path) -> Option<(Version, Document)> {
    use std::fs::{File, Metadata};
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    use zerus_client_core::send::snapshot::MAX_BYTES;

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
    let stamp = |m: &Metadata| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec());
    let before = pinned.metadata().ok()?;
    if !before.is_file() || !(1..=MAX_BYTES as u64).contains(&before.len()) {
        return None;
    }
    let input = File::open(format!("/proc/self/fd/{}", pinned.as_raw_fd())).ok()?;
    let mut text = String::new();
    (&input)
        .take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    let after = input.metadata().ok()?;
    if stamp(&before) != stamp(&after) || text.len() as u64 != before.len() {
        return None;
    }
    Some((stamp(&before), Document::new(text)?))
}

#[cfg(not(target_os = "linux"))]
fn read(_: &Path) -> Option<(Version, Document)> {
    None
}

pub(super) fn pick(app: &tauri::AppHandle) -> Result<Selection> {
    use tauri_plugin_dialog::DialogExt;
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let file = app
        .dialog()
        .file()
        .set_title(crate::native_text::render(&zerus_client_core::text!(
            "Choose a text file"
        )))
        .set_parent(&window)
        .blocking_pick_file()
        .ok_or("cancelled")?;
    Selection::read(file.into_path().map_err(|_| "document")?)
}

#[cfg(target_os = "linux")]
struct Preview {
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

    let dialog = gtk::Dialog::with_buttons(
        Some(&render(&text!("Send a copy of the text?"))),
        Some(parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        &[
            (&render(&text!("Cancel")), ResponseType::Cancel),
            (&render(&text!("Send text")), ResponseType::Accept),
        ],
    );
    dialog.set_default_response(ResponseType::Cancel);
    dialog.set_default_size(700, 520);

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
    let tab = |text: &str| gtk::Label::new(Some(text));
    tabs.append_page(&pane, Some(&tab(&render(&text!("Preview")))));
    tabs.append_page(
        &scroll(&preview.details),
        Some(&tab(&render(&text!("Details")))),
    );
    area.add(&tabs);
    area.add(&line(&render(&text!("The recipient will receive the text and may keep it in the session history. The extension cannot read the file."))));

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
    let window = crate::main_window(app).ok_or(UNAVAILABLE)?;
    let preview = Preview {
        recipient: entry.review_targets(true).0.name.clone(),
        message: format!(
            "{}: {}",
            entry.id,
            entry.pending.as_ref().ok_or("stale")?.text
        ),
        contents: doc.text.clone(),
        digest: doc.sha256.clone(),
        details,
    };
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
