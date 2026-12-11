use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::Serialize;

pub fn lock_writer() -> io::Result<(PathBuf, File)> {
    let dirs = ProjectDirs::from("", "", "open-atk")
        .ok_or_else(|| io::Error::other("could not locate the user data directory"))?;
    let directory = dirs.data_local_dir();
    fs::create_dir_all(directory)?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("writer.lock"))?;
    lock.try_lock().map_err(io::Error::other)?;
    Ok((directory.to_owned(), lock))
}

pub fn backup(directory: &Path, snapshot: &impl Serialize) -> io::Result<PathBuf> {
    let mut file = tempfile::Builder::new()
        .prefix("recovery-")
        .suffix(".json")
        .tempfile_in(directory)?;
    serde_json::to_writer_pretty(file.as_file_mut(), snapshot)?;
    writeln!(file)?;
    file.as_file().sync_all()?;
    let (_, path) = file.keep().map_err(|error| error.error)?;
    File::open(directory)?.sync_all()?;
    Ok(path)
}
