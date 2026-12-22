//! Zip and tar archives read in memory, with the tool's limits and refusals:
//! no path that leaves the folder, no links, nothing encrypted, and no more
//! bytes or files than allowed.

use std::io::Read;

use crate::fs::{Error, R};
use crate::discover::sanitize_metadata;
use crate::{coded, re};

/// Files by path, in the archive's order, and whether each may be run.
#[derive(Default)]
pub struct Files(pub Vec<File>);
pub struct File { pub path: String, pub bytes: Vec<u8>, /** The mode to create it with. */ pub mode: u32 }
impl Files {
    /// A later entry replaces an earlier one at the same path.
    fn put(&mut self, path: String, bytes: Vec<u8>, mode: u32) { match self.0.iter_mut().find(|f| f.path == path) { Some(f) => { f.bytes = bytes; f.mode = mode } None => self.0.push(File { path, bytes, mode }) } }
}

/// `rejectedArchiveDiagnostics`: these say more than "not a skill".
pub fn is_refusal(e: &Error) -> bool { matches!(e.code, "SKILLS_ARCHIVE_UNSAFE_PATH" | "SKILLS_ARCHIVE_ENCRYPTED_ENTRY" | "SKILLS_ARCHIVE_LINK_ENTRY" | "SKILLS_ARCHIVE_TOO_MANY_FILES" | "SKILLS_ARCHIVE_TOO_LARGE") }
fn unsafe_path(p: &str) -> Error { coded!(SKILLS_ARCHIVE_UNSAFE_PATH, "Archive contains unsafe path: {}", sanitize_metadata(p)) }
fn is_link() -> Error { coded!(SKILLS_ARCHIVE_LINK_ENTRY, "Archive links are not supported") }
fn bad(why: &str) -> Error { coded!(SKILLS_ARCHIVE_INVALID, "{why}") }
fn multi() -> Error { coded!(SKILLS_ARCHIVE_MULTI_DISK_ZIP, "Multi-disk zip archives are not supported") }

/// What a zip may hold.
pub struct Limits { pub bytes: u64, pub files: u64 }

/// Bytes read at an offset, never past the end.
struct Buf<'a>(&'a [u8]);
impl<'a> Buf<'a> {
    fn part(&self, at: usize, len: usize, what: &str) -> R<&'a [u8]> { at.checked_add(len).and_then(|end| self.0.get(at..end)).ok_or_else(|| bad(&format!("Invalid zip archive: {what} is out of bounds"))) }
    fn n(&self, at: usize, len: usize, what: &str) -> R<u64> { Ok(self.part(at, len, what)?.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b))) }
    fn size(&self, at: usize, what: &str) -> R<usize> { let n = self.n(at, 8, what)?; if n > (1 << 53) - 1 { return Err(bad(&format!("Invalid zip archive: {what} exceeds the safe integer range"))) } usize::try_from(n).map_err(|_| bad(&format!("Invalid zip archive: {what} is out of bounds"))) }
}
const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
fn crc(b: &[u8]) -> u64 { let mut c = flate2::Crc::new(); c.update(b); c.sum().into() }

fn extra<'a>(b: &Buf<'a>, mut at: usize, len: usize, id: u64) -> R<Option<&'a [u8]>> {
    let end = at + len;
    while at < end {
        if at + 4 > end { return Err(bad("Invalid zip extra field")) }
        let (this, size) = (b.n(at, 2, "zip extra field")?, b.n(at + 2, 2, "zip extra field")? as usize);
        let data = b.part(at + 4, size, "zip extra field")?;
        if at + 4 + size > end { return Err(bad("Invalid zip extra field")) }
        if this == id { return Ok(Some(data)) }
        at += 4 + size;
    }
    Ok(None)
}
/// `normalizeArchivePath`, for zips: None when it would leave the folder.
fn zip_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') { return None }
    let p = raw.replace('\\', "/");
    if p.starts_with('/') || re!(r"^[A-Za-z]:").is_match(&p) || p.split('/').any(|s| s == "..") { return None }
    let n = p.split('/').filter(|s| !s.is_empty() && *s != ".").collect::<Vec<_>>().join("/");
    if n.is_empty() && !p.ends_with('/') { None } else { Some(n) }
}
struct Directory { entries: u64, size: usize, at: usize, trailer: usize }
fn directory(b: &Buf) -> R<Directory> {
    let len = b.0.len();
    let end = (0..=65_535 + 22).filter_map(|back| len.checked_sub(22)?.checked_sub(back)).take_while(|at| *at + 65_535 + 22 >= len).find(|&at| b.n(at, 4, "").is_ok_and(|s| s == 0x0605_4b50) && b.n(at + 20, 2, "").is_ok_and(|c| at + 22 + c as usize == len)).ok_or_else(|| bad("Invalid zip archive"))?;
    let two = |o| b.n(end + o, 2, "");
    let (disk, cd_disk, here, all, size, at) = (two(4)?, two(6)?, two(8)?, two(10)?, b.n(end + 12, 4, "")?, b.n(end + 16, 4, "")?);
    let z64 = here == 0xffff || all == 0xffff || size == 0xffff_ffff || at == 0xffff_ffff;
    if disk != 0 || cd_disk != 0 || (!z64 && here != all) { return Err(multi()) }
    if !z64 { return Ok(Directory { entries: all, size: size as usize, at: at as usize, trailer: end }) }
    let loc = end.checked_sub(20).ok_or_else(|| bad("Invalid zip archive: zip64 locator is out of bounds"))?;
    b.part(loc, 20, "zip64 locator")?;
    if b.n(loc, 4, "")? != 0x0706_4b50 { return Err(bad("Invalid zip64 locator")) }
    if b.n(loc + 4, 4, "")? != 0 || b.n(loc + 16, 4, "")? != 1 { return Err(multi()) }
    let e = b.size(loc + 8, "zip64 end offset")?;
    let wrong = || bad("Invalid zip64 end of central directory");
    b.part(e, 56, "zip64 end of central directory")?;
    if b.n(e, 4, "")? != 0x0606_4b50 { return Err(wrong()) }
    let rec = b.size(e + 4, "zip64 end size")?;
    if rec < 44 { return Err(wrong()) }
    b.part(e, rec.saturating_add(12), "zip64 end of central directory")?;
    if e + rec + 12 != loc { return Err(wrong()) }
    if b.n(e + 16, 4, "")? != 0 || b.n(e + 20, 4, "")? != 0 { return Err(multi()) }
    let (here, all) = (b.size(e + 24, "zip64 entries on disk")?, b.size(e + 32, "zip64 total entries")?);
    if here != all { return Err(multi()) }
    Ok(Directory { entries: all as u64, size: b.size(e + 40, "zip64 central directory size")?, at: b.size(e + 48, "zip64 central directory offset")?, trailer: e })
}

/// `readZipArchive`.
pub fn zip(bytes: &[u8], limits: &Limits) -> R<Files> {
    let b = Buf(bytes);
    let d = directory(&b)?;
    if d.entries > limits.files { return Err(coded!(SKILLS_ARCHIVE_TOO_MANY_FILES, "Archive contains too many files ({}). Maximum is {}.", d.entries, limits.files)) }
    b.part(d.at, d.size, "central directory")?;
    if d.at + d.size > d.trailer { return Err(bad("Invalid zip archive: central directory overlaps archive trailer")) }
    let mut out = Files::default();
    let mut total = 0u64;
    let mut at = d.at;
    for _ in 0..d.entries {
        b.part(at, 46, "central directory entry")?;
        if b.n(at, 4, "")? != 0x0201_4b50 { return Err(bad("Invalid zip central directory entry")) }
        let g = |o: usize, l: usize| b.n(at + o, l, "");
        let (flags, method, sum, name_len, extra_len, comment, attrs) = (g(8, 2)?, g(10, 2)?, g(16, 4)?, g(28, 2)? as usize, g(30, 2)? as usize, g(32, 2)? as usize, g(38, 4)?);
        let whole = name_len + extra_len + comment;
        b.part(at + 46, whole, "central directory entry data")?;
        let extra_at = at + 46 + name_len;
        let (mut packed, mut size, mut disk, mut local) = (g(20, 4)?, g(24, 4)?, g(34, 2)?, g(42, 4)?);
        if size == 0xffff_ffff || packed == 0xffff_ffff || local == 0xffff_ffff || disk == 0xffff {
            let x = Buf(extra(&b, extra_at, extra_len, 1)?.ok_or_else(|| bad("Invalid zip64 extra field"))?);
            let mut o = 0;
            let mut next = |v: &mut u64, what: &str| -> R<()> { if *v == 0xffff_ffff { if o + 8 > x.0.len() { return Err(bad(&format!("Invalid zip64 extra field: missing {what}"))) } *v = x.size(o, &format!("zip64 {what}"))? as u64; o += 8 } Ok(()) };
            next(&mut size, "uncompressed size")?;
            next(&mut packed, "compressed size")?;
            next(&mut local, "local header offset")?;
            if disk == 0xffff { if o + 4 > x.0.len() { return Err(bad("Invalid zip64 extra field: missing disk start")) } disk = x.n(o, 4, "")? }
        }
        if disk != 0 { return Err(multi()) }
        let name = b.part(at + 46, name_len, "")?;
        let unicode = extra(&b, extra_at, extra_len, 28_789)?;
        let utf8 = |n: &[u8]| std::str::from_utf8(n).map(|s| s.strip_prefix('\u{feff}').unwrap_or(s).to_string()).map_err(|_| Error::from("The encoded data was not valid for encoding utf-8"));
        let raw = if flags & 2048 != 0 { utf8(name)? } else {
            match unicode { Some(u) if u.len() >= 5 && u[0] == 1 && Buf(u).n(1, 4, "")? == crc(name) => utf8(&u[5..])?, _ => name.iter().map(|&c| if c < 128 { c as char } else { CP437.chars().nth(c as usize - 128).expect("128 of them") }).collect() }
        };
        let path = zip_path(&raw).ok_or_else(|| unsafe_path(&raw))?;
        if flags & 1 != 0 { return Err(coded!(SKILLS_ARCHIVE_ENCRYPTED_ENTRY, "Encrypted zip entries are not supported")) }
        let kind = attrs >> 16 & 0o170_000;
        if kind != 0 && kind != 0o100_000 && kind != 0o040_000 { return Err(is_link()) }
        at += 46 + whole;
        total = total.saturating_add(size);
        if total > limits.bytes { return Err(coded!(SKILLS_ARCHIVE_TOO_LARGE, "Archive extracts to more than {} bytes.", limits.bytes)) }
        if raw.replace('\\', "/").ends_with('/') || kind == 0o040_000 { continue }
        let local = local as usize;
        b.part(local, 30, "local file header")?;
        let l = |o: usize, n: usize| b.n(local + o, n, "");
        if l(0, 4)? != 0x0403_4b50 { return Err(bad("Invalid zip local file header")) }
        let (n2, e2) = (l(26, 2)? as usize, l(28, 2)? as usize);
        b.part(local + 30, n2 + e2, "local file header data")?;
        if l(6, 2)? != flags || l(8, 2)? != method || b.part(local + 30, n2, "")? != name { return Err(bad("Zip local header does not match central directory")) }
        let data_at = local + 30 + n2 + e2;
        let data = b.part(data_at, packed as usize, "file data")?;
        if data_at + data.len() > d.at { return Err(bad("Invalid zip archive: file data overlaps central directory")) }
        let content = match method {
            0 => data.to_vec(),
            8 => { let mut v = Vec::new(); flate2::read::DeflateDecoder::new(data).take(size + 1).read_to_end(&mut v).map_err(|e| Error::from(e.to_string()))?; v }
            m => return Err(coded!(SKILLS_ARCHIVE_UNSUPPORTED_COMPRESSION, "Unsupported zip compression method: {m}")),
        };
        if content.len() as u64 != size { return Err(bad("Zip entry size mismatch")) }
        if crc(&content) != sum { return Err(bad("Zip entry checksum mismatch")) }
        out.put(path, content, if attrs >> 16 & 0o111 != 0 { 0o755 } else { 0o666 });
    }
    if at != d.at + d.size { return Err(bad("Invalid zip central directory size")) }
    Ok(out)
}

/// `extractTar`: a tar, gzipped or not. Links and devices in it are passed over.
pub fn tar(bytes: &[u8], limits: &Limits) -> R<Files> {
    let plain: Box<dyn Read + '_> = if bytes.starts_with(&[0x1f, 0x8b]) { Box::new(flate2::read::MultiGzDecoder::new(bytes)) } else { Box::new(bytes) };
    let odd = |e: std::io::Error| Error::from(e.to_string());
    let mut a = tar::Archive::new(plain);
    let mut out = Files::default();
    let (mut total, mut count) = (0u64, 0u64);
    for e in a.entries().map_err(odd)? {
        let mut e = e.map_err(odd)?;
        let path = String::from_utf8_lossy(&e.path_bytes()).into_owned();
        let flat = path.replace('\\', "/");
        let flat = flat.strip_prefix("./").unwrap_or(&flat);
        let dir = flat.is_empty() || flat.ends_with('/');
        if !dir && (flat.starts_with('/') || re!(r"^[a-zA-Z]:/").is_match(flat) || flat.split('/').any(|s| s == "..")) || !crate::place::safe("/x", &crate::join!("/x", flat)) { return Err(unsafe_path(&path)) }
        count += 1;
        if count > limits.files { return Err(coded!(SKILLS_ARCHIVE_TOO_MANY_FILES, "Archive contains too many files ({count}). Maximum is {}. Set SKILLS_EXTRACT_MAX_FILES to override.", limits.files)) }
        total = total.saturating_add(e.size());
        if total > limits.bytes { return Err(coded!(SKILLS_ARCHIVE_TOO_LARGE, "Archive extracts to more than {} bytes. Set SKILLS_EXTRACT_MAX_BYTES to override.", limits.bytes)) }
        let kind = e.header().entry_type();
        if !(kind.is_file() || kind.is_contiguous()) || dir { continue }
        let mode = e.header().mode().unwrap_or(0o666) & 0o7777;
        let mut v = Vec::new();
        e.read_to_end(&mut v).map_err(odd)?;
        out.put(crate::path::normalize(flat).replace('\\', "/"), v, mode);
    }
    Ok(out)
}

/// `extractTarGz`, for a website's archive: links are refused, and SKILL.md must be at the top.
pub fn site_tar_gz(bytes: &[u8], limits: &Limits) -> R<Files> {
    const MAX_TAR: u64 = 52_942_848;
    let too_large = || coded!(SKILLS_WELLKNOWN_ARCHIVE_TOO_LARGE, "Archive exceeds maximum unpacked size");
    let mut t = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes).take(MAX_TAR + 1).read_to_end(&mut t).map_err(|e| Error::from(e.to_string()))?;
    if t.len() as u64 > MAX_TAR { return Err(too_large()) }
    let text = |h: &[u8]| String::from_utf8_lossy(&h[..h.iter().position(|b| *b == 0).unwrap_or(h.len())]).into_owned();
    // `parseInt(text, 8)`: the digits it starts with.
    let octal = |s: String| { let s = crate::js::trim(&s).to_string(); let d: String = s.chars().take_while(|c| ('0'..='7').contains(c)).collect(); u64::from_str_radix(&d, 8).ok() };
    let mut out = Files::default();
    let (mut at, mut total) = (0usize, 0u64);
    while at + 512 <= t.len() {
        let h = &t[at..at + 512];
        if h.iter().all(|b| *b == 0) { break }
        let (name, prefix) = (text(&h[..100]), text(&h[345..500]));
        let path = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let size = text(&h[124..136]);
        let size = if crate::js::trim(&size).is_empty() { 0 } else { octal(size).ok_or_else(|| bad("Invalid tar entry size"))? };
        at += 512;
        if matches!(h[156], b'1' | b'2') { return Err(is_link()) }
        if matches!(h[156], 0 | b'0') {
            let data = usize::try_from(size).ok().and_then(|n| t.get(at..at.checked_add(n)?)).ok_or_else(|| bad("Truncated tar archive"))?;
            let odd = path.is_empty() || re!(r"^[\\/]|^[A-Za-z]:|[\\\x00]").is_match(&path) || path.split('/').any(|s| s == "..");
            let clean = path.split('/').filter(|s| !s.is_empty() && *s != ".").collect::<Vec<_>>().join("/");
            if odd || clean.is_empty() { return Err(coded!(SKILLS_WELLKNOWN_ARCHIVE_UNSAFE_PATH, "Unsafe archive path: {}", sanitize_metadata(&path))) }
            total += size;
            if total > limits.bytes { return Err(too_large()) }
            if out.0.len() as u64 >= limits.files { return Err(coded!(SKILLS_WELLKNOWN_ARCHIVE_TOO_MANY_FILES, "Archive contains too many files")) }
            out.put(clean, data.to_vec(), if octal(text(&h[100..108])).unwrap_or(0) & 0o111 != 0 { 0o755 } else { 0o666 });
        }
        at = at.saturating_add((size as usize).div_ceil(512).saturating_mul(512));
    }
    if !out.0.iter().any(|f| f.path == "SKILL.md") { return Err(coded!(SKILLS_ARCHIVE_MISSING_SKILL_MD, "Archive missing root SKILL.md")) }
    Ok(out)
}
