pub fn be32(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o.checked_add(4)?)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

pub struct BoxRef {
    pub typ: [u8; 4],
    pub start: usize,
    pub body: usize,
    pub end: usize,
}

impl BoxRef {
    pub fn is(&self, t: &str) -> bool {
        self.typ.as_slice() == t.as_bytes()
    }
}

fn box_size(b: &[u8], off: usize, end: usize) -> Option<(usize, usize)> {
    let mut size = be32(b, off)? as usize;
    let mut hdr = 8;
    if size == 1 {
        let high = be32(b, off.checked_add(8)?)? as u64;
        let low = be32(b, off.checked_add(12)?)? as u64;
        size = usize::try_from((high << 32) | low).ok()?;
        hdr = 16;
    } else if size == 0 {
        size = end.checked_sub(off)?;
    }
    (size >= hdr && off.checked_add(size)? <= end).then_some((size, hdr))
}

pub fn boxes(b: &[u8], start: usize, end: usize) -> Vec<BoxRef> {
    let end = end.min(b.len());
    let mut out = Vec::new();
    let mut off = start;
    while off + 8 <= end {
        let Some((size, hdr)) = box_size(b, off, end) else {
            break;
        };
        let typ: [u8; 4] = b[off + 4..off + 8].try_into().unwrap();
        out.push(BoxRef {
            typ,
            start: off,
            body: off + hdr,
            end: off + size,
        });
        off += size;
    }
    out
}

/// Reads the PlayReady PSSH box from the beginning of a cached fMP4 file
/// without requiring a network playlist/init segment.
pub fn playready_pssh_file(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 8];
    file.read_exact(&mut head).ok()?;
    if !matches!(&head[4..8], b"ftyp" | b"styp") {
        return None;
    }
    let mut prefix = head.to_vec();
    // Stop at the complete movie header, not several MiB into audio samples.
    const LIMIT: usize = 4 * 1024 * 1024;
    let mut offset = 0;
    for _ in 0..128 {
        if offset != 0 {
            if offset + 8 > LIMIT {
                return None;
            }
            file.read_exact(&mut head).ok()?;
            prefix.extend_from_slice(&head);
        }
        if be32(&head, 0)? == 1 {
            let mut large = [0; 8];
            file.read_exact(&mut large).ok()?;
            prefix.extend_from_slice(&large);
        }
        let (size, _) = box_size(&prefix, offset, LIMIT)?;
        let end = offset + size;
        let start = prefix.len();
        prefix.resize(end, 0);
        file.read_exact(&mut prefix[start..]).ok()?;
        if &head[4..8] == b"moov" {
            break;
        }
        offset = end;
    }
    playready_pssh(&prefix)
}

/// Find the first PlayReady PSSH box in an init segment.
pub fn playready_pssh(init: &[u8]) -> Option<Vec<u8>> {
    const PLAYREADY: [u8; 16] = [
        0x9a, 0x04, 0xf0, 0x79, 0x98, 0x40, 0x42, 0x86, 0xab, 0x92, 0xe6, 0x5b, 0xe0, 0x88, 0x5f,
        0x95,
    ];
    let moov = boxes(init, 0, init.len())
        .into_iter()
        .find(|b| b.is("moov"))?;
    for x in boxes(init, moov.body, moov.end) {
        if x.is("pssh") && x.end >= x.body + 20 && init[x.body + 4..x.body + 20] == PLAYREADY {
            return Some(init[x.start..x.end].to_vec());
        }
    }
    None
}

// Media Foundation can signal EOS at the start of the final fragment of a
// locally concatenated AAC fMP4. Leave read-ahead space in an ISO BMFF free
// box. No sample data, timing, protection metadata or existing offsets change.
const READ_AHEAD: u32 = 256 * 1024;

pub fn ensure_read_ahead(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)?;
    let len = file.metadata()?.len();
    let mut header = *b"\0\0\0\0free";
    header[..4].copy_from_slice(&READ_AHEAD.to_be_bytes());
    if len >= u64::from(READ_AHEAD) {
        file.seek(SeekFrom::End(-i64::from(READ_AHEAD)))?;
        let mut existing = [0; 8];
        file.read_exact(&mut existing)?;
        if existing == header {
            return Ok(());
        }
    }
    file.seek(SeekFrom::End(0))?;
    // Extend first: even if interrupted, zero-filled trailing space is safe.
    file.set_len(len + u64::from(READ_AHEAD))?;
    if let Err(e) = file.write_all(&header) {
        let _ = file.set_len(len);
        return Err(e);
    }
    Ok(())
}

#[test]
fn read_ahead_is_idempotent_and_preserves_original_bytes() {
    let path = std::env::temp_dir().join(format!("sc-read-ahead-{}.mp4", std::process::id()));
    let data = b"\0\0\0\x0cmdatdata";
    std::fs::write(&path, data).unwrap();
    ensure_read_ahead(&path).unwrap();
    ensure_read_ahead(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(bytes.starts_with(data));
    let entries = boxes(&bytes, 0, bytes.len());
    assert_eq!(entries.len(), 2);
    assert!(entries[1].is("free"));
    assert_eq!(entries[1].end, data.len() + READ_AHEAD as usize);
    assert_eq!(entries[1].end, bytes.len());
}
