//! Large parts inflated (or written) lately, kept with their compressed
//! bytes so the same entry is not inflated again: an editor writes its
//! package on every edit and opens what it wrote for the next one, which
//! inflated every large part again each time.
//!
//! An entry is taken from here only when its compressed bytes are exactly
//! those kept and decoding metadata matches. Encrypted entries are never
//! cached. A name, checksum, or compressed byte sequence alone is insufficient.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// Entries this small are inflated as before: comparing them would cost
/// about what inflating does.
pub(crate) const MIN_COMPRESSED: u64 = 16 * 1024;
/// What the kept parts may add up to, compressed and inflated.
const BUDGET: usize = 64 * 1024 * 1024;

/// Metadata that controls decoding and integrity checks. Equal raw bytes can
/// decode differently under different methods; a hit must not hide a bad CRC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    compression: zip::CompressionMethod,
    flags: u16,
    crc32: u32,
    size: u64,
    pub(crate) compressed_size: u64,
}

impl Identity {
    pub(crate) fn from_entry<R: std::io::Read + ?Sized>(
        entry: &zip::read::ZipFile<'_, R>,
    ) -> Option<Self> {
        if entry.encrypted() {
            return None;
        }
        Some(Self {
            compression: entry.compression(),
            flags: entry.flags().as_u16(),
            crc32: entry.crc32(),
            size: entry.size(),
            compressed_size: entry.compressed_size(),
        })
    }
}

struct Kept {
    name: String,
    identity: Identity,
    compressed: Rc<[u8]>,
    contents: Rc<[u8]>,
}

thread_local! {
    static KEPT: RefCell<VecDeque<Kept>> = const { RefCell::new(VecDeque::new()) };
}

/// The inflated contents of `name` whose compressed bytes are `compressed`,
/// when kept.
pub(crate) fn recall(name: &str, identity: Identity, compressed: &[u8]) -> Option<Rc<[u8]>> {
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let at = kept.iter().position(|part| {
            part.name == name && part.identity == identity && *part.compressed == *compressed
        })?;
        // Most recently used first.
        let part = kept.remove(at)?;
        let contents = part.contents.clone();
        kept.push_front(part);
        Some(contents)
    })
}

/// Keeps `contents` as what `compressed` inflates to, for `name`.
pub(crate) fn keep(name: &str, identity: Identity, compressed: Vec<u8>, contents: &[u8]) {
    // A bounded raw read must not turn a prefix into a complete cache key.
    if compressed.len() as u64 != identity.compressed_size || contents.len() as u64 != identity.size
    {
        return;
    }
    let size = compressed.len() + contents.len();
    if size > BUDGET / 4 {
        return;
    }
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        kept.retain(|part| {
            !(part.name == name && part.identity == identity && *part.compressed == *compressed)
        });
        kept.push_front(Kept {
            name: name.to_string(),
            identity,
            compressed: compressed.into(),
            contents: contents.into(),
        });
        let mut total = 0;
        kept.retain(|part| {
            total += part.compressed.len() + part.contents.len();
            total <= BUDGET
        });
    });
}

/// Keeps the large parts among `parts` as what the entries of `package`, just
/// deflated from them, inflate to: the next open of these bytes is an
/// editor's, and would inflate them again.
pub(crate) fn keep_written<'a>(package: &[u8], parts: impl Iterator<Item = (&'a str, &'a [u8])>) {
    let Ok(mut written) = zip::ZipArchive::new(std::io::Cursor::new(package)) else {
        return;
    };
    for (name, contents) in parts {
        // A part this small never deflates to more than is worth keeping.
        if (contents.len() as u64) < MIN_COMPRESSED {
            continue;
        }
        let Some(index) = written.index_for_name(name) else {
            continue;
        };
        let Ok(raw) = written.by_index_raw(index) else {
            continue;
        };
        let Some(identity) = Identity::from_entry(&raw) else {
            continue;
        };
        if identity.compressed_size < MIN_COMPRESSED {
            continue;
        }
        let mut compressed = Vec::new();
        if std::io::Read::read_to_end(&mut { raw }, &mut compressed).is_ok() {
            keep(name, identity, compressed, contents);
        }
    }
}

/// The contents of the entry at `index` within the budgets: from what is
/// kept, or inflated and then kept.
pub(crate) fn part(
    archive: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: usize,
    limits: crate::PackageLoadLimits,
    total: &mut u64,
) -> crate::Result<Vec<u8>> {
    let mut compressed = None;
    {
        let raw = archive.by_index_raw(index)?;
        if let Some(identity) = Identity::from_entry(&raw).filter(|identity| {
            identity.compressed_size >= MIN_COMPRESSED
                && identity.compressed_size <= limits.max_part_bytes
        }) {
            let name = raw.name()?.into_owned();
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(
                &mut std::io::Read::take(raw, identity.compressed_size),
                &mut bytes,
            )?;
            if let Some(contents) = recall(&name, identity, &bytes) {
                crate::package_limits::account(contents.len() as u64, limits, total)?;
                return Ok(contents.to_vec());
            }
            compressed = Some((name, identity, bytes));
        }
    }
    let entry = archive.by_index(index)?;
    // Not `Vec::with_capacity(entry.size())`: that size comes from the
    // archive and would let it pick our allocation.
    let contents = crate::package_limits::read_part(entry, limits, total)?;
    if let Some((name, identity, compressed)) = compressed {
        keep(&name, identity, compressed, &contents);
    }
    Ok(contents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_compressed_bytes_bring_the_contents_back() {
        let identity = Identity {
            compression: zip::CompressionMethod::Deflated,
            flags: 0,
            crc32: 0,
            size: 8,
            compressed_size: 3,
        };
        keep("xl/a.xml", identity, vec![1, 2, 3], b"inflated");
        assert_eq!(
            recall("xl/a.xml", identity, &[1, 2, 3]).as_deref(),
            Some(&b"inflated"[..])
        );
        assert!(recall("xl/a.xml", identity, &[1, 2, 4]).is_none());
        assert!(recall("xl/b.xml", identity, &[1, 2, 3]).is_none());
    }

    #[test]
    fn incomplete_raw_or_decoded_reads_are_not_kept() {
        let identity = Identity {
            compression: zip::CompressionMethod::Deflated,
            flags: 0,
            crc32: 0,
            size: 8,
            compressed_size: 3,
        };
        keep("xl/partial-raw.xml", identity, vec![1, 2], b"inflated");
        assert!(recall("xl/partial-raw.xml", identity, &[1, 2]).is_none());
        keep(
            "xl/partial-decoded.xml",
            identity,
            vec![1, 2, 3],
            b"inflate",
        );
        assert!(recall("xl/partial-decoded.xml", identity, &[1, 2, 3]).is_none());
    }
}
