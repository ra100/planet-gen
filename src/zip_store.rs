//! A minimal ZIP writer for the browser export download. Entries are stored
//! uncompressed (PNG and EXR already are compressed), so the archive is only
//! headers around the unchanged file bytes and the files never need a second
//! copy in WebAssembly memory.

const UTF8_NAMES: u16 = 1 << 11;
const VERSION: u16 = 20;
/// 1980-01-01, the earliest date ZIP can hold: the export has no file times.
const DOS_DATE: u16 = (1 << 5) | 1;

/// Builds the ZIP records around file contents that are written separately.
#[derive(Default)]
pub struct ZipStore {
    offset: u32,
    entries: u16,
    directory: Vec<u8>,
}

impl ZipStore {
    /// The record to write directly before the bytes of `contents`.
    pub fn entry(&mut self, name: &str, contents: &[u8]) -> Result<Vec<u8>, String> {
        let too_large = || "the export is too large for a ZIP download".to_owned();
        let size = u32::try_from(contents.len()).map_err(|_| too_large())?;
        let name_length = u16::try_from(name.len()).map_err(|_| "ZIP entry name is too long")?;

        // Shared by the local header and the central directory.
        let mut fields = Vec::with_capacity(26);
        for value in [VERSION, UTF8_NAMES, 0, 0, DOS_DATE] {
            fields.extend(value.to_le_bytes());
        }
        for value in [crc32(contents), size, size] {
            fields.extend(value.to_le_bytes());
        }
        fields.extend(name_length.to_le_bytes());
        fields.extend(0u16.to_le_bytes()); // extra field length

        let mut header = b"PK\x03\x04".to_vec();
        header.extend(&fields);
        header.extend(name.as_bytes());

        self.directory.extend(b"PK\x01\x02");
        self.directory.extend(VERSION.to_le_bytes());
        self.directory.extend(&fields);
        // Comment length, disk number, internal and external attributes.
        self.directory.extend([0; 10]);
        self.directory.extend(self.offset.to_le_bytes());
        self.directory.extend(name.as_bytes());

        self.offset = u32::try_from(header.len())
            .ok()
            .and_then(|length| self.offset.checked_add(length))
            .and_then(|offset| offset.checked_add(size))
            .ok_or_else(too_large)?;
        self.entries = self.entries.checked_add(1).ok_or("too many ZIP entries")?;
        Ok(header)
    }

    /// The records to write after the last entry.
    pub fn finish(self) -> Result<Vec<u8>, String> {
        let directory_size =
            u32::try_from(self.directory.len()).map_err(|_| "ZIP directory is too large")?;
        let mut bytes = self.directory;
        bytes.extend(b"PK\x05\x06");
        bytes.extend([0; 4]); // disk numbers
        bytes.extend(self.entries.to_le_bytes());
        bytes.extend(self.entries.to_le_bytes());
        bytes.extend(directory_size.to_le_bytes());
        bytes.extend(self.offset.to_le_bytes());
        bytes.extend(0u16.to_le_bytes()); // comment length
        Ok(bytes)
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(bytes);
    hasher.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Offsets of `needle` in `haystack`.
    fn find(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
        haystack
            .windows(needle.len())
            .enumerate()
            .filter_map(|(index, window)| (window == needle).then_some(index))
            .collect()
    }

    #[test]
    fn archive_directory_points_at_its_entries() {
        let files: [(&str, &[u8]); 2] = [("Terra/a.png", b"123456789"), ("Terra/b.exr", b"")];
        let mut zip = ZipStore::default();
        let mut archive = Vec::new();
        for (name, contents) in files {
            archive.extend(zip.entry(name, contents).unwrap());
            archive.extend(contents);
        }
        archive.extend(zip.finish().unwrap());

        let locals = find(&archive, b"PK\x03\x04");
        let directory = find(&archive, b"PK\x01\x02");
        assert_eq!((locals.len(), directory.len()), (2, 2));
        for ((name, contents), (local, central)) in
            files.into_iter().zip(locals.iter().zip(&directory))
        {
            let word = |at: usize| u32::from_le_bytes(archive[at..at + 4].try_into().unwrap());
            assert_eq!(word(central + 42) as usize, *local);
            assert_eq!(word(central + 24) as usize, contents.len());
            assert_eq!(
                &archive[local + 30..local + 30 + name.len()],
                name.as_bytes()
            );
            assert_eq!(
                &archive[local + 30 + name.len()..][..contents.len()],
                contents
            );
        }
        // The CRC-32 check value for "123456789".
        assert_eq!(archive[locals[0] + 14..][..4], 0xCBF4_3926u32.to_le_bytes());
        let end = find(&archive, b"PK\x05\x06")[0];
        assert_eq!(
            archive[end + 16..][..4],
            (directory[0] as u32).to_le_bytes()
        );
        // Set for the external check with a real ZIP tool.
        if let Some(path) = std::env::var_os("PLANET_GEN_ZIP_TEST_OUTPUT") {
            std::fs::write(path, &archive).unwrap();
        }
    }
}
