//! Opens the files of a workspace, and only those.
//!
//! A path can turn into a link that leads out of the workspace at any time, also right after a check
//! of the path. So the check is part of opening: no link is followed on the way to the file. All text
//! and facts that Frigg shows of a file have to come from here.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

/// Opens a file that is inside of `root` at this moment. Links are fine if they lead to such a file.
///
/// A hard link is no different from the file itself. Systems other than Linux and macOS open the file
/// without a check, so there the path has to be checked before.
pub(crate) fn open(root: &Path, path: &Path) -> io::Result<File> {
    if cfg!(not(any(target_os = "linux", target_os = "macos"))) {
        return File::open(path);
    }
    if is_written_below(root, path)
        && let Ok(file) = open_without_links(path)
    {
        return Ok(file);
    }
    let target = path.canonicalize()?;
    if !target.starts_with(root.canonicalize()?) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "it leads outside of the workspace",
        ));
    }
    open_without_links(&target)
}

/// Like [`std::fs::read`], for a file inside of `root`.
pub(crate) fn read(root: &Path, path: &Path) -> io::Result<Vec<u8>> {
    let mut content = Vec::new();
    open(root, path)?.read_to_end(&mut content)?;
    Ok(content)
}

/// Like [`std::fs::read_to_string`], for a file inside of `root`.
pub(crate) fn read_to_string(root: &Path, path: &Path) -> io::Result<String> {
    let mut text = String::new();
    open(root, path)?.read_to_string(&mut text)?;
    Ok(text)
}

/// Whether an error of [`open`] says that there is no such file inside of the workspace. It can be
/// that the file went away, or that something on the way to it is a link to the outside.
pub(crate) fn is_not_inside(error: &io::Error) -> bool {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if error.raw_os_error() == Some(libc::ELOOP) {
        // It turned into a link again.
        return true;
    }
    error.raw_os_error().is_none()
        || matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        )
}

/// Every opened file pays for this check, so it only compares bytes. A path that is written in another
/// way is no error: [`open`] then finds out where it leads.
fn is_written_below(root: &Path, path: &Path) -> bool {
    let path = path.as_os_str().as_encoded_bytes();
    path.strip_prefix(root.as_os_str().as_encoded_bytes())
        .and_then(|rest| rest.strip_prefix(b"/"))
        .is_some_and(|rest| rest.split(|byte| *byte == b'/').all(|part| part != b".."))
}

/// Fails if any part of `path` is a link.
#[cfg(target_os = "linux")]
fn open_without_links(path: &Path) -> io::Result<File> {
    use std::sync::OnceLock;
    // Linux has the call since 5.6, and some containers forbid it.
    static HAS_CALL: OnceLock<bool> = OnceLock::new();
    let has_call = HAS_CALL.get_or_init(|| {
        let tried = linux::open_without_links(Path::new("/"));
        let error = tried.err().and_then(|error| error.raw_os_error());
        !matches!(error, Some(libc::ENOSYS | libc::EPERM))
    });
    if *has_call {
        linux::open_without_links(path)
    } else {
        linux::open_step_by_step(path)
    }
}

/// Fails if any part of `path` is a link. Versions before macOS 11 ignore that.
#[cfg(target_os = "macos")]
fn open_without_links(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = File::options();
    options.read(true).custom_flags(libc::O_NOFOLLOW_ANY);
    options.open(path)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_without_links(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux {
    use std::ffi::{CString, OsStr};
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Component, Path};

    pub(super) fn open_without_links(path: &Path) -> io::Result<File> {
        let path = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: zeros are valid for this struct of numbers.
        let mut how = unsafe { std::mem::zeroed::<libc::open_how>() };
        how.flags = (libc::O_RDONLY | libc::O_CLOEXEC) as u64;
        how.resolve = libc::RESOLVE_NO_SYMLINKS;
        opened(|| {
            // SAFETY: the path ends with a zero, and the size is that of the struct.
            let file = unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    libc::AT_FDCWD,
                    path.as_ptr(),
                    &raw const how,
                    size_of::<libc::open_how>(),
                )
            };
            file as RawFd
        })
    }

    /// Opens every directory on the way from the one before.
    pub(super) fn open_step_by_step(path: &Path) -> io::Result<File> {
        let mut parts = path.components();
        if parts.next() != Some(Component::RootDir) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut parts = parts.map(Component::as_os_str).peekable();
        let mut at = open_at(libc::AT_FDCWD, OsStr::new("/"), libc::O_PATH)?;
        while let Some(part) = parts.next() {
            let flags = match parts.peek() {
                Some(_) => libc::O_PATH | libc::O_DIRECTORY,
                None => libc::O_RDONLY,
            };
            at = open_at(at.as_raw_fd(), part, flags)?;
        }
        Ok(at)
    }

    fn open_at(directory: RawFd, name: &OsStr, flags: i32) -> io::Result<File> {
        let name = CString::new(name.as_bytes())?;
        let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: the name ends with a zero, and the directory stays open during the call.
        opened(|| unsafe { libc::openat(directory, name.as_ptr(), flags) })
    }

    fn opened(mut open: impl FnMut() -> RawFd) -> io::Result<File> {
        loop {
            let file = open();
            if file >= 0 {
                // SAFETY: the system has just opened the file for this call alone.
                return Ok(unsafe { File::from_raw_fd(file) });
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn only_files_inside_of_the_workspace_open() {
        let name = format!("frigg-workspace-file-{}", std::process::id());
        let base = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&base);
        // A folder next to the workspace whose name begins in the same way.
        let (root, outside) = (base.join("work"), base.join("work-outside"));
        fs::create_dir_all(root.join("src/deep")).expect("workspace");
        fs::create_dir_all(outside.join("deep")).expect("outside");
        for (directory, text) in [(&root.join("src"), "inside"), (&outside, "outside")] {
            fs::write(directory.join("a.txt"), text).expect("file");
            fs::write(directory.join("deep/b.txt"), text).expect("file");
        }
        for (target, link) in [
            (Path::new("a.txt"), "src/link.txt"),
            (Path::new("link.txt"), "src/link-to-link.txt"),
            (&root.join("src/a.txt"), "absolute.txt"),
            (Path::new("src"), "folder"),
            (Path::new("../src/deep"), "src/folder"),
            (Path::new("../work-outside/a.txt"), "leak.txt"),
            (&outside, "leak"),
            (Path::new("leak"), "leak-to-leak"),
            (Path::new("../work-outside/../work/src"), "around"),
        ] {
            symlink(target, root.join(link)).expect("link");
        }

        // The temporary directory of macOS is behind a link.
        for root in [root.clone(), root.canonicalize().expect("workspace")] {
            for (path, is_inside) in [
                ("src/a.txt", true),
                ("src/deep/b.txt", true),
                ("src/link.txt", true),
                ("src/link-to-link.txt", true),
                ("absolute.txt", true),
                ("folder/a.txt", true),
                ("folder/deep/b.txt", true),
                ("src/folder/b.txt", true),
                ("around/deep/b.txt", true),
                ("src/../src/a.txt", true),
                ("leak.txt", false),
                ("leak/a.txt", false),
                ("leak/deep/b.txt", false),
                ("leak-to-leak/a.txt", false),
                ("../work-outside/a.txt", false),
                ("src/../../work-outside/a.txt", false),
            ] {
                let found = read_to_string(&root, &root.join(path));
                let expected = match is_inside {
                    true => Ok("inside".to_owned()),
                    false => Err(io::ErrorKind::PermissionDenied),
                };
                assert_eq!(found.map_err(|error| error.kind()), expected, "{path}");
            }
            let missing = read(&root, &root.join("src/missing.txt"));
            let missing = missing.expect_err("there is no such file");
            assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        }

        #[cfg(target_os = "linux")]
        {
            let root = root.canonicalize().expect("workspace");
            for path in ["src/a.txt", "src/deep/b.txt", "src/deep", "."] {
                linux::open_step_by_step(&root.join(path)).expect(path);
            }
            for path in ["src/link.txt", "folder/a.txt", "leak/a.txt", "missing"] {
                linux::open_step_by_step(&root.join(path)).expect_err(path);
            }
        }
        fs::remove_dir_all(&base).expect("clean up");
    }
}
