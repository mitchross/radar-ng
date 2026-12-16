//! Compact binary Radar Tile Bundle (`RTB1`) format for RFC #389 Phase 3.
//!
//! Layout (all integers little-endian):
//! - Header (12 bytes): `magic = b"RTB1"`, `version = 1u32`, `count = N: u32`.
//! - Index (`N * 20` bytes, sorted ascending by `(z, x, y)`):
//!   `(z: u32, x: u32, y: u32, offset: u32, length: u32)`.
//! - Body: concatenated raw PNG bytes.
//!
//! One S3 `PUT` publishes an entire pyramid (instead of ~630 individual PNG PUTs), one S3 `GET`
//! loads it into `radar-api`'s byte-weighted `moka` cache, and individual tile lookups are O(log N)
//! binary search with zero-copy `Bytes::slice`.

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::Path;

use anyhow::{Result, bail, ensure};
use bytes::Bytes;
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

/// 4-byte magic identifying a Radar Tile Bundle v1.
pub const MAGIC: &[u8; 4] = b"RTB1";
/// Supported bundle format version.
pub const VERSION: u32 = 1;
/// Header size in bytes (`magic + version + count`).
pub const HEADER_LEN: usize = 12;
/// Index entry size in bytes (`z, x, y, offset, length`).
pub const ENTRY_LEN: usize = 20;

/// Validated, zero-copy tile bundle backed by [`Bytes`].
#[derive(Debug, Clone)]
pub struct TileBundle {
    bytes: Bytes,
    count: usize,
}

impl TileBundle {
    /// Encode `(z, x, y, png_bytes)` entries into an `RTB1` byte buffer.
    ///
    /// Entries are sorted by `(z, x, y)` before writing so [`Self::get`] can binary-search.
    /// Duplicate coordinates keep the last entry in input order.
    pub fn encode(tiles: &[(u32, u32, u32, Vec<u8>)]) -> Result<Vec<u8>> {
        let mut sorted: Vec<(u32, u32, u32, &[u8])> = tiles
            .iter()
            .map(|(z, x, y, b)| (*z, *x, *y, b.as_slice()))
            .collect();
        sorted.sort_by_key(|(z, x, y, _)| (*z, *x, *y));
        // Deduplicate by coordinate (keep last).
        let mut deduped: Vec<(u32, u32, u32, &[u8])> = Vec::with_capacity(sorted.len());
        for item in sorted {
            if let Some(last) = deduped.last_mut()
                && (last.0, last.1, last.2) == (item.0, item.1, item.2)
            {
                *last = item;
            } else {
                deduped.push(item);
            }
        }

        let count = u32::try_from(deduped.len()).map_err(|_| anyhow::anyhow!("too many tiles"))?;
        let index_bytes = deduped
            .len()
            .checked_mul(ENTRY_LEN)
            .ok_or_else(|| anyhow::anyhow!("tile index size overflow"))?;
        let body_start = HEADER_LEN
            .checked_add(index_bytes)
            .ok_or_else(|| anyhow::anyhow!("tile bundle header overflow"))?;
        let total_body: usize = deduped.iter().map(|(_, _, _, b)| b.len()).sum();
        let total_size = body_start
            .checked_add(total_body)
            .ok_or_else(|| anyhow::anyhow!("tile bundle size overflow"))?;
        ensure!(
            u32::try_from(total_size).is_ok(),
            "tile bundle exceeds 4 GiB limit ({total_size} bytes)"
        );

        let mut out = Vec::with_capacity(total_size);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());

        let mut cursor = body_start as u32;
        for &(z, x, y, png) in &deduped {
            let len = png.len() as u32;
            out.extend_from_slice(&z.to_le_bytes());
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
            out.extend_from_slice(&cursor.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            cursor += len;
        }
        for (_, _, _, png) in &deduped {
            out.extend_from_slice(png);
        }
        Ok(out)
    }

    /// Walk `<dir>/<z>/<x>/<y>.png` and encode all PNG tiles into an `RTB1` buffer.
    pub fn from_dir(dir: &Path) -> Result<Vec<u8>> {
        let mut tiles: Vec<(u32, u32, u32, Vec<u8>)> = Vec::new();
        for (z, z_dir) in numeric_children(dir, "")? {
            for (x, x_dir) in numeric_children(&z_dir, "")? {
                for (y, y_path) in numeric_children(&x_dir, ".png")? {
                    let png = fs::read(&y_path)?;
                    tiles.push((z, x, y, png));
                }
            }
        }
        Self::encode(&tiles)
    }

    /// Unpack every tile in this bundle into `<dir>/<z>/<x>/<y>.png`.
    pub fn unpack_to_dir(&self, dir: &Path) -> io::Result<()> {
        for idx in 0..self.count {
            let (z, x, y, off, len) = self.entry_at(idx);
            let tile_dir = dir.join(z.to_string()).join(x.to_string());
            fs::create_dir_all(&tile_dir)?;
            fs::write(
                tile_dir.join(format!("{y}.png")),
                &self.bytes[off..off + len],
            )?;
        }
        Ok(())
    }

    /// Validate and wrap an owned `Vec<u8>` without copying tile payloads.
    pub fn parse_vec(bytes: Vec<u8>) -> Result<Self> {
        Self::parse(Bytes::from(bytes))
    }

    /// Validate and wrap `bytes` without copying tile payloads.
    pub fn parse(bytes: Bytes) -> Result<Self> {
        ensure!(bytes.len() >= HEADER_LEN, "tile bundle truncated header");
        if &bytes[0..4] != MAGIC {
            bail!("invalid tile bundle magic");
        }
        let version = read_u32(&bytes, 4);
        ensure!(
            version == VERSION,
            "unsupported tile bundle version {version}"
        );
        let count = read_u32(&bytes, 8) as usize;
        let index_end = HEADER_LEN
            .checked_add(
                count
                    .checked_mul(ENTRY_LEN)
                    .ok_or_else(|| anyhow::anyhow!("tile bundle index overflow"))?,
            )
            .ok_or_else(|| anyhow::anyhow!("tile bundle index end overflow"))?;
        ensure!(
            bytes.len() >= index_end,
            "tile bundle truncated index (len={}, need>={index_end})",
            bytes.len()
        );
        let mut prev: Option<(u32, u32, u32)> = None;
        for idx in 0..count {
            let base = HEADER_LEN + idx * ENTRY_LEN;
            let coord = (
                read_u32(&bytes, base),
                read_u32(&bytes, base + 4),
                read_u32(&bytes, base + 8),
            );
            if let Some(p) = prev {
                ensure!(coord > p, "tile bundle index is not strictly sorted");
            }
            prev = Some(coord);
            let off = read_u32(&bytes, base + 12) as usize;
            let len = read_u32(&bytes, base + 16) as usize;
            let end = off
                .checked_add(len)
                .ok_or_else(|| anyhow::anyhow!("tile bundle slice overflow"))?;
            ensure!(
                off >= index_end && end <= bytes.len(),
                "tile bundle entry {idx} out of bounds ({off}..{end}, total={})",
                bytes.len()
            );
        }
        Ok(Self { bytes, count })
    }

    /// Number of tiles in this bundle.
    #[must_use]
    pub fn tile_count(&self) -> usize {
        self.count
    }

    /// Total encoded byte size (used as `moka` cache weight).
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// Look up `(z, x, y)` in O(log N) time, returning a zero-copy [`Bytes`] slice.
    #[must_use]
    pub fn get(&self, z: u32, x: u32, y: u32) -> Option<Bytes> {
        let idx = self.find_index(z, x, y)?;
        let (_, _, _, off, len) = self.entry_at(idx);
        Some(self.bytes.slice(off..off + len))
    }

    /// True if `(z, x, y)` is present in this bundle.
    #[must_use]
    pub fn contains(&self, z: u32, x: u32, y: u32) -> bool {
        self.find_index(z, x, y).is_some()
    }

    fn find_index(&self, z: u32, x: u32, y: u32) -> Option<usize> {
        let target = (z, x, y);
        let mut lo = 0usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let base = HEADER_LEN + mid * ENTRY_LEN;
            let coord = (
                read_u32(&self.bytes, base),
                read_u32(&self.bytes, base + 4),
                read_u32(&self.bytes, base + 8),
            );
            match coord.cmp(&target) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }

    fn entry_at(&self, idx: usize) -> (u32, u32, u32, usize, usize) {
        let base = HEADER_LEN + idx * ENTRY_LEN;
        (
            read_u32(&self.bytes, base),
            read_u32(&self.bytes, base + 4),
            read_u32(&self.bytes, base + 8),
            read_u32(&self.bytes, base + 12) as usize,
            read_u32(&self.bytes, base + 16) as usize,
        )
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// 4-byte magic identifying a Radar Tile Slot Bundle v1 (`RTS1`).
pub const SLOT_MAGIC: &[u8; 4] = b"RTS1";
/// Supported slot bundle version.
pub const SLOT_VERSION: u32 = 1;
/// Header size in bytes (`magic + version + tile_size + count`).
pub const SLOT_HEADER_LEN: usize = 16;
/// Index entry size in bytes (`z, x, y, offset, length`).
pub const SLOT_ENTRY_LEN: usize = 20;

const PACKED_COLS: usize = 2;
const SLOTS_PER_BLOCK: usize = 3;

/// Packed RGB8 atlas `(width, height)` in pixels for `n_slots` slots and `tile` block size.
#[must_use]
pub fn packed_atlas_dims(n_slots: usize, tile: usize) -> (usize, usize) {
    let blocks = n_slots.div_ceil(SLOTS_PER_BLOCK).max(1);
    (tile * PACKED_COLS, tile * blocks.div_ceil(PACKED_COLS))
}

/// Atlas block coordinates `(x0, y0, channel)` for zero-based `slot`.
#[must_use]
pub fn packed_slot_position(slot: usize, tile: usize) -> (usize, usize, usize) {
    let block = slot / SLOTS_PER_BLOCK;
    (
        (block % PACKED_COLS) * tile,
        (block / PACKED_COLS) * tile,
        slot % SLOTS_PER_BLOCK,
    )
}

/// Write a `tile x tile` single-channel plane into one channel `(x0, y0, channel)` of an RGB8 atlas.
pub fn write_packed_plane(
    atlas: &mut [u8],
    width: usize,
    x0: usize,
    y0: usize,
    channel: usize,
    tile: usize,
    plane: &[u8],
) {
    for (py, row) in plane.chunks_exact(tile).enumerate() {
        let start = ((y0 + py) * width + x0) * 3;
        let dst = &mut atlas[start..start + tile * 3];
        for (texel, &q) in dst.as_chunks_mut::<3>().0.iter_mut().zip(row) {
            texel[channel] = q;
        }
    }
}

/// Append-only single-slot bundle (`RTS1`) storing zlib-compressed `tile_size x tile_size`
/// single-channel `u8` planes sorted by `(z, x, y)`.
#[derive(Debug, Clone)]
pub struct SlotBundle {
    bytes: Bytes,
    tile_size: u32,
    count: usize,
}

impl SlotBundle {
    /// Encode `(z, x, y, plane_bytes)` single-channel planes into an `RTS1` buffer.
    ///
    /// Entries are sorted by `(z, x, y)`; duplicate coordinates keep the last entry.
    pub fn encode(tile_size: u32, tiles: &[(u32, u32, u32, &[u8])]) -> Result<Vec<u8>> {
        ensure!(tile_size > 0, "slot bundle tile_size must be positive");
        let plane_len = (tile_size as usize)
            .checked_mul(tile_size as usize)
            .ok_or_else(|| anyhow::anyhow!("slot bundle plane size overflow"))?;
        let mut sorted: Vec<(u32, u32, u32, &[u8])> = tiles.to_vec();
        sorted.sort_by_key(|(z, x, y, _)| (*z, *x, *y));
        let mut deduped: Vec<(u32, u32, u32, &[u8])> = Vec::with_capacity(sorted.len());
        for item in sorted {
            ensure!(
                item.3.len() == plane_len,
                "slot bundle tile plane length {} != {plane_len}",
                item.3.len()
            );
            if let Some(last) = deduped.last_mut()
                && (last.0, last.1, last.2) == (item.0, item.1, item.2)
            {
                *last = item;
            } else {
                deduped.push(item);
            }
        }

        let count = u32::try_from(deduped.len()).map_err(|_| anyhow::anyhow!("too many tiles"))?;
        let index_bytes = deduped
            .len()
            .checked_mul(SLOT_ENTRY_LEN)
            .ok_or_else(|| anyhow::anyhow!("slot bundle index overflow"))?;
        let body_start = SLOT_HEADER_LEN
            .checked_add(index_bytes)
            .ok_or_else(|| anyhow::anyhow!("slot bundle header overflow"))?;

        let mut spans: Vec<(u32, u32, u32, usize, usize)> = Vec::with_capacity(deduped.len());
        let mut body: Vec<u8> = Vec::new();
        for &(z, x, y, plane) in &deduped {
            let start = body.len();
            let mut enc = ZlibEncoder::new(&mut body, Compression::fast());
            enc.write_all(plane)?;
            enc.finish()?;
            spans.push((z, x, y, start, body.len() - start));
        }

        let total_size = body_start
            .checked_add(body.len())
            .ok_or_else(|| anyhow::anyhow!("slot bundle size overflow"))?;
        ensure!(
            u32::try_from(total_size).is_ok(),
            "slot bundle exceeds 4 GiB limit ({total_size} bytes)"
        );

        let mut out = Vec::with_capacity(total_size);
        out.extend_from_slice(SLOT_MAGIC);
        out.extend_from_slice(&SLOT_VERSION.to_le_bytes());
        out.extend_from_slice(&tile_size.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        for (z, x, y, start, len) in spans {
            let off = (body_start + start) as u32;
            let len_u32 = len as u32;
            out.extend_from_slice(&z.to_le_bytes());
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&y.to_le_bytes());
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(&len_u32.to_le_bytes());
        }
        out.extend_from_slice(&body);
        Ok(out)
    }

    /// Validate and wrap an owned `Vec<u8>` without copying compressed payloads.
    pub fn parse_vec(bytes: Vec<u8>) -> Result<Self> {
        Self::parse(Bytes::from(bytes))
    }

    /// Validate and wrap `bytes` without copying compressed payloads.
    pub fn parse(bytes: Bytes) -> Result<Self> {
        ensure!(
            bytes.len() >= SLOT_HEADER_LEN,
            "slot bundle truncated header"
        );
        if &bytes[0..4] != SLOT_MAGIC {
            bail!("invalid slot bundle magic");
        }
        let version = read_u32(&bytes, 4);
        ensure!(
            version == SLOT_VERSION,
            "unsupported slot bundle version {version}"
        );
        let tile_size = read_u32(&bytes, 8);
        ensure!(tile_size > 0, "slot bundle tile_size must be positive");
        let count = read_u32(&bytes, 12) as usize;
        let index_end = SLOT_HEADER_LEN
            .checked_add(
                count
                    .checked_mul(SLOT_ENTRY_LEN)
                    .ok_or_else(|| anyhow::anyhow!("slot bundle index overflow"))?,
            )
            .ok_or_else(|| anyhow::anyhow!("slot bundle index end overflow"))?;
        ensure!(
            bytes.len() >= index_end,
            "slot bundle truncated index (len={}, need>={index_end})",
            bytes.len()
        );
        let mut prev: Option<(u32, u32, u32)> = None;
        for idx in 0..count {
            let base = SLOT_HEADER_LEN + idx * SLOT_ENTRY_LEN;
            let coord = (
                read_u32(&bytes, base),
                read_u32(&bytes, base + 4),
                read_u32(&bytes, base + 8),
            );
            if let Some(p) = prev {
                ensure!(coord > p, "slot bundle index is not strictly sorted");
            }
            prev = Some(coord);
            let off = read_u32(&bytes, base + 12) as usize;
            let len = read_u32(&bytes, base + 16) as usize;
            let end = off
                .checked_add(len)
                .ok_or_else(|| anyhow::anyhow!("slot bundle slice overflow"))?;
            ensure!(
                off >= index_end && end <= bytes.len(),
                "slot bundle entry {idx} out of bounds ({off}..{end}, total={})",
                bytes.len()
            );
        }
        Ok(Self {
            bytes,
            tile_size,
            count,
        })
    }

    #[must_use]
    pub fn tile_size(&self) -> u32 {
        self.tile_size
    }

    #[must_use]
    pub fn tile_count(&self) -> usize {
        self.count
    }

    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    #[must_use]
    pub fn contains(&self, z: u32, x: u32, y: u32) -> bool {
        self.find_index(z, x, y).is_some()
    }

    /// Look up `(z, x, y)` in O(log N) and decompress its `tile_size * tile_size` plane.
    pub fn get_plane(&self, z: u32, x: u32, y: u32) -> Result<Option<Vec<u8>>> {
        let Some(idx) = self.find_index(z, x, y) else {
            return Ok(None);
        };
        let base = SLOT_HEADER_LEN + idx * SLOT_ENTRY_LEN;
        let off = read_u32(&self.bytes, base + 12) as usize;
        let len = read_u32(&self.bytes, base + 16) as usize;
        let expected = (self.tile_size as usize) * (self.tile_size as usize);
        let mut out = Vec::with_capacity(expected);
        ZlibDecoder::new(&self.bytes[off..off + len]).read_to_end(&mut out)?;
        ensure!(
            out.len() == expected,
            "slot bundle plane length {} != {expected}",
            out.len()
        );
        Ok(Some(out))
    }

    fn find_index(&self, z: u32, x: u32, y: u32) -> Option<usize> {
        let target = (z, x, y);
        let mut lo = 0usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let base = SLOT_HEADER_LEN + mid * SLOT_ENTRY_LEN;
            let coord = (
                read_u32(&self.bytes, base),
                read_u32(&self.bytes, base + 4),
                read_u32(&self.bytes, base + 8),
            );
            match coord.cmp(&target) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }
}

fn numeric_children(dir: &Path, suffix: &str) -> io::Result<Vec<(u32, std::path::PathBuf)>> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(stem) = name.strip_suffix(suffix) else {
            continue;
        };
        if !stem.is_empty()
            && stem.bytes().all(|b| b.is_ascii_digit())
            && let Ok(n) = stem.parse()
        {
            out.push((n, path));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_parse_and_binary_search_round_trip() {
        let raw = TileBundle::encode(&[
            (6, 10, 20, b"tile-b".to_vec()),
            (4, 2, 3, b"tile-a".to_vec()),
            (6, 10, 21, b"tile-c".to_vec()),
        ])
        .unwrap();
        let bundle = TileBundle::parse(Bytes::from(raw)).unwrap();
        assert_eq!(bundle.tile_count(), 3);
        assert_eq!(bundle.get(4, 2, 3).as_deref(), Some(b"tile-a".as_slice()));
        assert_eq!(bundle.get(6, 10, 20).as_deref(), Some(b"tile-b".as_slice()));
        assert_eq!(bundle.get(6, 10, 21).as_deref(), Some(b"tile-c".as_slice()));
        assert_eq!(bundle.get(5, 0, 0), None);
        assert!(bundle.contains(4, 2, 3));
        assert!(!bundle.contains(4, 2, 4));
    }

    #[test]
    fn empty_bundle_is_valid_and_answers_none() {
        let raw = TileBundle::encode(&[]).unwrap();
        let bundle = TileBundle::parse(Bytes::from(raw)).unwrap();
        assert_eq!(bundle.tile_count(), 0);
        assert_eq!(bundle.get(0, 0, 0), None);
    }

    #[test]
    fn from_dir_and_unpack_round_trip() {
        let src = tempfile::tempdir().unwrap();
        fs::create_dir_all(src.path().join("4/1")).unwrap();
        fs::write(src.path().join("4/1/2.png"), b"\x89PNG-a").unwrap();
        fs::write(src.path().join("4/1/3.png"), b"\x89PNG-b").unwrap();
        fs::write(src.path().join(".render-complete-v2.json"), b"{}").unwrap();

        let raw = TileBundle::from_dir(src.path()).unwrap();
        let bundle = TileBundle::parse(Bytes::from(raw)).unwrap();
        assert_eq!(bundle.tile_count(), 2);

        let dst = tempfile::tempdir().unwrap();
        bundle.unpack_to_dir(dst.path()).unwrap();
        assert_eq!(
            fs::read(dst.path().join("4/1/2.png")).unwrap(),
            b"\x89PNG-a"
        );
        assert_eq!(
            fs::read(dst.path().join("4/1/3.png")).unwrap(),
            b"\x89PNG-b"
        );
    }

    #[test]
    fn corrupt_bundles_are_rejected() {
        assert!(TileBundle::parse(Bytes::from_static(b"BAD")).is_err());
        assert!(TileBundle::parse(Bytes::from_static(b"RTB1\x02\0\0\0\0\0\0\0")).is_err());
        // Truncated index
        assert!(TileBundle::parse(Bytes::from_static(b"RTB1\x01\0\0\0\x01\0\0\0")).is_err());
    }

    #[test]
    fn slot_bundle_roundtrip_and_duplicate_last_wins() {
        let p1 = vec![7u8; 16];
        let p2_old = vec![1u8; 16];
        let p2_new = vec![42u8; 16];
        let raw = SlotBundle::encode(4, &[(6, 2, 3, &p2_old), (4, 1, 1, &p1), (6, 2, 3, &p2_new)])
            .unwrap();
        let sb = SlotBundle::parse_vec(raw).unwrap();
        assert_eq!(sb.tile_size(), 4);
        assert_eq!(sb.tile_count(), 2);
        assert!(sb.contains(4, 1, 1));
        assert!(!sb.contains(5, 0, 0));
        assert_eq!(
            sb.get_plane(4, 1, 1).unwrap().as_deref(),
            Some(p1.as_slice())
        );
        assert_eq!(
            sb.get_plane(6, 2, 3).unwrap().as_deref(),
            Some(p2_new.as_slice())
        );
        assert_eq!(sb.get_plane(5, 0, 0).unwrap(), None);
    }

    #[test]
    fn slot_bundle_empty_and_corrupt() {
        let empty = SlotBundle::encode(8, &[]).unwrap();
        let sb = SlotBundle::parse_vec(empty).unwrap();
        assert_eq!(sb.tile_count(), 0);
        assert_eq!(sb.get_plane(0, 0, 0).unwrap(), None);

        assert!(SlotBundle::parse(Bytes::from_static(b"BAD")).is_err());
        assert!(
            SlotBundle::parse(Bytes::from_static(b"RTS1\x02\0\0\0\x04\0\0\0\0\0\0\0")).is_err()
        );
        assert!(SlotBundle::encode(4, &[(1, 0, 0, &[1u8; 3])]).is_err());
    }
}
