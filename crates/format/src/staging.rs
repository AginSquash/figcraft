//! The staging file a save writes before one atomic rename puts it at its destination.

#![cfg(not(target_arch = "wasm32"))]

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// Create the staging file for `dest`, with the permissions of the file it replaces from the
/// start, so a private file's content is never readable under default ones.
///
/// It is created exclusively under a unique short name: a file or symlink that already exists at
/// that name is never truncated or followed, separate writers (also of separate processes) never
/// share one, and a long destination name never makes it pass `NAME_MAX`. It is on the
/// destination's volume, so the rename is atomic, and beside `dest` unless a cloud storage app
/// would see it there ([`away_from_sync`]).
pub(crate) fn create(dest: &Path) -> io::Result<(PathBuf, File)> {
    create_with(dest, cloud_storage().as_deref())
}

/// [`create`], where `cloud` holds the folders of the cloud storage apps.
pub(crate) fn create_with(dest: &Path, cloud: Option<&Path>) -> io::Result<(PathBuf, File)> {
    let beside = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let (tmp, file) = match cloud.and_then(|cloud| away_from_sync(beside, cloud)).map(|dir| create_in(&dir)) {
        Some(Ok(created)) => created,
        _ => create_in(beside)?,
    };
    if let Ok(old) = std::fs::metadata(dest) {
        let _ = file.set_permissions(old.permissions());
    }
    Ok((tmp, file))
}

fn create_in(dir: &Path) -> io::Result<(PathBuf, File)> {
    // The counter is unique within this process, so only a leftover of a dead process that now
    // shares our process id can collide, and a later counter won't.
    for _ in 0..8 {
        let tmp = dir.join(format!(".figcraft-tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free staging name"))
}

/// Where macOS keeps the streamed folders of Google Drive, Dropbox, OneDrive and the like.
fn cloud_storage() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|_| cfg!(target_os = "macos"))?;
    Some(PathBuf::from(home).join("Library/CloudStorage"))
}

/// The user's own temporary folder, for a file whose folder `beside` is inside `cloud`.
///
/// Google Drive uploads a staging file it sees beside the document as a file of its own, then
/// takes the rename for that upload becoming the document: the document gets a new cloud id, and
/// the old one goes to the trash with its version history.
///
/// Only there: a file made in its folder takes that folder's group and access list, which one
/// moved in doesn't, so in a shared folder other users would lose their access. And only when the
/// rename is atomic (one volume) and no other user can look into the temporary folder.
#[cfg(target_os = "macos")]
fn away_from_sync(beside: &Path, cloud: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;

    if !beside.canonicalize().ok()?.starts_with(cloud.canonicalize().ok()?) {
        return None;
    }
    let temp = std::env::temp_dir();
    let (there, here) = (std::fs::metadata(&temp).ok()?, std::fs::metadata(beside).ok()?);
    (there.is_dir() && there.mode() & 0o077 == 0 && there.dev() == here.dev()).then_some(temp)
}

#[cfg(not(target_os = "macos"))]
fn away_from_sync(_: &Path, _: &Path) -> Option<PathBuf> {
    None
}
