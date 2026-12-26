//! Reads and rewrites the SDK version stored in PS5 executable modules.
//!
//! Handles raw 64-bit ELF files and SELF containers whose segments are stored in
//! plain form: fake-signed modules and decrypted dumps alike. Nothing here decrypts
//! anything, so a module whose segments are encrypted or compressed is refused.

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const PT_SCE_PROCPARAM: u32 = 0x6100_0001;
const PT_SCE_MODULE_PARAM: u32 = 0x6100_0002;
const PROCESS_MAGIC: u32 = 0x4942_524F;
const MODULE_MAGIC: u32 = 0x3C13_F4BF;
const SELF_MAGIC: [u8; 4] = [0x54, 0x14, 0xF5, 0xEE];
/// The older SELF header, which public fake-signing tools also write for PS5 modules.
const LEGACY_SELF_MAGIC: [u8; 4] = [0x4F, 0x15, 0x3D, 0x1D];
/// SELF entry flag: the entry holds program bytes rather than block digests.
const SELF_ENTRY_HAS_BLOCKS: u64 = 0x800;
/// SELF entry flag: the stored segment is encrypted.
const SELF_ENTRY_ENCRYPTED: u64 = 0x2;
/// SELF entry flag: the stored segment is compressed.
const SELF_ENTRY_COMPRESSED: u64 = 0x8;

/// (target major, PS5 SDK value, PS4 value). Published by idlesauce; no values
/// above 10 are known to this project, so none are offered.
pub const SDK_PAIRS: [(u8, u32, u32); 10] = [
    (1, 0x0100_0050, 0x0759_0001),
    (2, 0x0200_0009, 0x0805_0001),
    (3, 0x0300_0027, 0x0854_0001),
    (4, 0x0400_0031, 0x0904_0001),
    (5, 0x0500_0033, 0x0959_0001),
    (6, 0x0600_0038, 0x1009_0001),
    (7, 0x0700_0038, 0x1059_0001),
    (8, 0x0800_0041, 0x1109_0001),
    (9, 0x0900_0040, 0x1159_0001),
    (10, 0x1000_0040, 0x1209_0001),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Elf,
    FakeSelf,
    /// Encrypted, compressed or unreadable: cannot be modified here.
    ProtectedSelf,
    Other,
}

#[derive(Debug, Clone)]
struct Param {
    /// Offset of the parameter structure inside the file.
    offset: usize,
    ps5: u32,
}

#[derive(Debug, Clone)]
pub struct Module {
    pub kind: Kind,
    params: Vec<Param>,
    pub note: Option<String>,
}

impl Module {
    /// Highest SDK value found in the module.
    pub fn ps5_sdk(&self) -> Option<u32> {
        self.params.iter().map(|p| p.ps5).max()
    }
    pub fn sdk_major(&self) -> Option<u8> {
        self.ps5_sdk().map(major_of)
    }
    pub fn patchable(&self) -> bool {
        !self.params.is_empty()
    }
}

/// The top byte of a version word is a binary-coded decimal major version.
pub fn major_of(version: u32) -> u8 {
    let byte = (version >> 24) as u8;
    (byte >> 4) * 10 + (byte & 0x0F)
}

/// Where module bytes come from: memory, or a file read only where needed.
pub trait Bytes {
    /// Fills `out` from `at`; false when that range is not available.
    fn read_at(&self, at: usize, out: &mut [u8]) -> bool;
}

impl Bytes for [u8] {
    fn read_at(&self, at: usize, out: &mut [u8]) -> bool {
        match at.checked_add(out.len()).and_then(|end| self.get(at..end)) {
            Some(found) => {
                out.copy_from_slice(found);
                true
            }
            None => false,
        }
    }
}

const BLOCK: usize = 64 * 1024;

/// A file read in 64 KiB blocks. Headers and parameter segments are a few blocks, so
/// a module of hundreds of megabytes on a network share is not read in full.
struct FileBytes {
    file: RefCell<File>,
    len: usize,
    blocks: RefCell<HashMap<usize, Vec<u8>>>,
    error: RefCell<Option<std::io::Error>>,
}

impl Bytes for FileBytes {
    fn read_at(&self, at: usize, out: &mut [u8]) -> bool {
        let Some(end) = at.checked_add(out.len()).filter(|end| *end <= self.len) else { return false };
        let mut done = 0;
        while done < out.len() {
            let block = (at + done) / BLOCK;
            let mut blocks = self.blocks.borrow_mut();
            if let std::collections::hash_map::Entry::Vacant(slot) = blocks.entry(block) {
                let start = block * BLOCK;
                let mut data = vec![0u8; BLOCK.min(self.len - start)];
                let read = (|| {
                    let mut file = self.file.borrow_mut();
                    file.seek(SeekFrom::Start(start as u64))?;
                    file.read_exact(&mut data)
                })();
                if let Err(error) = read {
                    *self.error.borrow_mut() = Some(error);
                    return false;
                }
                slot.insert(data);
            }
            let data = &blocks[&block];
            let from = at + done - block * BLOCK;
            let n = (data.len() - from).min(end - at - done);
            out[done..done + n].copy_from_slice(&data[from..from + n]);
            done += n;
        }
        true
    }
}

fn u16_at<D: Bytes + ?Sized>(data: &D, at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(bytes_at(data, at)?))
}
fn u32_at<D: Bytes + ?Sized>(data: &D, at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(bytes_at(data, at)?))
}
fn u64_at<D: Bytes + ?Sized>(data: &D, at: usize) -> Result<usize> {
    Ok(usize::try_from(u64::from_le_bytes(bytes_at(data, at)?))?)
}
fn bytes_at<const N: usize, D: Bytes + ?Sized>(data: &D, at: usize) -> Result<[u8; N]> {
    let mut out = [0u8; N];
    if data.read_at(at, &mut out) {
        Ok(out)
    } else {
        Err(anyhow!("file is truncated at offset {at:#x}"))
    }
}

struct Phdr {
    kind: u32,
    offset: usize,
    filesz: usize,
}

fn program_headers<D: Bytes + ?Sized>(data: &D, elf: usize) -> Result<Vec<Phdr>> {
    if bytes_at::<1, D>(data, elf + 4).ok() != Some([2]) {
        bail!("only 64-bit ELF files are supported");
    }
    let table = elf.checked_add(u64_at(data, elf + 0x20)?).ok_or_else(|| anyhow!("bad program header offset"))?;
    let size = u16_at(data, elf + 0x36)? as usize;
    let count = u16_at(data, elf + 0x38)? as usize;
    if count > 0 && size != 0x38 {
        bail!("unexpected program header size {size}");
    }
    (0..count)
        .map(|i| {
            let at = table + i * 0x38;
            Ok(Phdr { kind: u32_at(data, at)?, offset: u64_at(data, at + 8)?, filesz: u64_at(data, at + 0x20)? })
        })
        .collect()
}

/// Reads a parameter structure at `at`. `Ok(None)` means an empty module param.
///
/// The structure's own size word is not trusted: the reference implementation only
/// looks at the magic, and real module params are seen with a zero size word. A
/// zero-filled module param is skipped rather than reported as a read failure.
fn read_param<D: Bytes + ?Sized>(data: &D, at: usize, kind: u32) -> Result<Option<Param>> {
    let expected = if kind == PT_SCE_PROCPARAM { PROCESS_MAGIC } else { MODULE_MAGIC };
    let magic = u32_at(data, at + 8)?;
    if magic != expected {
        if kind == PT_SCE_MODULE_PARAM && magic == 0 && u32_at(data, at)? == 0 {
            return Ok(None);
        }
        bail!("unexpected parameter magic {magic:#010x}");
    }
    u32_at(data, at + 0x10)?;
    Ok(Some(Param { offset: at, ps5: u32_at(data, at + 0x14)? }))
}

fn is_param(kind: u32) -> bool {
    kind == PT_SCE_PROCPARAM || kind == PT_SCE_MODULE_PARAM
}

/// Reads every parameter structure `locate` can place inside `data`.
///
/// A segment that cannot be read is skipped instead of failing the whole module: a
/// real dump can carry odd or empty param segments beside usable ones. The first
/// error is returned only when nothing else was found, so the note still explains
/// why a module came up empty.
fn collect_params<D: Bytes + ?Sized>(
    data: &D,
    headers: &[Phdr],
    locate: impl Fn(&Phdr) -> Option<usize>,
) -> Result<Vec<Param>> {
    let mut params = Vec::new();
    let mut first_error = None;
    for header in headers.iter().filter(|h| is_param(h.kind)) {
        if header.filesz < 0x18 {
            continue; // too small to hold a parameter structure
        }
        let Some(at) = locate(header) else { continue };
        match read_param(data, at, header.kind) {
            Ok(Some(param)) => params.push(param),
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    match first_error {
        Some(error) if params.is_empty() => Err(error),
        _ => Ok(params),
    }
}

fn parse_elf<D: Bytes + ?Sized>(data: &D) -> Result<Vec<Param>> {
    let headers = program_headers(data, 0)?;
    collect_params(data, &headers, |header| Some(header.offset))
}

/// Reads a SELF container. `Err` means the module cannot be modified: its stored
/// segments are encrypted or compressed, or the container cannot be read.
///
/// Protection is decided by the stored-segment flags alone. A decrypted dump keeps
/// the original Sony signature/authority while storing plain segments, and those
/// modules are patchable, so the authority field is never consulted. This matches
/// `ps5-ultrapack`'s `self_file.py`, which only asks whether every segment is plain.
fn parse_self<D: Bytes + ?Sized>(data: &D) -> Result<Vec<Param>> {
    let count = u16_at(data, 0x18)? as usize;
    // (flags, file offset, file size)
    let segments = (0..count)
        .map(|i| {
            let at = 0x20 + i * 0x20;
            Ok((u64::from_le_bytes(bytes_at(data, at)?), u64_at(data, at + 8)?, u64_at(data, at + 0x10)?))
        })
        .collect::<Result<Vec<_>>>()?;
    let elf = 0x20 + count * 0x20;
    if bytes_at::<4, D>(data, elf).ok() != Some(*b"\x7FELF") {
        bail!("no embedded ELF header");
    }
    let headers = program_headers(data, elf)?;
    for &(flags, _offset, _size) in &segments {
        if flags & SELF_ENTRY_HAS_BLOCKS == 0 {
            continue; // a digest/meta entry, not program bytes
        }
        if flags & SELF_ENTRY_ENCRYPTED != 0 {
            bail!("the module is encrypted (SELF segment flags {flags:#x})");
        }
        if flags & SELF_ENTRY_COMPRESSED != 0 {
            bail!("the module is compressed (SELF segment flags {flags:#x})");
        }
    }
    collect_params(data, &headers, |header| {
        // The parameter structure lives inside whichever stored segment covers it.
        segments.iter().find_map(|&(flags, offset, size)| {
            if flags & SELF_ENTRY_HAS_BLOCKS == 0 {
                return None; // digest segment, not file content
            }
            let covering = headers.get(((flags >> 20) & 0xFFFF) as usize)?;
            let start = header.offset.checked_sub(covering.offset)?;
            (start.checked_add(0x18)? <= covering.filesz.min(size)).then_some(offset + start)
        })
    })
}

/// True when `after` is `before` with only the older SELF header magic replaced by the
/// current one. Takes the first bytes of both; the caller compares the rest.
pub fn is_header_upgrade(before: &[u8], after: &[u8]) -> bool {
    before.starts_with(&LEGACY_SELF_MAGIC) && after.starts_with(&SELF_MAGIC)
}

/// True when both start with a SELF magic, old or current.
pub fn is_self(data: &[u8]) -> bool {
    data.starts_with(&SELF_MAGIC) || data.starts_with(&LEGACY_SELF_MAGIC)
}

/// Classifies a module. Never fails: problems end up in `note`.
pub fn inspect(data: &[u8]) -> Module {
    inspect_in(data)
}

/// Like `inspect`, reading only the parts of the file it needs. `Err` is a read error.
pub fn inspect_file(path: &Path) -> std::io::Result<Module> {
    let file = File::open(path)?;
    let len = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
    let source = FileBytes { file: RefCell::new(file), len, blocks: RefCell::default(), error: RefCell::default() };
    let module = inspect_in(&source);
    match source.error.into_inner() {
        Some(error) => Err(error),
        None => Ok(module),
    }
}

fn inspect_in<D: Bytes + ?Sized>(data: &D) -> Module {
    let module = |kind, result: Result<Vec<Param>>, failed_kind| match result {
        Ok(params) => {
            let note = params.is_empty().then(|| "no SDK parameter segment".to_string());
            Module { kind, params, note }
        }
        Err(error) => Module { kind: failed_kind, params: Vec::new(), note: Some(error.to_string()) },
    };
    let magic: [u8; 4] = bytes_at(data, 0).unwrap_or_default();
    if &magic == b"\x7FELF" {
        module(Kind::Elf, parse_elf(data), Kind::Elf)
    } else if magic == SELF_MAGIC || magic == LEGACY_SELF_MAGIC {
        // The header alone says nothing about protection; the segment flags and the
        // parameter magic decide.
        module(Kind::FakeSelf, parse_self(data), Kind::ProtectedSelf)
    } else {
        Module { kind: Kind::Other, params: Vec::new(), note: Some("not an ELF or SELF file".into()) }
    }
}

/// Lowers every SDK value above `target`. Returns how many structures changed;
/// zero means the module was already at or below the target. Never raises.
pub fn patch(data: &mut [u8], target: u8) -> Result<usize> {
    let &(_, ps5, ps4) = SDK_PAIRS
        .iter()
        .find(|p| p.0 == target)
        .ok_or_else(|| anyhow!("target SDK {target} is not supported (1 to 10)"))?;
    let module = inspect(data);
    if !module.patchable() {
        bail!(module.note.unwrap_or_else(|| "module cannot be patched".into()));
    }
    let mut changed = 0;
    for param in module.params.iter().filter(|p| major_of(p.ps5) > target) {
        data[param.offset + 0x10..param.offset + 0x14].copy_from_slice(&ps4.to_le_bytes());
        data[param.offset + 0x14..param.offset + 0x18].copy_from_slice(&ps5.to_le_bytes());
        changed += 1;
    }
    Ok(changed)
}

/// Synthetic modules for tests. They contain no real code.
pub mod fixtures {
    use super::*;

    const PARAM_AT: usize = 0x200;

    /// A minimal ELF with one loadable segment that holds a process parameter.
    pub fn elf(major: u8) -> Vec<u8> {
        let ps5 = SDK_PAIRS
            .iter()
            .find(|p| p.0 == major)
            .map(|p| p.1)
            .unwrap_or(((major / 10 * 16 + major % 10) as u32) << 24);
        let mut d = vec![0u8; 0x300];
        d[..4].copy_from_slice(b"\x7FELF");
        d[4] = 2;
        d[5] = 1;
        d[6] = 1;
        d[0x10..0x12].copy_from_slice(&0xFE10u16.to_le_bytes());
        d[0x12..0x14].copy_from_slice(&0x3Eu16.to_le_bytes());
        d[0x20..0x28].copy_from_slice(&0x40u64.to_le_bytes());
        d[0x34..0x36].copy_from_slice(&0x40u16.to_le_bytes());
        d[0x36..0x38].copy_from_slice(&0x38u16.to_le_bytes());
        d[0x38..0x3A].copy_from_slice(&2u16.to_le_bytes());
        for (i, (kind, offset, size)) in
            [(1u32, 0x100u64, 0x200u64), (PT_SCE_PROCPARAM, PARAM_AT as u64, 0x40)].iter().enumerate()
        {
            let at = 0x40 + i * 0x38;
            d[at..at + 4].copy_from_slice(&kind.to_le_bytes());
            d[at + 4..at + 8].copy_from_slice(&5u32.to_le_bytes());
            for field in [8, 0x10, 0x18] {
                d[at + field..at + field + 8].copy_from_slice(&offset.to_le_bytes());
            }
            for field in [0x20, 0x28] {
                d[at + field..at + field + 8].copy_from_slice(&size.to_le_bytes());
            }
            d[at + 0x30..at + 0x38].copy_from_slice(&0x10u64.to_le_bytes());
        }
        d[PARAM_AT..PARAM_AT + 4].copy_from_slice(&0x40u32.to_le_bytes());
        d[PARAM_AT + 8..PARAM_AT + 12].copy_from_slice(&PROCESS_MAGIC.to_le_bytes());
        d[PARAM_AT + 0x10..PARAM_AT + 0x14].copy_from_slice(&0x0904_0001u32.to_le_bytes());
        d[PARAM_AT + 0x14..PARAM_AT + 0x18].copy_from_slice(&ps5.to_le_bytes());
        d
    }

    /// A SELF wrapping [`elf`]. `flags` are OR-ed into the data segment (0x2 = encrypted).
    pub fn fake_self(major: u8, authority: u64, flags: u64) -> Vec<u8> {
        let inner = elf(major);
        let (headers, content) = (0x40 + 2 * 0x38, &inner[0x100..0x300]);
        let elf_at = 0x20 + 0x20;
        let ext = (elf_at + headers + 0xF) & !0xF;
        let data_at = ext + 0x70;
        let mut d = vec![0u8; data_at];
        d[..4].copy_from_slice(&SELF_MAGIC);
        d[0x18..0x1A].copy_from_slice(&1u16.to_le_bytes());
        d[0x20..0x28].copy_from_slice(&(0x2804u64 | flags).to_le_bytes());
        d[0x28..0x30].copy_from_slice(&(data_at as u64).to_le_bytes());
        d[0x30..0x38].copy_from_slice(&(content.len() as u64).to_le_bytes());
        d[elf_at..elf_at + headers].copy_from_slice(&inner[..headers]);
        d[ext..ext + 8].copy_from_slice(&authority.to_le_bytes());
        d.extend_from_slice(content);
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_only_what_is_needed_gives_the_same_answer() {
        let dir = tempfile::tempdir().unwrap();
        let mut big = fixtures::elf(9);
        // A module larger than one block, with its parameter near the start as in the fixture.
        big.resize(300_000, 0);
        let cases = [
            ("elf", fixtures::elf(9)),
            ("big", big),
            ("self", fixtures::fake_self(7, 0x3100_0000_0000_0002, 0)),
            ("encrypted", fixtures::fake_self(7, 0x3100_0000_0000_0002, 0x2)),
            ("other", b"not a module at all".to_vec()),
            ("short", b"\x7FELF".to_vec()),
        ];
        for (name, data) in cases {
            let path = dir.path().join(name);
            std::fs::write(&path, &data).unwrap();
            let (whole, partial) = (inspect(&data), inspect_file(&path).unwrap());
            assert_eq!(
                (whole.kind, whole.sdk_major(), &whole.note),
                (partial.kind, partial.sdk_major(), &partial.note),
                "{name}"
            );
        }
        assert!(inspect_file(&dir.path().join("missing")).is_err());
    }

    const FAKE: u64 = 0x3100_0000_0000_0002;

    #[test]
    fn patches_raw_elf_and_changes_only_the_version_words() {
        let original = fixtures::elf(9);
        let mut data = original.clone();
        assert_eq!(inspect(&data).sdk_major(), Some(9));
        assert_eq!(patch(&mut data, 4).unwrap(), 1);
        assert_eq!(inspect(&data).ps5_sdk(), Some(0x0400_0031));
        let differing: Vec<usize> = (0..data.len()).filter(|&i| data[i] != original[i]).collect();
        assert!(differing.iter().all(|&i| (0x210..0x218).contains(&i)), "{differing:?}");
    }

    #[test]
    fn never_raises_a_version() {
        let mut data = fixtures::elf(3);
        let before = data.clone();
        assert_eq!(patch(&mut data, 4).unwrap(), 0);
        assert_eq!(data, before);
        assert!(patch(&mut data, 11).is_err());
    }

    #[test]
    fn two_digit_major_versions_decode() {
        assert_eq!(inspect(&fixtures::elf(10)).sdk_major(), Some(10));
        assert_eq!(major_of(0x1100_0000), 11);
    }

    #[test]
    fn patches_fake_self_in_place() {
        let mut data = fixtures::fake_self(8, FAKE, 0);
        assert_eq!(inspect(&data).kind, Kind::FakeSelf);
        assert_eq!(patch(&mut data, 4).unwrap(), 1);
        assert_eq!(inspect(&data).sdk_major(), Some(4));
    }

    #[test]
    fn refuses_encrypted_and_compressed_self() {
        for data in [fixtures::fake_self(8, FAKE, 0x2), fixtures::fake_self(8, FAKE, 0x8)] {
            let mut copy = data.clone();
            assert_eq!(inspect(&copy).kind, Kind::ProtectedSelf);
            assert!(patch(&mut copy, 4).is_err());
            assert_eq!(copy, data);
        }
    }

    /// A decrypted dump keeps Sony's signature authority but stores plain segments.
    /// The authority says nothing about protection, so these modules must be patchable.
    #[test]
    fn patches_decrypted_self_that_keeps_the_sony_authority() {
        let original = fixtures::fake_self(8, 0x4500_0000_0000_0001, 0);
        let mut data = original.clone();
        assert_eq!((inspect(&data).kind, inspect(&data).sdk_major()), (Kind::FakeSelf, Some(8)));
        assert_eq!(patch(&mut data, 4).unwrap(), 1);
        assert_eq!(inspect(&data).sdk_major(), Some(4));
        // The same bytes move as for a fake-signed SELF: only the version words.
        let untouched = fixtures::fake_self(8, FAKE, 0);
        let mut fake = untouched.clone();
        assert_eq!(patch(&mut fake, 4).unwrap(), 1);
        let differing: Vec<usize> = (0..data.len()).filter(|&i| data[i] != original[i]).collect();
        let fake_differing: Vec<usize> = (0..fake.len()).filter(|&i| fake[i] != untouched[i]).collect();
        assert_eq!(differing, fake_differing);
        assert!(!differing.is_empty());
        // Encryption still wins over the authority.
        assert_eq!(inspect(&fixtures::fake_self(8, 0x4500_0000_0000_0001, 0x2)).kind, Kind::ProtectedSelf);
    }

    /// Seen on a real backported dump: fake authority, plain segments, old header.
    #[test]
    fn handles_fake_self_with_the_legacy_header() {
        let legacy = |mut data: Vec<u8>| {
            data[..4].copy_from_slice(&LEGACY_SELF_MAGIC);
            data
        };
        let mut data = legacy(fixtures::fake_self(8, FAKE, 0));
        assert_eq!((inspect(&data).kind, inspect(&data).sdk_major()), (Kind::FakeSelf, Some(8)));
        assert_eq!(patch(&mut data, 4).unwrap(), 1);
        assert_eq!(inspect(&data).sdk_major(), Some(4));
        assert_eq!(data[..4], LEGACY_SELF_MAGIC, "the header is left as it was");
        // The old header must not open a door for protected modules.
        assert_eq!(inspect(&legacy(fixtures::fake_self(8, FAKE, 0x2))).kind, Kind::ProtectedSelf);
        assert_eq!(inspect(&legacy(fixtures::fake_self(8, FAKE, 0x8))).kind, Kind::ProtectedSelf);
    }

    #[test]
    fn accepts_a_module_param_whose_size_word_is_zero() {
        let mut data = [0u8; 0x40];
        data[8..12].copy_from_slice(&MODULE_MAGIC.to_le_bytes());
        data[0x14..0x18].copy_from_slice(&0x0900_0040u32.to_le_bytes());
        let param = read_param(&data[..], 0, PT_SCE_MODULE_PARAM).unwrap().unwrap();
        assert_eq!(param.ps5, 0x0900_0040);
        // A zero-filled module param is empty, not a read failure.
        assert!(read_param(&[0u8; 0x40][..], 0, PT_SCE_MODULE_PARAM).unwrap().is_none());
        // A proc param must always carry its magic.
        assert!(read_param(&[0u8; 0x40][..], 0, PT_SCE_PROCPARAM).is_err());
    }

    #[test]
    fn truncated_and_garbage_input_do_not_panic() {
        let good = fixtures::fake_self(8, FAKE, 0);
        for cut in 0..good.len() {
            inspect(&good[..cut]);
        }
        let mut huge = fixtures::elf(8);
        huge[0x20..0x28].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(!inspect(&huge).patchable());
        assert_eq!(inspect(b"hello").kind, Kind::Other);
    }
}
