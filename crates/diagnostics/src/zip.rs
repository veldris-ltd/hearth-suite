//! A minimal ZIP writer: stored (uncompressed) entries only, no ZIP64.
//!
//! The diagnostics archive is a few small text files, so compression buys
//! nothing, and leaving the bytes uncompressed means the AC-WIN-7 test can
//! search the archive itself for secrets. Entries carry the UTF-8 name flag
//! and a fixed timestamp (1 January 1980, the DOS epoch); the real time is in
//! `manifest.json`. Format: PKWARE APPNOTE 6.3.10, sections 4.3 and 4.4.

use crate::error::{Error, Result};

const LOCAL_HEADER: u32 = 0x0403_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_CENTRAL: u32 = 0x0605_4b50;
/// "Version needed to extract": 2.0, the baseline for stored entries.
const VERSION: u16 = 20;
/// General-purpose flag bit 11: the name is UTF-8.
const UTF8_NAME: u16 = 1 << 11;
/// DOS date for 1980-01-01 (day 1, month 1, year offset 0); time 00:00:00.
const DOS_DATE: u16 = (1 << 5) | 1;

struct Entry {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}

/// Builds a stored ZIP archive in memory.
#[derive(Default)]
pub struct ZipWriter {
    out: Vec<u8>,
    entries: Vec<Entry>,
}

impl ZipWriter {
    /// A new, empty archive.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a file. `name` uses forward slashes, e.g. `logs/hearth.log`.
    ///
    /// # Errors
    /// [`Error::TooLarge`] if the entry, its name or the archive so far passes
    /// the 4 GiB or 64 KiB limits of a ZIP without ZIP64.
    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        let too_large = || Error::TooLarge(name.to_owned());
        let size = u32::try_from(data.len()).map_err(|_| too_large())?;
        let name_len = u16::try_from(name.len()).map_err(|_| too_large())?;
        let offset = u32::try_from(self.out.len()).map_err(|_| too_large())?;
        if self.entries.len() >= usize::from(u16::MAX) {
            return Err(too_large());
        }
        let crc = crc32fast::hash(data);

        let o = &mut self.out;
        put32(o, LOCAL_HEADER);
        put16(o, VERSION);
        put16(o, UTF8_NAME);
        put16(o, 0); // method: stored
        put16(o, 0); // time
        put16(o, DOS_DATE);
        put32(o, crc);
        put32(o, size); // compressed size
        put32(o, size); // uncompressed size
        put16(o, name_len);
        put16(o, 0); // extra field length
        o.extend_from_slice(name.as_bytes());
        o.extend_from_slice(data);

        self.entries.push(Entry {
            name: name.to_owned(),
            crc,
            size,
            offset,
        });
        Ok(())
    }

    /// Write the central directory and return the archive bytes.
    ///
    /// # Errors
    /// [`Error::TooLarge`] if the archive passes 4 GiB.
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let too_large = || Error::TooLarge("central directory".to_owned());
        let start = u32::try_from(self.out.len()).map_err(|_| too_large())?;
        let count = u16::try_from(self.entries.len()).map_err(|_| too_large())?;
        for e in &self.entries {
            let o = &mut self.out;
            put32(o, CENTRAL_HEADER);
            put16(o, VERSION); // version made by
            put16(o, VERSION); // version needed
            put16(o, UTF8_NAME);
            put16(o, 0); // method: stored
            put16(o, 0); // time
            put16(o, DOS_DATE);
            put32(o, e.crc);
            put32(o, e.size);
            put32(o, e.size);
            // The name length was checked in `add`.
            put16(o, u16::try_from(e.name.len()).unwrap_or(u16::MAX));
            put16(o, 0); // extra
            put16(o, 0); // comment
            put16(o, 0); // disk number
            put16(o, 0); // internal attributes
            put32(o, 0); // external attributes
            put32(o, e.offset);
            o.extend_from_slice(e.name.as_bytes());
        }
        let end = u32::try_from(self.out.len()).map_err(|_| too_large())?;
        let o = &mut self.out;
        put32(o, END_OF_CENTRAL);
        put16(o, 0); // this disk
        put16(o, 0); // disk with the central directory
        put16(o, count);
        put16(o, count);
        put32(o, end - start); // central directory size
        put32(o, start); // central directory offset
        put16(o, 0); // comment length
        Ok(self.out)
    }
}

fn put16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

#[cfg(test)]
pub(crate) mod read {
    //! A reader for the writer's own output, used by the tests to check the
    //! structure independently of how it was written.

    fn u16_at(b: &[u8], at: usize) -> usize {
        usize::from(u16::from_le_bytes([b[at], b[at + 1]]))
    }

    fn u32_at(b: &[u8], at: usize) -> usize {
        usize::try_from(u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])).unwrap()
    }

    /// Every entry as (name, data), from the central directory, with each
    /// CRC-32 and local header checked.
    pub(crate) fn entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
        let eocd = zip.len() - 22;
        assert_eq!(u32_at(zip, eocd), 0x0605_4b50, "end of central directory");
        let count = u16_at(zip, eocd + 10);
        let mut at = u32_at(zip, eocd + 16);
        let mut out = Vec::new();
        for _ in 0..count {
            assert_eq!(u32_at(zip, at), 0x0201_4b50, "central header");
            let crc = u32_at(zip, at + 16);
            let size = u32_at(zip, at + 24);
            let name_len = u16_at(zip, at + 28);
            let local = u32_at(zip, at + 42);
            let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
            assert_eq!(u32_at(zip, local), 0x0403_4b50, "local header for {name}");
            assert_eq!(u16_at(zip, local + 8), 0, "{name} is stored");
            let data_at = local + 30 + u16_at(zip, local + 26) + u16_at(zip, local + 28);
            let data = zip[data_at..data_at + size].to_vec();
            assert_eq!(
                usize::try_from(crc32fast::hash(&data)).unwrap(),
                crc,
                "crc for {name}"
            );
            out.push((name, data));
            at += 46 + name_len + u16_at(zip, at + 30) + u16_at(zip, at + 32);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_entries_with_crc() {
        let mut zip = ZipWriter::new();
        zip.add("README.txt", b"hello").unwrap();
        zip.add("logs/hearth.log", "line \u{e9}\n".as_bytes())
            .unwrap();
        zip.add("empty", b"").unwrap();
        let bytes = zip.finish().unwrap();
        let entries = read::entries(&bytes);
        let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["README.txt", "logs/hearth.log", "empty"]);
        assert_eq!(entries[1].1, "line \u{e9}\n".as_bytes());
        assert_eq!(entries[2].1, b"");
    }

    #[test]
    fn empty_archive_is_just_the_end_record() {
        let bytes = ZipWriter::new().finish().unwrap();
        assert_eq!(bytes.len(), 22);
        assert_eq!(read::entries(&bytes).len(), 0);
    }
}
