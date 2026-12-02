//! Explicit, leased cleanup of Swift compiler module caches only.
use super::{error, BuildLock, Result};
use std::{
    ffi::{CStr, CString, OsStr, OsString},
    fs::File,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::MetadataExt,
        },
    },
    path::{Component, Path, PathBuf},
};

fn name(value: &OsStr) -> Result<CString> {
    CString::new(value.as_bytes()).map_err(error)
}
fn directory(parent: &File, child: &OsStr) -> Result<File> {
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name(child)?.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(error(std::io::Error::last_os_error()));
    }
    let file = unsafe { File::from_raw_fd(fd) };
    if file.metadata().map_err(error)?.dev() != parent.metadata().map_err(error)?.dev() {
        return Err("Module cache crosses a filesystem boundary.".into());
    }
    Ok(file)
}
fn relative(root: &File, path: &Path) -> Result<File> {
    let mut file = root.try_clone().map_err(error)?;
    for component in path.components() {
        let Component::Normal(child) = component else {
            return Err("Invalid relative module cache path.".into());
        };
        file = directory(&file, child)?;
    }
    Ok(file)
}
fn entries(file: &File) -> Result<Vec<OsString>> {
    // A fresh description gives every enumeration its own directory offset.
    let scan = directory(file, OsStr::new("."))?;
    use std::os::fd::IntoRawFd;
    let fd = scan.into_raw_fd();
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        unsafe {
            libc::close(fd);
        }
        return Err(error(std::io::Error::last_os_error()));
    }
    let result = (|| {
        let mut names = Vec::new();
        loop {
            // readdir uses errno to distinguish end-of-directory from error.
            #[cfg(target_os = "macos")]
            unsafe {
                *libc::__error() = 0;
            }
            #[cfg(target_os = "linux")]
            unsafe {
                *libc::__errno_location() = 0;
            }
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                let failure = std::io::Error::last_os_error();
                if failure.raw_os_error() != Some(0) {
                    return Err(error(failure));
                }
                break;
            }
            let bytes = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if bytes != b"." && bytes != b".." {
                names.push(OsString::from_vec(bytes.to_vec()));
            }
        }
        names.sort();
        Ok(names)
    })();
    unsafe {
        libc::closedir(stream);
    }
    result
}
fn metadata(parent: &File, child: &OsStr) -> Result<libc::stat> {
    let mut value = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name(child)?.as_ptr(),
            value.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(error(std::io::Error::last_os_error()));
    }
    let value = unsafe { value.assume_init() };
    if value.st_mode & libc::S_IFMT == libc::S_IFLNK {
        return Err("Linked path in Swift module cache tree; cleanup refused.".into());
    }
    Ok(value)
}
fn protected(child: &OsStr) -> bool {
    let bytes = child.as_bytes();
    bytes == b"Modules"
        || bytes.ends_with(b".dSYM")
        || bytes.ends_with(b".lock")
        || bytes.ends_with(b"receipt.json")
        || bytes == b"development-build.json"
        || bytes == b"release-preparation.json"
}
fn discover(file: &File, path: &Path, found: &mut Vec<PathBuf>, in_cache: bool) -> Result<()> {
    for child in entries(file)? {
        let meta = metadata(file, &child)?;
        if protected(&child) {
            if in_cache {
                return Err("Protected artifact inside ModuleCache; cleanup refused.".into());
            }
            continue;
        }
        if meta.st_mode & libc::S_IFMT == libc::S_IFDIR {
            let next = directory(file, &child)?;
            let target = child == "ModuleCache"
                && matches!(
                    path.file_name().and_then(OsStr::to_str),
                    Some("debug" | "release")
                );
            let child_path = path.join(&child);
            // Preflight every cache entry before deleting anything.
            discover(&next, &child_path, found, in_cache || target)?;
            if target && !in_cache {
                found.push(child_path);
            }
        } else if in_cache && meta.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err("Nonregular module cache entry; cleanup refused.".into());
        }
    }
    Ok(())
}
fn remove(parent: &File, child: &OsStr, lease: &BuildLock) -> Result<()> {
    lease.validate()?;
    let before = metadata(parent, child)?;
    if protected(child) {
        return Err("Protected module cache entry; cleanup refused.".into());
    }
    let flags = if before.st_mode & libc::S_IFMT == libc::S_IFDIR {
        let opened = directory(parent, child)?;
        let opened_meta = opened.metadata().map_err(error)?;
        if (opened_meta.dev(), opened_meta.ino()) != (before.st_dev as u64, before.st_ino as u64) {
            return Err("Module cache directory changed.".into());
        }
        for entry in entries(&opened)? {
            remove(&opened, &entry, lease)?;
        }
        libc::AT_REMOVEDIR
    } else if before.st_mode & libc::S_IFMT == libc::S_IFREG {
        0
    } else {
        return Err("Nonregular module cache entry; cleanup refused.".into());
    };
    let after = metadata(parent, child)?;
    if (before.st_dev, before.st_ino, before.st_mode) != (after.st_dev, after.st_ino, after.st_mode)
    {
        return Err("Module cache entry changed.".into());
    }
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name(child)?.as_ptr(), flags) } != 0 {
        return Err(error(std::io::Error::last_os_error()));
    }
    Ok(())
}
pub(super) fn run(root: &Path) -> Result<serde_json::Value> {
    let root = root.canonicalize().map_err(error)?;
    let lease = BuildLock::acquire(&root)?;
    clean(&root, &lease)
}
fn clean(root: &Path, lease: &BuildLock) -> Result<serde_json::Value> {
    lease.validate()?;
    let root_file = File::open(root).map_err(error)?;
    let build = directory(&root_file, OsStr::new(".build"))?;
    // Missing Swift output is an empty successful cleanup, not a reason to
    // create a second artifact tree or follow an alternative location.
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            build.as_raw_fd(),
            c"swift".as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        let failure = std::io::Error::last_os_error();
        if failure.kind() == std::io::ErrorKind::NotFound {
            return Ok(serde_json::json!({"removed": []}));
        }
        return Err(error(failure));
    }
    let swift = directory(&build, OsStr::new("swift"))?;
    let mut found = Vec::new();
    discover(&swift, Path::new(""), &mut found, false)?;
    for path in &found {
        let parent = relative(&swift, path.parent().ok_or("Missing cache parent")?)?;
        remove(
            &parent,
            path.file_name().ok_or("Missing cache name")?,
            lease,
        )?;
    }
    lease.validate()?;
    Ok(
        serde_json::json!({"removed": found.iter().map(|path| Path::new(".build/swift").join(path)).collect::<Vec<_>>()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, fs, os::unix::fs::symlink, sync::mpsc, time::Duration};

    fn fresh(root: &Path) -> BuildLock {
        BuildLock::acquire_from_environment(root, &BTreeMap::new()).unwrap()
    }
    fn write(root: &Path, path: &str) -> PathBuf {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"preserved fixture bytes").unwrap();
        path
    }

    #[test]
    fn module_cache_cleanup_removes_only_exact_profile_caches_and_preserves_artifacts() {
        let fixture = super::super::tests::Fixture::new();
        let root = &fixture.0;
        let lease = fresh(root);
        assert_eq!(
            clean(root, &lease).unwrap()["removed"],
            serde_json::json!([])
        );
        let lock_before = fs::metadata(root.join(".build/artifacts.lock")).unwrap();
        for path in [
            ".build/swift/debug/ModuleCache/first.pcm",
            ".build/swift/arm64-apple-macosx/release/ModuleCache/hash/second.pcm",
        ] {
            write(root, path);
        }
        let preserved = [
            ".build/swift/debug/Modules/module.swiftmodule",
            ".build/swift/debug/Ruycast",
            ".build/swift/debug/Ruycast.dSYM/Contents/Resources/DWARF/Ruycast",
            ".build/swift/debug/modulecache/lowercase.pcm",
            ".build/swift/debug/OtherModuleCache/cache.pcm",
            ".build/swift/not-profile/ModuleCache/cache.pcm",
            ".build/elsewhere/debug/ModuleCache/cache.pcm",
            ".build/receipts/check.json",
            ".build/full-rust-release/development-build.json",
            ".build/full-rust-release/release-preparation.json",
            ".build/signing-proof/proof",
            "rust-native/src/source-edit.rs",
        ]
        .map(|path| write(root, path));
        let result = clean(root, &lease).unwrap();
        assert_eq!(result["removed"].as_array().unwrap().len(), 2);
        assert!(!root.join(".build/swift/debug/ModuleCache").exists());
        assert!(!root
            .join(".build/swift/arm64-apple-macosx/release/ModuleCache")
            .exists());
        for path in preserved {
            assert_eq!(fs::read(path).unwrap(), b"preserved fixture bytes");
        }
        let lock_after = fs::metadata(root.join(".build/artifacts.lock")).unwrap();
        assert_eq!(
            (lock_before.dev(), lock_before.ino()),
            (lock_after.dev(), lock_after.ino())
        );
        lease.validate().unwrap();
        assert_eq!(
            clean(root, &lease).unwrap()["removed"],
            serde_json::json!([])
        );
    }

    #[test]
    fn module_cache_cleanup_rejects_linked_tree_candidate_and_child_before_deletion() {
        for linked in ["swift", "profile", "cache", "child"] {
            let fixture = super::super::tests::Fixture::new();
            let root = &fixture.0;
            let lease = fresh(root);
            let external = root.join("external");
            fs::create_dir_all(&external).unwrap();
            let sentinel = write(root, "external/sentinel.pcm");
            let ordinary = if linked == "swift" {
                symlink(&external, root.join(".build/swift")).unwrap();
                None
            } else {
                let ordinary = write(root, ".build/swift/a/debug/ModuleCache/cache.pcm");
                let profile = root.join(".build/swift/z/release");
                fs::create_dir_all(profile.parent().unwrap()).unwrap();
                match linked {
                    "profile" => symlink(&external, &profile).unwrap(),
                    "cache" => {
                        fs::create_dir(&profile).unwrap();
                        symlink(&external, profile.join("ModuleCache")).unwrap();
                    }
                    _ => {
                        fs::create_dir_all(profile.join("ModuleCache")).unwrap();
                        symlink(&sentinel, profile.join("ModuleCache/linked.pcm")).unwrap();
                    }
                }
                Some(ordinary)
            };
            assert!(clean(root, &lease).is_err(), "linked {linked}");
            assert_eq!(fs::read(&sentinel).unwrap(), b"preserved fixture bytes");
            if let Some(path) = ordinary {
                assert!(path.is_file(), "preflight must precede deletion");
            }
        }
    }

    #[test]
    fn module_cache_cleanup_refuses_protected_content_inside_a_cache() {
        let fixture = super::super::tests::Fixture::new();
        let root = &fixture.0;
        let lease = fresh(root);
        let ordinary = write(root, ".build/swift/debug/ModuleCache/cache.pcm");
        let protected = write(root, ".build/swift/debug/ModuleCache/kept.dSYM/symbols");
        assert!(clean(root, &lease).is_err());
        assert!(ordinary.is_file() && protected.is_file());
    }

    #[test]
    fn module_cache_cleanup_waits_for_competing_artifact_lease() {
        let fixture = super::super::tests::Fixture::new();
        let root = fixture.0.clone();
        let held = fresh(&root);
        let cache = write(&root, ".build/swift/debug/ModuleCache/cache.pcm");
        let (starting, started) = mpsc::channel();
        let (finished, completion) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            starting.send(()).unwrap();
            let lease = fresh(&root);
            finished.send(clean(&root, &lease)).unwrap();
        });
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        let blocked = matches!(
            completion.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        let preserved = cache.is_file();
        drop(held);
        let result = completion.recv_timeout(Duration::from_secs(5));
        worker.join().unwrap();
        assert!(blocked && preserved);
        result.unwrap().unwrap();
        assert!(!cache.exists());
    }
}
