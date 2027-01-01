//! A directory timestamp can repeat across a rename, even at nanosecond
//! resolution. Keep one nonblocking descriptor for the lifetime of a census.
use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub(super) struct Changes(OwnedFd);

impl Changes {
    pub(super) fn new() -> io::Result<Self> {
        // SAFETY: inotify_init1 takes only flags and returns a fresh descriptor.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: this is the only owner of the newly allocated descriptor.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub(super) fn watch(&self, directory: &Path) -> io::Result<()> {
        // One event per catalog root suffices. Writes inside existing files
        // (including the Activity database) do not change directory membership.
        let mask = libc::IN_ONLYDIR
            | libc::IN_ONESHOT
            | libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_MOVED_FROM
            | libc::IN_MOVED_TO
            | libc::IN_DELETE_SELF
            | libc::IN_MOVE_SELF;
        let name = CString::new(directory.as_os_str().as_bytes())?;
        // SAFETY: the descriptor and terminated path live through the call.
        if unsafe { libc::inotify_add_watch(self.0.as_raw_fd(), name.as_ptr(), mask) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn changed(&self) -> bool {
        let mut item = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // Any event, lost watch or poll error invalidates the walk. Leave the
        // queue unread so later pages cannot forget the change.
        // SAFETY: item is one live pollfd for the duration of this call.
        unsafe { libc::poll(&mut item, 1, 0) != 0 }
    }
}
