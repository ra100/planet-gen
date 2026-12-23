//! The files an export works with: staged faces, staging metadata and the
//! finished maps.
//!
//! Natively this is `std::fs`. The browser has no file system, so there the
//! same calls act on files held in memory, which the app then offers as one
//! download.

#[cfg(not(target_arch = "wasm32"))]
pub use disk::*;
#[cfg(target_arch = "wasm32")]
pub use memory::*;

#[cfg(not(target_arch = "wasm32"))]
mod disk {
    use std::path::Path;

    pub use std::fs::{
        File, create_dir, create_dir_all, metadata, read_to_string, remove_dir_all, remove_file,
        rename, write,
    };

    pub type MappedFile = memmap2::Mmap;

    /// Opens `path` for reading and writing, creating it if needed.
    pub fn open_read_write(path: &Path, truncate: bool) -> std::io::Result<File> {
        std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(truncate)
            .open(path)
    }

    /// Maps a finished file. The caller must not write to it afterwards.
    pub fn map_file(path: &Path) -> std::io::Result<MappedFile> {
        let file = File::open(path)?;
        // SAFETY: `Mmap::map` requires that the file is not modified while mapped.
        // Face files are fully written and size-validated before any sampler is
        // constructed, so the mapping never observes a partial or changing file.
        unsafe { memmap2::Mmap::map(&file) }
    }

    pub fn exists(path: &Path) -> bool {
        path.exists()
    }

    /// Keeps staging folders of concurrently running apps apart.
    pub fn process_id() -> u32 {
        std::process::id()
    }
}

/// In-memory files, compiled natively only so tests can cover them.
#[cfg(any(test, target_arch = "wasm32"))]
#[cfg_attr(
    not(target_arch = "wasm32"),
    expect(dead_code, reason = "native tests exercise only part of the store")
)]
mod memory {
    use std::collections::BTreeMap;
    use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    /// Contents are shared with [`map_file`]; writing after mapping copies.
    type Files = BTreeMap<PathBuf, Arc<Vec<u8>>>;

    static FILES: Mutex<Files> = Mutex::new(BTreeMap::new());

    pub type MappedFile = Arc<Vec<u8>>;

    fn files() -> MutexGuard<'static, Files> {
        FILES.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn missing(path: &Path) -> Error {
        Error::new(ErrorKind::NotFound, format!("no file {}", path.display()))
    }

    /// A cursor into a stored file.
    pub struct File {
        path: PathBuf,
        position: usize,
    }

    impl File {
        pub fn create(path: impl AsRef<Path>) -> Result<Self> {
            open_read_write(path.as_ref(), true)
        }
    }

    impl Write for File {
        fn write(&mut self, bytes: &[u8]) -> Result<usize> {
            let mut files = files();
            let contents = files
                .get_mut(&self.path)
                .ok_or_else(|| missing(&self.path))?;
            let contents = Arc::make_mut(contents);
            let end = self.position + bytes.len();
            if contents.len() < end {
                contents.resize(end, 0);
            }
            contents[self.position..end].copy_from_slice(bytes);
            self.position = end;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    impl Read for File {
        fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
            let files = files();
            let contents = files.get(&self.path).ok_or_else(|| missing(&self.path))?;
            let rest = contents.get(self.position..).unwrap_or_default();
            let count = rest.len().min(buffer.len());
            buffer[..count].copy_from_slice(&rest[..count]);
            self.position += count;
            Ok(count)
        }
    }

    impl Seek for File {
        fn seek(&mut self, target: SeekFrom) -> Result<u64> {
            let base = match target {
                SeekFrom::Start(_) => 0,
                SeekFrom::Current(_) => self.position as i64,
                SeekFrom::End(_) => metadata(&self.path)?.len() as i64,
            };
            let position = match target {
                SeekFrom::Start(offset) => i64::try_from(offset).ok(),
                SeekFrom::Current(offset) | SeekFrom::End(offset) => base.checked_add(offset),
            };
            self.position = position
                .and_then(|position| usize::try_from(position).ok())
                .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
            Ok(self.position as u64)
        }
    }

    pub struct Metadata(u64);

    impl Metadata {
        pub(crate) fn len(&self) -> u64 {
            self.0
        }
    }

    pub fn metadata(path: impl AsRef<Path>) -> Result<Metadata> {
        let path = path.as_ref();
        files()
            .get(path)
            .map(|contents| Metadata(contents.len() as u64))
            .ok_or_else(|| missing(path))
    }

    pub fn open_read_write(path: &Path, truncate: bool) -> Result<File> {
        let mut files = files();
        let contents = files.entry(path.to_owned()).or_default();
        if truncate {
            *contents = Arc::default();
        }
        Ok(File {
            path: path.to_owned(),
            position: 0,
        })
    }

    pub fn map_file(path: &Path) -> Result<MappedFile> {
        files().get(path).cloned().ok_or_else(|| missing(path))
    }

    pub fn exists(path: &Path) -> bool {
        files().contains_key(path)
    }

    pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Result<()> {
        files().insert(
            path.as_ref().to_owned(),
            Arc::new(contents.as_ref().to_vec()),
        );
        Ok(())
    }

    pub fn read_to_string(path: impl AsRef<Path>) -> Result<String> {
        let contents = map_file(path.as_ref())?;
        String::from_utf8(contents.to_vec())
            .map_err(|error| Error::new(ErrorKind::InvalidData, error))
    }

    pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        let mut files = files();
        let contents = files
            .remove(from.as_ref())
            .ok_or_else(|| missing(from.as_ref()))?;
        files.insert(to.as_ref().to_owned(), contents);
        Ok(())
    }

    pub fn remove_file(path: impl AsRef<Path>) -> Result<()> {
        files()
            .remove(path.as_ref())
            .map(drop)
            .ok_or_else(|| missing(path.as_ref()))
    }

    // Folders exist only as path prefixes.
    pub fn create_dir(_path: impl AsRef<Path>) -> Result<()> {
        Ok(())
    }

    pub fn create_dir_all(_path: impl AsRef<Path>) -> Result<()> {
        Ok(())
    }

    pub fn remove_dir_all(path: impl AsRef<Path>) -> Result<()> {
        files().retain(|file, _| !file.starts_with(path.as_ref()));
        Ok(())
    }

    pub fn process_id() -> u32 {
        0
    }

    /// Removes every file under `folder` and returns them by path.
    pub fn take_folder(folder: &Path) -> Vec<(PathBuf, Arc<Vec<u8>>)> {
        files()
            .extract_if(.., |file, _| file.starts_with(folder))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::memory;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::path::Path;

    #[test]
    fn memory_files_support_the_staging_access_pattern() {
        let root = Path::new("memory-staging-test");
        let path = root.join("face.raw");
        let mut file = memory::open_read_write(&path, false).unwrap();
        file.seek(SeekFrom::Start(4)).unwrap();
        file.write_all(&[5, 6]).unwrap();
        // Reopening without truncation keeps the tile already written.
        let mut file = memory::open_read_write(&path, false).unwrap();
        file.write_all(&[1, 2]).unwrap();
        assert_eq!(*memory::map_file(&path).unwrap(), [1, 2, 0, 0, 5, 6]);
        assert_eq!(memory::metadata(&path).unwrap().len(), 6);
        file.seek(SeekFrom::Start(4)).unwrap();
        let mut tail = [0; 2];
        file.read_exact(&mut tail).unwrap();
        assert_eq!(tail, [5, 6]);
        assert!(file.read_exact(&mut tail).is_err());

        let published = root.join("face.done");
        memory::rename(&path, &published).unwrap();
        assert!(!memory::exists(&path));
        memory::write("memory-staging-test-other", "kept").unwrap();
        let taken = memory::take_folder(root);
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, published);
        assert_eq!(
            memory::read_to_string("memory-staging-test-other").unwrap(),
            "kept"
        );
    }
}
