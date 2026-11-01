//! Checks for fixed, administrator-owned native helpers.
#[cfg(target_os = "macos")]
use std::fs;

#[cfg(target_os = "macos")]
pub(crate) fn root_owned_paths(paths: &[&str]) -> bool {
    use std::os::unix::fs::MetadataExt;
    paths.iter().all(|path| {
        fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.uid() == 0
                && metadata.mode() & 0o022 == 0
                && !metadata.file_type().is_symlink()
        })
    })
}
