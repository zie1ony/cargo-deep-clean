//! macOS fast path for listing a directory together with file attributes.
//!
//! `getattrlistbulk(2)` hands back names, sizes and link counts for a whole
//! batch of entries per syscall, where the portable route costs one `lstat`
//! per file. On a workspace with a million build artifacts that is the
//! difference between a scan you wait for and one you barely notice.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use super::Entry;

/// Not exported by the `libc` crate.
const ATTR_CMN_ERROR: libc::attrgroup_t = 0x2000_0000;
/// `enum vtype` values reported for `ATTR_CMN_OBJTYPE`.
const VREG: u32 = 1;
const VDIR: u32 = 2;

pub const BUFFER_SIZE: usize = 128 * 1024;

/// Appends the entries of `dir` to `entries`. On error the caller should
/// discard `entries` and fall back to the portable listing.
pub fn list(dir: &Path, buffer: &mut [u8], entries: &mut Vec<Entry>) -> io::Result<()> {
    let handle = File::open(dir)?;
    let mut request = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | ATTR_CMN_ERROR
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_DEVID
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_FILEID,
        volattr: 0,
        dirattr: 0,
        fileattr: libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_DATALENGTH,
        forkattr: 0,
    };

    loop {
        // SAFETY: `request` and `buffer` outlive the call, and the kernel
        // writes at most `buffer.len()` bytes into `buffer`.
        let count = unsafe {
            libc::getattrlistbulk(
                handle.as_raw_fd(),
                (&raw mut request).cast(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                0,
            )
        };
        match count {
            0 => return Ok(()),
            count if count < 0 => return Err(io::Error::last_os_error()),
            _ => {}
        }

        let mut records = &buffer[..];
        for _ in 0..count {
            let malformed =
                || io::Error::new(io::ErrorKind::InvalidData, "malformed attribute record");
            let length = Reader::new(records, 0).u32().ok_or_else(malformed)? as usize;
            if length < 4 || length > records.len() {
                return Err(malformed());
            }
            let (record, rest) = records.split_at(length);
            entries.extend(parse(record).ok_or_else(malformed)?);
            records = rest;
        }
    }
}

/// Decodes one record. The outer `None` means the record could not be
/// understood; `Some(None)` is a valid entry that sizing does not care about.
fn parse(record: &[u8]) -> Option<Option<Entry>> {
    // Layout: length, the set of attributes actually returned, then those
    // attributes in a fixed order, each a multiple of four bytes.
    let mut reader = Reader::new(record, 4);
    let common = reader.u32()?;
    let (_volume, _directory) = (reader.u32()?, reader.u32()?);
    let file = reader.u32()?;
    let _fork = reader.u32()?;

    if common & ATTR_CMN_ERROR != 0 && reader.u32()? != 0 {
        return Some(None); // the kernel could not read this entry; skip it
    }

    let mut name = None;
    if common & libc::ATTR_CMN_NAME != 0 {
        // An offset (relative to this field) and length of a NUL-terminated string.
        let field = reader.at;
        let offset = reader.i32()?;
        let length = reader.u32()? as usize;
        let start = usize::try_from(field as i64 + i64::from(offset)).ok()?;
        let bytes = record.get(start..start.checked_add(length)?)?;
        name = Some(bytes.split(|byte| *byte == 0).next().unwrap_or_default());
    }
    let device = if common & libc::ATTR_CMN_DEVID != 0 {
        reader.i32()?
    } else {
        0
    };
    let kind = if common & libc::ATTR_CMN_OBJTYPE != 0 {
        reader.u32()?
    } else {
        0
    };
    let modified = if common & libc::ATTR_CMN_MODTIME != 0 {
        let (seconds, nanos) = (reader.i64()?, reader.i64()?);
        u64::try_from(seconds)
            .ok()
            .map(|seconds| UNIX_EPOCH + Duration::new(seconds, nanos as u32))
    } else {
        None
    };
    let inode = if common & libc::ATTR_CMN_FILEID != 0 {
        reader.u64()?
    } else {
        0
    };
    let links = if file & libc::ATTR_FILE_LINKCOUNT != 0 {
        reader.u32()?
    } else {
        1
    };
    let size = if file & libc::ATTR_FILE_DATALENGTH != 0 {
        reader.i64()?
    } else {
        0
    };

    Some(match kind {
        VDIR => Some(Entry::Dir(OsString::from_vec(name?.to_vec()))),
        VREG => Some(Entry::File {
            size: size.max(0) as u64,
            modified,
            link: (links > 1).then_some((device as u64, inode)),
        }),
        _ => None,
    })
}

/// Reads native-endian integers out of a byte slice, bounds-checked.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], at: usize) -> Self {
        Self { data, at }
    }

    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let bytes = self.data.get(self.at..self.at.checked_add(N)?)?;
        self.at += N;
        bytes.try_into().ok()
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_ne_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.take().map(i32::from_ne_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_ne_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.take().map(i64::from_ne_bytes)
    }
}
