//! Paged on-disk format with copy-on-write commits.
//!
//! * Fixed 4096-byte pages. Pages 0 and 1 are two superblock slots; the one
//!   with a valid checksum and the highest generation wins.
//! * Every page ends in a CRC-32 over its page number and contents, so torn,
//!   flipped or misplaced pages are detected on read.
//! * A save writes changed nodes (and their ancestors, whose child pointers
//!   change) to free pages, then the free list, syncs, then writes the next
//!   superblock slot. Pages of the previous version are reused only after
//!   that commit, so a crash before the superblock lands leaves the last
//!   commit intact.
//! * The free list is stored in a chain of pages named by the superblock,
//!   so opening a file reads the superblocks, the free-list chain and the
//!   root page, never the whole tree.
//! * Reads go through `read`/`seek` and a small write-through LRU page cache
//!   (no mmap). The cache never holds unwritten data, so eviction is free.

use crate::geom::{Coord, Pred, Rect};
use crate::rtree::{knn_search, Entry, Node, Params, RTree, SplitKind, NO_PAGE};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

pub const PAGE: usize = 4096;
const MAGIC: &[u8; 8] = b"LOAMSTD1";
const VERSION: u32 = 2;
const NODE_KIND: u8 = b'N';
const NODE_HEADER: usize = 8;
const FREE_KIND: u8 = b'F';
const FREE_HEADER: usize = 8;
/// Page numbers that fit in one free-list page.
const FREE_PER_PAGE: usize = (PAGE - FREE_HEADER - 4) / 4;
static NEXT_FILE_ID: AtomicU64 = AtomicU64::new(1);

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// CRC-32 (IEEE) continuing from `crc`.
pub fn crc32(mut crc: u32, data: &[u8]) -> u32 {
    crc = !crc;
    for &b in data {
        crc = CRC_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

fn page_crc(no: u32, buf: &[u8; PAGE]) -> u32 {
    crc32(crc32(0, &no.to_le_bytes()), &buf[..PAGE - 4])
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Entries that fit in one node page.
pub fn node_capacity(d: usize) -> usize {
    (PAGE - NODE_HEADER - 4) / (16 * d + 8)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub generation: u64,
    pub root_page: u32,
    pub page_count: u32,
    pub len: u64,
    pub dims: u8,
    pub coord_tag: u8,
    pub params: Params,
    /// First page of the free-list chain (`u32::MAX` if empty).
    pub free_head: u32,
}

/// I/O counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IoStats {
    pub page_reads: u64,
    pub cache_hits: u64,
    pub page_writes: u64,
}

/// An open paged file.
pub struct PagedFile {
    file: File,
    id: u64,
    header: Header,
    page_count: u32,
    free: Vec<u32>,
    pending_free: Vec<u32>,
    /// Pages holding the committed free list.
    free_list_pages: Vec<u32>,
    cache: Vec<(u32, u64, Box<[u8; PAGE]>)>,
    cache_cap: usize,
    tick: u64,
    pub stats: IoStats,
}

fn split_code(s: SplitKind) -> u8 {
    match s {
        SplitKind::Linear => 0,
        SplitKind::Quadratic => 1,
        SplitKind::RStar => 2,
    }
}

fn encode_header(h: &Header) -> [u8; PAGE] {
    let mut b = [0u8; PAGE];
    b[0..8].copy_from_slice(MAGIC);
    b[8..12].copy_from_slice(&VERSION.to_le_bytes());
    b[12..20].copy_from_slice(&h.generation.to_le_bytes());
    b[20..24].copy_from_slice(&h.root_page.to_le_bytes());
    b[24..28].copy_from_slice(&h.page_count.to_le_bytes());
    b[28..36].copy_from_slice(&h.len.to_le_bytes());
    b[36] = h.dims;
    b[37] = h.coord_tag;
    b[38..40].copy_from_slice(&(h.params.max as u16).to_le_bytes());
    b[40..42].copy_from_slice(&(h.params.min as u16).to_le_bytes());
    b[42] = split_code(h.params.split);
    b[43..45].copy_from_slice(&(h.params.reinsert as u16).to_le_bytes());
    b[45..49].copy_from_slice(&h.free_head.to_le_bytes());
    b
}

fn decode_header(b: &[u8; PAGE]) -> Option<Header> {
    if &b[0..8] != MAGIC || u32::from_le_bytes(b[8..12].try_into().ok()?) != VERSION {
        return None;
    }
    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize;
    let split = match b[42] {
        0 => SplitKind::Linear,
        1 => SplitKind::Quadratic,
        2 => SplitKind::RStar,
        _ => return None,
    };
    let (max, min, dims) = (u16_at(38), u16_at(40), b[36] as usize);
    let shape_ok = dims == 0 || (max >= 4 && max <= node_capacity(dims) && min >= 2 && min <= max / 2);
    if !shape_ok {
        return None;
    }
    Some(Header {
        generation: u64::from_le_bytes(b[12..20].try_into().ok()?),
        root_page: u32::from_le_bytes(b[20..24].try_into().ok()?),
        page_count: u32::from_le_bytes(b[24..28].try_into().ok()?),
        len: u64::from_le_bytes(b[28..36].try_into().ok()?),
        dims: b[36],
        coord_tag: b[37],
        params: Params { max, min, split, reinsert: u16_at(43) },
        free_head: u32::from_le_bytes(b[45..49].try_into().ok()?),
    })
}

fn encode_node<C: Coord, const D: usize>(level: u32, entries: &[Entry<C, D>], ptrs: &[u64]) -> [u8; PAGE] {
    let mut b = [0u8; PAGE];
    b[0] = NODE_KIND;
    b[1..5].copy_from_slice(&level.to_le_bytes());
    b[5..7].copy_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut o = NODE_HEADER;
    for (e, &ptr) in entries.iter().zip(ptrs) {
        for v in e.rect.min.iter().chain(e.rect.max.iter()) {
            b[o..o + 8].copy_from_slice(&v.to_bits().to_le_bytes());
            o += 8;
        }
        b[o..o + 8].copy_from_slice(&ptr.to_le_bytes());
        o += 8;
    }
    b
}

fn decode_node<C: Coord, const D: usize>(b: &[u8; PAGE]) -> io::Result<Node<C, D>> {
    if b[0] != NODE_KIND {
        return Err(bad("not a node page"));
    }
    let level = u32::from_le_bytes(b[1..5].try_into().expect("4 bytes"));
    let count = u16::from_le_bytes([b[5], b[6]]) as usize;
    if count > node_capacity(D) {
        return Err(bad("node entry count out of range"));
    }
    let rd = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().expect("8 bytes"));
    let mut entries = Vec::with_capacity(count);
    let mut o = NODE_HEADER;
    for _ in 0..count {
        let mut min = [C::zero(); D];
        let mut max = [C::zero(); D];
        for v in min.iter_mut().chain(max.iter_mut()) {
            *v = C::from_bits(rd(o));
            o += 8;
        }
        entries.push(Entry { rect: Rect { min, max }, ptr: rd(o) });
        o += 8;
    }
    Ok(Node { level, entries })
}

fn empty_header() -> Header {
    Header {
        generation: 0,
        root_page: NO_PAGE,
        page_count: 2,
        len: 0,
        dims: 0,
        coord_tag: 0,
        params: Params::rstar(16),
        free_head: NO_PAGE,
    }
}

fn encode_free(next: u32, pages: &[u32]) -> [u8; PAGE] {
    let mut b = [0u8; PAGE];
    b[0] = FREE_KIND;
    b[1..5].copy_from_slice(&next.to_le_bytes());
    b[5..7].copy_from_slice(&(pages.len() as u16).to_le_bytes());
    for (i, p) in pages.iter().enumerate() {
        let o = FREE_HEADER + 4 * i;
        b[o..o + 4].copy_from_slice(&p.to_le_bytes());
    }
    b
}

impl PagedFile {
    /// Creates (or truncates) a file holding an empty generation 0.
    pub fn create(path: &Path, cache_pages: usize) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path)?;
        let header = empty_header();
        let mut pf = PagedFile::with(file, header, cache_pages);
        pf.write_page(0, encode_header(&header))?;
        pf.write_page(1, [0u8; PAGE])?;
        pf.file.sync_all()?;
        Ok(pf)
    }

    fn with(file: File, header: Header, cache_pages: usize) -> Self {
        PagedFile {
            file,
            id: NEXT_FILE_ID.fetch_add(1, AtomicOrdering::Relaxed),
            header,
            page_count: header.page_count.max(2),
            free: Vec::new(),
            pending_free: Vec::new(),
            free_list_pages: Vec::new(),
            cache: Vec::new(),
            cache_cap: cache_pages.max(1),
            tick: 0,
            stats: IoStats::default(),
        }
    }

    /// Opens a file, picking the newest valid superblock. Reads the two
    /// superblocks, the free-list chain and the root page: the cost does not
    /// grow with the size of the tree.
    pub fn open(path: &Path, cache_pages: usize) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let file_pages = u32::try_from(file.metadata()?.len() / PAGE as u64).map_err(|_| bad("file too large"))?;
        let mut pf = PagedFile::with(file, empty_header(), cache_pages);
        let mut best: Option<Header> = None;
        for slot in 0..2 {
            if let Ok(b) = pf.read_raw(slot) {
                if let Some(h) = decode_header(&b) {
                    if best.is_none_or(|x| h.generation > x.generation) {
                        best = Some(h);
                    }
                }
            }
        }
        let header = best.ok_or_else(|| bad("no valid superblock"))?;
        if header.page_count < 2 || header.page_count > file_pages.max(2) {
            return Err(bad("superblock page count does not match the file"));
        }
        pf.header = header;
        pf.page_count = header.page_count;
        let in_range = |p: u32| (2..header.page_count).contains(&p);
        let mut free = Vec::new();
        let mut next = header.free_head;
        while next != NO_PAGE {
            if !in_range(next) || pf.free_list_pages.len() > header.page_count as usize {
                return Err(bad("free-list chain out of range"));
            }
            let b = pf.read_raw(next)?;
            if b[0] != FREE_KIND {
                return Err(bad("not a free-list page"));
            }
            pf.free_list_pages.push(next);
            next = u32::from_le_bytes(b[1..5].try_into().expect("4 bytes"));
            let count = u16::from_le_bytes([b[5], b[6]]) as usize;
            if count > FREE_PER_PAGE {
                return Err(bad("free-list count out of range"));
            }
            for i in 0..count {
                let o = FREE_HEADER + 4 * i;
                let p = u32::from_le_bytes(b[o..o + 4].try_into().expect("4 bytes"));
                if !in_range(p) {
                    return Err(bad("free page out of range"));
                }
                free.push(p);
            }
        }
        // Pages past the committed end were written by a save that never
        // committed: they hold nothing live. They go to the bottom of the
        // stack so the lowest pages are reused first.
        let mut stack: Vec<u32> = (header.page_count..file_pages).rev().collect();
        stack.append(&mut free);
        pf.page_count = file_pages.max(header.page_count);
        pf.free = stack;
        if header.root_page != NO_PAGE {
            if !in_range(header.root_page) {
                return Err(bad("root page out of range"));
            }
            pf.read_page(header.root_page)?;
        }
        Ok(pf)
    }

    pub fn header(&self) -> Header {
        self.header
    }
    pub fn page_count(&self) -> u32 {
        self.page_count
    }
    /// Pages available for reuse.
    pub fn free_pages(&self) -> usize {
        self.free.len()
    }
    /// Pages holding the committed free list itself.
    pub fn free_list_pages(&self) -> usize {
        self.free_list_pages.len()
    }

    /// Every page of the committed tree. Used only when a save replaces the
    /// whole tree, which costs a full write anyway.
    fn committed_tree_pages(&mut self) -> io::Result<Vec<u32>> {
        let mut out = Vec::new();
        if self.header.root_page == NO_PAGE {
            return Ok(out);
        }
        let d = self.header.dims as usize;
        let mut seen = vec![false; self.page_count as usize];
        let mut stack = vec![self.header.root_page];
        while let Some(p) = stack.pop() {
            if p as usize >= seen.len() || seen[p as usize] {
                return Err(bad("page pointer out of range or shared"));
            }
            seen[p as usize] = true;
            out.push(p);
            let b = self.read_page(p)?;
            if b[0] != NODE_KIND {
                return Err(bad("not a node page"));
            }
            let level = u32::from_le_bytes(b[1..5].try_into().expect("4 bytes"));
            if level > 0 {
                let count = (u16::from_le_bytes([b[5], b[6]]) as usize).min(node_capacity(d.max(1)));
                for i in 0..count {
                    let o = NODE_HEADER + i * (16 * d + 8) + 16 * d;
                    stack.push(u64::from_le_bytes(b[o..o + 8].try_into().expect("8 bytes")) as u32);
                }
            }
        }
        Ok(out)
    }

    /// Reads and verifies one page, bypassing the cache.
    fn read_raw(&mut self, no: u32) -> io::Result<[u8; PAGE]> {
        let mut b = [0u8; PAGE];
        self.file.seek(SeekFrom::Start(no as u64 * PAGE as u64))?;
        self.file.read_exact(&mut b)?;
        self.stats.page_reads += 1;
        let stored = u32::from_le_bytes(b[PAGE - 4..].try_into().expect("4 bytes"));
        if stored != page_crc(no, &b) {
            return Err(bad(format!("checksum mismatch on page {no}")));
        }
        Ok(b)
    }

    /// Reads a page through the LRU cache.
    pub fn read_page(&mut self, no: u32) -> io::Result<Box<[u8; PAGE]>> {
        self.tick += 1;
        if let Some(slot) = self.cache.iter_mut().find(|c| c.0 == no) {
            slot.1 = self.tick;
            self.stats.cache_hits += 1;
            return Ok(slot.2.clone());
        }
        let b = Box::new(self.read_raw(no)?);
        self.cache_put(no, b.clone());
        Ok(b)
    }

    fn cache_put(&mut self, no: u32, b: Box<[u8; PAGE]>) {
        if let Some(slot) = self.cache.iter_mut().find(|c| c.0 == no) {
            slot.1 = self.tick;
            slot.2 = b;
            return;
        }
        if self.cache.len() >= self.cache_cap {
            let lru = (0..self.cache.len()).min_by_key(|&i| self.cache[i].1).expect("cache is full");
            self.cache.swap_remove(lru);
        }
        self.cache.push((no, self.tick, b));
    }

    fn write_page(&mut self, no: u32, mut b: [u8; PAGE]) -> io::Result<()> {
        let c = page_crc(no, &b);
        b[PAGE - 4..].copy_from_slice(&c.to_le_bytes());
        self.file.seek(SeekFrom::Start(no as u64 * PAGE as u64))?;
        self.file.write_all(&b)?;
        self.stats.page_writes += 1;
        self.tick += 1;
        self.cache_put(no, Box::new(b));
        Ok(())
    }

    fn alloc_page(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            self.page_count += 1;
            self.page_count - 1
        })
    }

    fn check_shape<C: Coord, const D: usize>(&self) -> io::Result<()> {
        if self.header.root_page != NO_PAGE && (self.header.dims as usize != D || self.header.coord_tag != C::TAG) {
            return Err(bad("file holds a different dimension or coordinate type"));
        }
        Ok(())
    }

    fn read_node<C: Coord, const D: usize>(&mut self, page: u32) -> io::Result<Node<C, D>> {
        let b = self.read_page(page)?;
        decode_node(&b)
    }

    /// Reads the whole committed tree into memory, ready for updates; the
    /// next `save` to this file writes only what changed.
    pub fn load<C: Coord, const D: usize>(&mut self) -> io::Result<RTree<C, D>> {
        self.check_shape::<C, D>()?;
        let h = self.header;
        if h.root_page == NO_PAGE {
            return Err(bad("file holds no tree"));
        }
        let mut nodes: Vec<Node<C, D>> = Vec::new();
        let mut page_of = Vec::new();
        let mut seen = vec![false; self.page_count as usize];
        let mut queue = vec![(h.root_page, usize::MAX, 0usize)];
        while let Some((page, parent, slot)) = queue.pop() {
            if page as usize >= seen.len() || seen[page as usize] {
                return Err(bad("page pointer out of range or shared"));
            }
            seen[page as usize] = true;
            let node = self.read_node::<C, D>(page)?;
            let id = nodes.len();
            if parent != usize::MAX {
                if node.level + 1 != nodes[parent].level {
                    return Err(bad("node level does not match its parent"));
                }
                nodes[parent].entries[slot].ptr = id as u64;
            }
            if node.level > 0 {
                for (i, e) in node.entries.iter().enumerate() {
                    queue.push((e.ptr as u32, id, i));
                }
            }
            nodes.push(node);
            page_of.push(page);
        }
        Ok(RTree::from_parts(h.params, nodes, 0, h.len as usize, page_of, self.id, h.generation))
    }

    /// Window query straight from the file.
    pub fn window<C: Coord, const D: usize>(&mut self, q: &Rect<C, D>, pred: Pred) -> io::Result<(Vec<u64>, usize)> {
        self.check_shape::<C, D>()?;
        let mut out = Vec::new();
        let mut visited = 0;
        if self.header.root_page == NO_PAGE {
            return Ok((out, 0));
        }
        let mut stack = vec![self.header.root_page];
        while let Some(p) = stack.pop() {
            visited += 1;
            let node = self.read_node::<C, D>(p)?;
            for e in &node.entries {
                if node.level == 0 {
                    if pred.test(&e.rect, q) {
                        out.push(e.ptr);
                    }
                } else if pred.may_descend(&e.rect, q) {
                    stack.push(e.ptr as u32);
                }
            }
        }
        out.sort_unstable();
        Ok((out, visited))
    }

    /// k nearest (id, squared distance) straight from the file. Same
    /// search as [`RTree::knn`], with nodes read through the page cache.
    pub fn knn<C: Coord, const D: usize>(&mut self, p: &[C; D], k: usize) -> io::Result<Vec<(u64, C::Dist)>> {
        self.check_shape::<C, D>()?;
        if self.header.root_page == NO_PAGE {
            return Ok(Vec::new());
        }
        let root = self.header.root_page as u64;
        let open = |page: u64, f: &mut dyn FnMut(&Node<C, D>)| -> io::Result<()> {
            f(&self.read_node::<C, D>(page as u32)?);
            Ok(())
        };
        Ok(knn_search(root, C::Dist::default(), p, k, open)?.0)
    }
}

impl<C: Coord, const D: usize> RTree<C, D> {
    /// Saves to `pf` copy-on-write and commits. Returns pages written.
    pub fn save(&mut self, pf: &mut PagedFile) -> io::Result<usize> {
        self.save_inner(pf, true)
    }

    /// Writes the node pages but not the superblock, as if the process
    /// died mid-save. For crash tests.
    #[doc(hidden)]
    pub fn save_without_commit(&mut self, pf: &mut PagedFile) -> io::Result<usize> {
        self.save_inner(pf, false)
    }

    fn save_inner(&mut self, pf: &mut PagedFile, commit: bool) -> io::Result<usize> {
        if self.params().max > node_capacity(D) {
            return Err(bad(format!(
                "node capacity {} exceeds the page limit {}",
                self.params().max,
                node_capacity(D)
            )));
        }
        if self.saved_to != pf.id || self.saved_gen != pf.header.generation {
            // Page numbers refer to another file or to an older version of
            // this one (pages that may since have been reused): write the
            // whole tree afresh and retire the committed tree's pages.
            for p in self.page_of.iter_mut() {
                *p = NO_PAGE;
            }
            self.released_pages.clear();
            let old = pf.committed_tree_pages()?;
            pf.pending_free.extend(old);
            self.saved_to = pf.id;
            self.saved_gen = pf.header.generation;
        }
        let before = pf.stats.page_writes;
        let (root_page, _) = self.write_subtree(pf, self.root)?;
        let released = std::mem::take(&mut self.released_pages);
        pf.pending_free.extend(released);
        if !commit {
            return Ok((pf.stats.page_writes - before) as usize);
        }
        // The next free list: unused pages, pages this version stops using,
        // and the pages of the previous free list. Its own pages come from
        // pages the committed version does not use.
        let total = pf.free.len() + pf.pending_free.len() + pf.free_list_pages.len();
        let chain: Vec<u32> = (0..total.div_ceil(FREE_PER_PAGE)).map(|_| pf.alloc_page()).collect();
        let mut next_free = std::mem::take(&mut pf.free);
        next_free.append(&mut pf.pending_free);
        next_free.extend(pf.free_list_pages.iter().copied());
        // Highest first, so `alloc_page` pops the lowest page; dedup guards
        // against a page queued twice by an earlier uncommitted save.
        next_free.sort_unstable_by(|a, b| b.cmp(a));
        next_free.dedup();
        let mut chunks = next_free.chunks(FREE_PER_PAGE);
        for (i, &page) in chain.iter().enumerate() {
            let next = chain.get(i + 1).copied().unwrap_or(NO_PAGE);
            pf.write_page(page, encode_free(next, chunks.next().unwrap_or(&[])))?;
        }
        debug_assert!(chunks.next().is_none(), "free list fits its chain");
        pf.file.sync_data()?;
        let h = Header {
            generation: pf.header.generation + 1,
            root_page,
            page_count: pf.page_count,
            len: self.len() as u64,
            dims: D as u8,
            coord_tag: C::TAG,
            params: self.params(),
            free_head: chain.first().copied().unwrap_or(NO_PAGE),
        };
        pf.write_page((h.generation % 2) as u32, encode_header(&h))?;
        pf.file.sync_data()?;
        pf.header = h;
        pf.free = next_free;
        pf.free_list_pages = chain;
        self.saved_gen = h.generation;
        Ok((pf.stats.page_writes - before) as usize)
    }

    /// Post-order write: a node is rewritten if it changed, was never
    /// written, or any child moved to a new page.
    fn write_subtree(&mut self, pf: &mut PagedFile, n: u32) -> io::Result<(u32, bool)> {
        let node = &self.nodes[n as usize];
        let level = node.level;
        let mut ptrs: Vec<u64> = node.entries.iter().map(|e| e.ptr).collect();
        let mut child_moved = false;
        if level > 0 {
            for p in ptrs.iter_mut() {
                let (page, moved) = self.write_subtree(pf, *p as u32)?;
                child_moved |= moved;
                *p = page as u64;
            }
        }
        let i = n as usize;
        if !self.dirty[i] && !child_moved && self.page_of[i] != NO_PAGE {
            return Ok((self.page_of[i], false));
        }
        if self.page_of[i] != NO_PAGE {
            pf.pending_free.push(self.page_of[i]);
        }
        let page = pf.alloc_page();
        let buf = encode_node(level, &self.nodes[i].entries, &ptrs);
        pf.write_page(page, buf)?;
        self.page_of[i] = page;
        self.dirty[i] = false;
        Ok((page, true))
    }
}
