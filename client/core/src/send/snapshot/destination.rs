//! The native chooser and the installed helper use the same path rules.
//! Keep the first descriptor open until the helper settles to pin the inode.
use serde::{Deserialize, Serialize};
use std::ffi::CString;
use std::fs::File;
use std::os::fd::FromRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    pub path: String,
    pub device: u64,
    pub inode: u64,
}

pub fn filename(digest: &str) -> String {
    format!("zerus-{digest}.txt")
}

pub fn pin(path: &Path) -> Option<(Folder, File)> {
    let path = path.to_str()?;
    if !path.starts_with('/')
        || path.len() > 3584
        || path.split('/').any(|part| matches!(part, "." | ".."))
        || path.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
    {
        return None;
    }
    let name = CString::new(path).ok()?;
    // SAFETY: open_how consists of integer fields with zero defaults.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) as u64;
    how.resolve = libc::RESOLVE_NO_SYMLINKS;
    // SAFETY: name and how remain valid for this synchronous syscall.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            libc::AT_FDCWD,
            name.as_ptr(),
            &how as *const _,
            std::mem::size_of_val(&how),
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: openat2 returned a new descriptor owned by this invocation.
    let file = unsafe { File::from_raw_fd(fd as libc::c_int) };
    let meta = file.metadata().ok()?;
    Some((
        Folder {
            path: path.into(),
            device: meta.dev(),
            inode: meta.ino(),
        },
        file,
    ))
}

impl Folder {
    pub fn reopen(&self) -> Option<File> {
        let (current, file) = pin(Path::new(&self.path))?;
        (current == *self).then_some(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn only_a_real_directory_at_the_confirmed_location() {
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let tmp = Temp(root);
        let path = tmp.0.join("chosen");
        let moved = tmp.0.join("moved");
        fs::create_dir(&path).unwrap();
        let (id, _guard) = pin(&path).unwrap();
        assert!(id.reopen().is_some());
        assert!(pin(&path.join("../chosen")).is_none());
        assert!(pin(Path::new(".")).is_none());
        fs::rename(&path, &moved).unwrap();
        symlink(&moved, &path).unwrap();
        assert!(id.reopen().is_none());
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(id.reopen().is_none());
    }
}
