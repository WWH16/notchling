//! Replaces a file only after its complete contents have been written.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

/// Writes `contents` to a new file beside `path`, then renames it over `path`.
///
/// # Errors
///
/// Fails when `path` has no file name, or the temporary file cannot be written or
/// renamed. The original file is left as it was.
pub fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;

    let (temp, mut file) = loop {
        let sequence = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = file_name.to_os_string();
        temp_name.push(format!(".notchling-tmp-{}-{sequence}", std::process::id()));
        let temp = parent.join(temp_name);
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };

    if let Err(error) = file.write_all(contents).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    drop(file);

    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    #[test]
    fn write_replaces_the_file_and_leaves_no_temp_file() {
        let dir = env::temp_dir().join(format!("notchling-atomic-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir is created");
        let path = dir.join("settings.json");
        write(&path, b"old").expect("first write");
        write(&path, b"new").expect("replacing write");
        assert_eq!(fs::read(&path).expect("file exists"), b"new");
        let names: Vec<_> = fs::read_dir(&dir)
            .expect("temp dir lists")
            .map(|entry| entry.expect("entry is readable").file_name())
            .collect();
        assert_eq!(names, ["settings.json"], "no temporary file is left behind");
        fs::remove_dir_all(&dir).expect("temp dir is removed");
    }
}
