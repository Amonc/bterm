//! The cluster map: which private-use code points draw which Bangla cluster.
//!
//! The map is produced together with the font by `fontgen` and compiled into
//! this crate, so a given build of the library always agrees with exactly one
//! font version (identified by [`ClusterMap::id`]).
//!
//! Code point layout (Supplementary Private Use Area-B):
//!
//! ```text
//! U+100000        "missing cluster" box
//! U+100001        headline filler (a cell holding only the matra)
//! U+100002        blank padding cell
//! U+100010 ...    clusters
//! ```
//!
//! Each cluster owns a *base block*: the 1-cell variant (1 slice), then the
//! 2-cell variant (2 slices), ... Slice `k` of the `n`-cell variant is
//! `base + n(n-1)/2 + k`. Clusters that are centred with headline bridges
//! also own an *alternate block* with the edge slices to use at the start or
//! end of a word (see [`Entry::glyphs`]).

use std::fmt;
use std::sync::OnceLock;

use crate::cluster::{normalize, ZWJ, ZWNJ};

/// First code point of the range this library uses.
pub const PUA_FIRST: u32 = 0x10_0000;
/// Last code point of the range this library uses.
pub const PUA_LAST: u32 = 0x10_FFFD;
/// Shown when a cluster cannot be drawn.
pub const MISSING: char = '\u{100000}';
/// A cell that contains only the headline, used to bridge whole padding cells.
pub const FILLER: char = '\u{100001}';
/// An empty padding cell. Unlike a space it decodes to nothing.
pub const BLANK: char = '\u{100002}';

/// The headline touches the left edge of the cluster.
pub const FLAG_REACH_LEFT: u8 = 1;
/// The headline touches the right edge of the cluster.
pub const FLAG_REACH_RIGHT: u8 = 2;
/// The cluster is a letter (joins neighbours into a word).
pub const FLAG_LETTER: u8 = 4;

const MAGIC: &[u8; 8] = b"BTRMMAP2";
const HEADER_LEN: usize = 8 + 4 + 4 + 16;
const ENTRY_LEN: usize = 20;

static EMBEDDED: &[u8] = include_bytes!("../data/bterm.map");

/// Is `c` one of the private-use characters produced by this library?
#[inline]
pub fn is_bterm_char(c: char) -> bool {
    (PUA_FIRST..=PUA_LAST).contains(&(c as u32))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapError {
    BadMagic,
    Truncated,
    BadKey,
}

impl fmt::Display for MapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapError::BadMagic => f.write_str("not a bTerm cluster map (or an unsupported version)"),
            MapError::Truncated => f.write_str("cluster map is truncated"),
            MapError::BadKey => f.write_str("cluster map contains an invalid key"),
        }
    }
}

impl std::error::Error for MapError {}

/// One cluster's code point assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// First code point of the base block.
    pub base: u32,
    /// First code point of the alternate block, or 0.
    pub alt: u32,
    /// Widest variant drawn in the font (1..=4 cells).
    pub max_cells: u8,
    /// `FLAG_*` bits.
    pub flags: u8,
    /// Bit `n-1` is set when the `n`-cell variant has edge alternates.
    pub alt_mask: u8,
    key_off: u32,
    key_len: u16,
}

impl Entry {
    #[inline]
    pub fn is_letter(&self) -> bool {
        self.flags & FLAG_LETTER != 0
    }

    /// Can a neighbour on the left join this cluster's headline?
    #[inline]
    pub fn joins_left(&self) -> bool {
        self.flags & (FLAG_LETTER | FLAG_REACH_LEFT) == FLAG_LETTER | FLAG_REACH_LEFT
    }

    /// Can a neighbour on the right join this cluster's headline?
    #[inline]
    pub fn joins_right(&self) -> bool {
        self.flags & (FLAG_LETTER | FLAG_REACH_RIGHT) == FLAG_LETTER | FLAG_REACH_RIGHT
    }

    fn base_len(&self) -> u32 {
        let m = self.max_cells as u32;
        m * (m + 1) / 2
    }

    fn alt_len(&self) -> u32 {
        if self.alt == 0 {
            0
        } else {
            2 * self.max_cells as u32 + 1
        }
    }

    /// Append the `n` characters that draw this cluster in `n` cells.
    ///
    /// `join_left` / `join_right` say whether a letter of the same word meets
    /// this cluster's headline on that side. They select the edge alternates
    /// of centred variants and decide how whole-cell padding is laid out when
    /// `n` is wider than the widest variant in the font.
    pub fn glyphs(&self, n: usize, join_left: bool, join_right: bool, out: &mut Vec<char>) {
        debug_assert!(n >= 1);
        let m = self.max_cells as usize;
        if n <= m {
            let start = out.len();
            let first = self.base + (n * (n - 1) / 2) as u32;
            for k in 0..n as u32 {
                out.push(cp(first + k));
            }
            if self.alt != 0 && (self.alt_mask >> (n - 1)) & 1 == 1 {
                if n == 1 {
                    match (join_left, join_right) {
                        (true, true) => {}
                        (false, true) => out[start] = cp(self.alt),
                        (true, false) => out[start] = cp(self.alt + 1),
                        (false, false) => out[start] = cp(self.alt + 2),
                    }
                } else {
                    let a = self.alt + 2 * n as u32 - 1;
                    if !join_left {
                        out[start] = cp(a);
                    }
                    if !join_right {
                        out[start + n - 1] = cp(a + 1);
                    }
                }
            }
            return;
        }
        // More cells than the widest variant: pad with whole cells. In the
        // middle of a word the padding carries the headline on both sides; at
        // a word edge the cluster stays against its neighbour.
        let extra = n - m;
        let left = match (join_left, join_right) {
            (true, true) => extra / 2,
            (false, true) => extra,
            _ => 0,
        };
        let right = extra - left;
        let fill_l = join_left && self.flags & FLAG_REACH_LEFT != 0;
        let fill_r = join_right && self.flags & FLAG_REACH_RIGHT != 0;
        for _ in 0..left {
            out.push(if fill_l { FILLER } else { BLANK });
        }
        self.glyphs(
            m,
            if left > 0 { fill_l } else { join_left },
            if right > 0 { fill_r } else { join_right },
            out,
        );
        for _ in 0..right {
            out.push(if fill_r { FILLER } else { BLANK });
        }
    }
}

#[inline]
fn cp(v: u32) -> char {
    char::from_u32(v).unwrap_or(MISSING)
}

/// Where a private-use character sits inside its cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    /// Index of the entry in the map (stable for one map).
    pub entry: usize,
    /// The variant's width in cells.
    pub cells: u8,
    /// Position of this slice inside the variant, `0..cells`.
    pub index: u8,
}

/// The parsed cluster map.
pub struct ClusterMap {
    entries: Vec<Entry>,
    keys: &'static [u8],
    /// `(first, last, entry index, is_alt)` sorted by `first`.
    ranges: Vec<(u32, u32, u32, bool)>,
    id: String,
    cell: u32,
}

impl ClusterMap {
    /// The map compiled into this crate.
    pub fn embedded() -> &'static ClusterMap {
        static MAP: OnceLock<ClusterMap> = OnceLock::new();
        MAP.get_or_init(|| ClusterMap::parse(EMBEDDED).expect("embedded cluster map is valid"))
    }

    /// Parse a map produced by `fontgen`.
    pub fn parse(bytes: &'static [u8]) -> Result<ClusterMap, MapError> {
        if bytes.len() < HEADER_LEN {
            return Err(MapError::Truncated);
        }
        if &bytes[..8] != MAGIC {
            return Err(MapError::BadMagic);
        }
        let count = u32_at(bytes, 8) as usize;
        let cell = u32_at(bytes, 12);
        let id_raw = &bytes[16..32];
        let id_end = id_raw.iter().position(|&b| b == 0).unwrap_or(id_raw.len());
        let id = String::from_utf8_lossy(&id_raw[..id_end]).into_owned();
        let table_end = HEADER_LEN + count.checked_mul(ENTRY_LEN).ok_or(MapError::Truncated)?;
        if bytes.len() < table_end {
            return Err(MapError::Truncated);
        }
        let keys = &bytes[table_end..];
        let mut entries = Vec::with_capacity(count);
        let mut ranges = Vec::with_capacity(count + count / 3);
        for i in 0..count {
            let o = HEADER_LEN + i * ENTRY_LEN;
            let e = Entry {
                key_off: u32_at(bytes, o),
                key_len: u16::from_le_bytes([bytes[o + 4], bytes[o + 5]]),
                max_cells: bytes[o + 6],
                flags: bytes[o + 7],
                base: u32_at(bytes, o + 8),
                alt: u32_at(bytes, o + 12),
                alt_mask: bytes[o + 16],
            };
            let end = e.key_off as usize + e.key_len as usize;
            if end > keys.len() || e.max_cells == 0 || e.max_cells > 8 {
                return Err(MapError::Truncated);
            }
            if std::str::from_utf8(&keys[e.key_off as usize..end]).is_err() {
                return Err(MapError::BadKey);
            }
            ranges.push((e.base, e.base + e.base_len() - 1, i as u32, false));
            if e.alt != 0 {
                ranges.push((e.alt, e.alt + e.alt_len() - 1, i as u32, true));
            }
            entries.push(e);
        }
        ranges.sort_unstable_by_key(|r| r.0);
        Ok(ClusterMap { entries, keys, ranges, id, cell })
    }

    /// Identifies the font this map belongs to. The same string appears in
    /// the font's version record (`bterm-map <id>`).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Cell advance the font was drawn for, in units per 1000 em.
    pub fn cell_units(&self) -> u32 {
        self.cell
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn key_bytes(&self, e: &Entry) -> &[u8] {
        &self.keys[e.key_off as usize..e.key_off as usize + e.key_len as usize]
    }

    /// The Unicode text of an entry (in normalized key form).
    pub fn key(&self, e: &Entry) -> &str {
        // Validated in `parse`.
        std::str::from_utf8(self.key_bytes(e)).unwrap_or("")
    }

    pub fn entry(&self, index: usize) -> &Entry {
        &self.entries[index]
    }

    /// All entries, sorted by key bytes.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.entries.iter().map(move |e| (self.key(e), e))
    }

    /// Exact lookup of an already normalized key.
    pub fn get(&self, key: &str) -> Option<&Entry> {
        let key = key.as_bytes();
        self.entries.binary_search_by(|e| self.key_bytes(e).cmp(key)).ok().map(|i| &self.entries[i])
    }

    /// Look up a cluster as it appears in text: canonical variants are folded
    /// and, failing that, joiners that do not change the shape are ignored.
    pub fn lookup(&self, cluster: &str) -> Option<&Entry> {
        let key = normalize(cluster);
        if let Some(e) = self.get(&key) {
            return Some(e);
        }
        if key.contains([ZWJ, ZWNJ]) {
            let stripped: String = key.chars().filter(|&c| c != ZWJ && c != ZWNJ).collect();
            return self.get(&stripped);
        }
        None
    }

    /// Which cluster, variant and slice does a private-use character belong to?
    pub fn slice_of(&self, c: char) -> Option<Slice> {
        let v = c as u32;
        let i = self.ranges.partition_point(|r| r.0 <= v);
        if i == 0 {
            return None;
        }
        let (first, last, idx, is_alt) = self.ranges[i - 1];
        if v > last {
            return None;
        }
        let off = v - first;
        let (cells, index) = if is_alt {
            match off {
                0..=2 => (1, 0),
                _ => {
                    let n = (off + 1) / 2;
                    (n, if off % 2 == 1 { 0 } else { n - 1 })
                }
            }
        } else {
            let mut n = 1;
            while n * (n + 1) / 2 <= off {
                n += 1;
            }
            (n, off - n * (n - 1) / 2)
        };
        Some(Slice { entry: idx as usize, cells: cells as u8, index: index as u8 })
    }
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_map_loads() {
        let m = ClusterMap::embedded();
        assert!(m.len() > 5000, "{} clusters", m.len());
        assert_eq!(m.cell_units(), 600);
        assert_eq!(m.id().len(), 12);
    }

    #[test]
    fn every_slice_round_trips() {
        let m = ClusterMap::embedded();
        let mut buf = Vec::new();
        for (i, e) in m.entries.iter().enumerate() {
            for n in 1..=e.max_cells as usize {
                for &(jl, jr) in &[(true, true), (false, true), (true, false), (false, false)] {
                    buf.clear();
                    e.glyphs(n, jl, jr, &mut buf);
                    assert_eq!(buf.len(), n);
                    for (k, &c) in buf.iter().enumerate() {
                        let s = m.slice_of(c).unwrap_or_else(|| panic!("{:?} n={} k={}", m.key(e), n, k));
                        assert_eq!((s.entry, s.cells as usize, s.index as usize), (i, n, k), "{:?}", m.key(e));
                    }
                }
            }
        }
    }

    #[test]
    fn lookup_folds_equivalents() {
        let m = ClusterMap::embedded();
        let a = m.lookup("য়").expect("য় (precomposed)");
        let b = m.lookup("য\u{09BC}").expect("য + nukta");
        assert_eq!(a.base, b.base);
        assert!(m.lookup("ক্\u{200C}").is_some());
        assert!(m.lookup("র\u{200D}্য").is_some());
        assert!(m.lookup("xyz").is_none());
    }

    #[test]
    fn padding_beyond_widest_variant() {
        let m = ClusterMap::embedded();
        let e = m.lookup("ক").unwrap();
        assert_eq!(e.max_cells, 1);
        let mut v = Vec::new();
        e.glyphs(3, true, true, &mut v);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], FILLER);
        assert_eq!(v[2], FILLER);
        v.clear();
        e.glyphs(3, true, false, &mut v);
        assert_eq!(&v[1..], [BLANK, BLANK]);
        v.clear();
        e.glyphs(3, false, true, &mut v);
        assert_eq!(&v[..2], [BLANK, BLANK]);
    }
}
