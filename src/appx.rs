//! "Export to .appx": an app's package folder packed again into one package file, with the framework packages it
//! uses (VCLibs, .NET Native, WinUI ...) inside it in `redist/`, where Pogue's set-up (and wine-pogue's) imports them from on
//! install. So the file sets the game up again on another computer, or after an uninstall, with no downloads.
//!
//! The package is laid out as MakeAppx makes one: each 64 KiB block of a file is deflated on its own (so blocks are
//! compressed in parallel here), AppxBlockMap.xml lists every block's SHA-256, then [Content_Types].xml. It is unsigned:
//! the original signature covers the original zip layout, so it is left out. Pogue and wine-pogue install it as it
//! is; Windows needs it signed first (signtool, with a certificate whose subject matches the manifest's Publisher), or
//! the folder registered in developer mode.
//!
//! An .appxbundle can't help with the frameworks: Windows only accepts packages of one identity in a bundle (an app's
//! architectures and resource packs), never its dependencies.
use crate::apps::App;
use crate::jobs::Ctx;
use crate::{paths, util};
use flate2::{Compress, Compression, Crc, FlushCompress};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const BLOCK: usize = 64 * 1024;

/// What a package carries in redist/ beside the app: framework package folders (each packed as its own .appx) and
/// Windows system DLLs a framework needs (mrt100.dll for .NET Native).
#[derive(Clone, Debug, PartialEq)]
pub enum Extra {
    Framework(PathBuf),
    SystemDll(PathBuf),
}

impl Extra {
    pub fn label(&self) -> String {
        match self {
            Extra::Framework(p) | Extra::SystemDll(p) => p.file_name().unwrap_or_default().to_string_lossy().to_string(),
        }
    }
    pub fn size(&self) -> u64 {
        match self {
            Extra::Framework(p) => dir_size(p),
            Extra::SystemDll(p) => std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
        }
    }
}

pub struct Request {
    pub app: App,
    pub title: String,
    pub dest: PathBuf,
    pub frameworks: bool,
}

/// `<Name>_<Version>_<arch>.appx`, as Windows names package files.
pub fn file_name(app: &App) -> String {
    let manifest = app.source.as_ref().and_then(|s| std::fs::read_to_string(s.join("AppxManifest.xml")).ok()).unwrap_or_default();
    let arch = util::xml_attr(&manifest, "Identity", "ProcessorArchitecture").unwrap_or_else(|| "neutral".into());
    let version = app.version.clone().or_else(|| util::xml_attr(&manifest, "Identity", "Version")).unwrap_or_else(|| "0.0.0.0".into());
    crate::export::folder_name(&format!("{}_{}_{}.appx", app.name, version, arch.to_lowercase()))
}

fn version_key(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

fn strip_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        match rest[i..].find("-->") {
            Some(j) => rest = &rest[i + j + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The framework packages the app depends on, as wine-pogue chose them (the newest stored version of each that is new
/// enough, for the app's architecture), and mrt100.dll when .NET Native needs it.
pub fn frameworks_of(app: &App) -> Vec<Extra> {
    let Some(src) = &app.source else { return Vec::new() };
    let Ok(manifest) = std::fs::read_to_string(src.join("AppxManifest.xml")) else { return Vec::new() };
    let manifest = strip_comments(&manifest);
    let store = app.home.clone().unwrap_or_else(paths::uwp_data).join("frameworks");
    let arch = util::xml_attr(&manifest, "Identity", "ProcessorArchitecture").unwrap_or_default().to_lowercase();
    let want = if arch == "x86" { "x86" } else { "x64" };
    let have: Vec<String> = std::fs::read_dir(&store).into_iter().flatten().flatten()
        .map(|e| e.file_name().to_string_lossy().to_string()).collect();
    let mut out = Vec::new();
    let mut rest = manifest.as_str();
    while let Some(i) = rest.find("<PackageDependency") {
        rest = &rest[i..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &format!("{}>", &rest[..end]);
        rest = &rest[end..];
        let Some(name) = util::xml_attr(tag, "PackageDependency", "Name") else { continue };
        let min = util::xml_attr(tag, "PackageDependency", "MinVersion").unwrap_or_default();
        let mut best: Option<(&String, Vec<u64>)> = None;
        for folder in &have {
            let Some(r) = folder.strip_prefix(&format!("{name}_")) else { continue };
            if folder.ends_with(".tmp") {
                continue;
            }
            let Some((ver, a)) = r.rsplit_once('_') else { continue };
            if ver.matches('.').count() != 3 || version_key(ver) < version_key(&min) || (a != want && a != "neutral") {
                continue;
            }
            if best.as_ref().map(|(_, b)| version_key(ver) > *b).unwrap_or(true) {
                best = Some((folder, version_key(ver)));
            }
        }
        if let Some((f, _)) = best {
            out.push(Extra::Framework(store.join(f)));
        }
        if name.starts_with("Microsoft.NET.Native.Runtime.") && store.join("system/mrt100.dll").is_file() {
            out.push(Extra::SystemDll(store.join("system/mrt100.dll")));
        }
    }
    out.dedup();
    out
}

fn dir_size(p: &Path) -> u64 {
    let mut n = 0;
    for f in files_of(p).unwrap_or_default() {
        n += std::fs::metadata(&f.1).map(|m| m.len()).unwrap_or(0);
    }
    n
}

/// The files of a package folder (links followed), as (path inside the package with '/', path on disk), the manifest
/// first and without the files of the old signature, block map and content types. A folder link back into a folder
/// above it is left out.
fn files_of(root: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new(), Vec::<(u64, u64)>::new())];
    while let Some((dir, rel, mut above)) = stack.pop() {
        let m = std::fs::metadata(&dir)?;
        if above.contains(&(m.dev(), m.ino())) {
            continue;
        }
        above.push((m.dev(), m.ino()));
        let mut entries: Vec<_> = std::fs::read_dir(&dir)?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries.into_iter().rev() {
            let name = e.file_name().to_string_lossy().to_string();
            let path = e.path();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(meta) = std::fs::metadata(&path) else { continue }; // a link to something gone
            if meta.is_dir() {
                stack.push((path, r, above.clone()));
            } else if meta.is_file() {
                let lower = r.to_lowercase();
                // the old signature and what it covers, and what Windows adds to an installed package
                if matches!(lower.as_str(), "appxsignature.p7x" | "appxblockmap.xml" | "[content_types].xml" | "appxmetadata/codeintegrity.cat")
                    || lower.starts_with("microsoft.system.package.metadata/") {
                    continue;
                }
                out.push((r, path));
            }
        }
    }
    out.sort_by(|a, b| (a.0 != "AppxManifest.xml", &a.0).cmp(&(b.0 != "AppxManifest.xml", &b.0)));
    Ok(out)
}

pub fn run(ctx: &Ctx, req: Request) -> Result<PathBuf, String> {
    let app = &req.app;
    if let Some(e) = &app.error {
        return Err(t!("{title} can't be read: {e}", title = req.title, e));
    }
    let src = app.source.clone().ok_or_else(|| t!("the folder it was set up from isn't known").to_string())?;
    if !src.join("AppxManifest.xml").is_file() {
        return Err(t!("there's no AppxManifest.xml in {folder}", folder = src.display()));
    }
    ctx.step(t!("Working out what to pack"));
    let files = files_of(&src).map_err(|e| t!("couldn't read {file}: {e}", file = src.display(), e))?;
    let extras = if req.frameworks { frameworks_of(app) } else { Vec::new() };
    let redist = files.iter().find_map(|(r, _)| r.split('/').next().filter(|d| d.eq_ignore_ascii_case("redist") && r.contains('/')))
        .unwrap_or("redist").to_string();
    let mut total: u64 = files.iter().map(|(_, p)| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)).sum();
    for x in &extras {
        ctx.line(format!("Including {} in {redist}/", x.label()));
        total += x.size();
    }
    ctx.line(format!("{} files, {} before compression", files.len(), util::human_size(total)));
    let parent = req.dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if let Some(free) = free_space(parent) {
        if total > free {
            return Err(t!("up to {size} is needed and {folder} has {free} free", size = util::human_size(total), folder = parent.display(), free = util::human_size(free)));
        }
    }
    let part = req.dest.with_extension("appx.part");
    let result = (|| -> Result<(), String> {
        let f = std::fs::File::create(&part).map_err(|e| t!("couldn't create {file}: {e}", file = part.display(), e))?;
        let mut zip = PackageWriter::new(std::io::BufWriter::with_capacity(1 << 20, f));
        let mut done = 0u64;
        ctx.step(t!("Packing"));
        for (rel, path) in &files {
            let mut f = std::fs::File::open(path).map_err(|e| t!("couldn't read {file}: {e}", file = path.display(), e))?;
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            if len > 256 << 20 {
                ctx.line(format!("Packing {rel} ({})", util::human_size(len)));
            }
            zip.add(rel, &mut f, len, compressible(rel), |n| {
                done += n as u64;
                if total > 0 {
                    ctx.progress(Some((done as f64 / total as f64).min(1.0) as f32));
                }
            }).map_err(|e| t!("couldn't pack {file}: {e}", file = rel, e))?;
        }
        for x in &extras {
            match x {
                Extra::Framework(dir) => {
                    ctx.step(t!("Packing {name}", name = x.label()));
                    let inner = pack_to_vec(dir).map_err(|e| t!("couldn't pack {file}: {e}", file = dir.display(), e))?;
                    // already compressed: stored as it is
                    zip.add(&format!("{redist}/{}.appx", x.label()), &mut inner.as_slice(), inner.len() as u64, false, |_| {})
                        .map_err(|e| e.to_string())?;
                    done += x.size();
                }
                Extra::SystemDll(p) => {
                    let mut f = std::fs::File::open(p).map_err(|e| t!("couldn't read {file}: {e}", file = p.display(), e))?;
                    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                    zip.add(&format!("{redist}/{}", x.label()), &mut f, len, true, |n| done += n as u64).map_err(|e| e.to_string())?;
                }
            }
        }
        ctx.step(t!("Writing the block map"));
        let mut w = zip.finish().map_err(|e| t!("couldn't finish the package: {e}", e))?;
        w.flush().map_err(|e| e.to_string())?;
        w.into_inner().map_err(|e| e.to_string())?.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &req.dest).map_err(|e| t!("couldn't rename {file}: {e}", file = part.display(), e))?;
    let size = std::fs::metadata(&req.dest).map(|m| m.len()).unwrap_or(0);
    ctx.line(format!("{} ({})", req.dest.display(), util::human_size(size)));
    Ok(req.dest.clone())
}

/// A framework package folder packed as an .appx of its own, in memory (they are a few MB).
fn pack_to_vec(dir: &Path) -> std::io::Result<Vec<u8>> {
    let mut zip = PackageWriter::new(std::io::Cursor::new(Vec::new()));
    for (rel, path) in files_of(dir)? {
        let mut f = std::fs::File::open(&path)?;
        let len = f.metadata()?.len();
        zip.add(&rel, &mut f, len, compressible(&rel), |_| {})?;
    }
    Ok(zip.finish()?.into_inner())
}

/// Files that don't shrink: stored, not deflated (the rest are tried, and stored too when the first block doesn't
/// shrink).
fn compressible(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "mp3" | "mp4" | "m4a" | "ogg" | "opus" | "webm" | "wmv" | "wma"
        | "bk2" | "bik" | "usm" | "zip" | "7z" | "rar" | "gz" | "xz" | "bz2" | "zst" | "appx" | "msix" | "cab" | "jar")
}

fn free_space(p: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
}

/// A part name as the package's zip stores it: OPC percent-encoding of what isn't allowed in a URI path segment.
pub(crate) fn part_name(rel: &str) -> String {
    let mut out = String::with_capacity(rel.len());
    for b in rel.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn content_type(ext: &str) -> &'static str {
    match ext {
        "xml" => "text/xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "dll" | "exe" => "application/x-msdownload",
        "txt" => "text/plain",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "appx" | "msix" => "application/vnd.ms-appx",
        _ => "application/octet-stream",
    }
}

struct Entry {
    name: Vec<u8>,
    crc: u32,
    csize: u64,
    usize: u64,
    offset: u64,
    method: u16,
}

/// Writes an .appx: a zip whose files each get a <File> in AppxBlockMap.xml, written at the end with
/// [Content_Types].xml.
pub struct PackageWriter<W: Write + Seek> {
    w: W,
    entries: Vec<Entry>,
    blockmap: String,
    defaults: BTreeMap<String, &'static str>,
    overrides: Vec<(String, &'static str)>,
    threads: usize,
}

const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = (46 << 9) | (1 << 5) | 1; // 2026-01-01

impl<W: Write + Seek> PackageWriter<W> {
    pub fn new(w: W) -> Self {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
        PackageWriter {
            w,
            entries: Vec::new(),
            blockmap: String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\r\n\
                <BlockMap xmlns=\"http://schemas.microsoft.com/appx/2010/blockmap\" HashMethod=\"http://www.w3.org/2001/04/xmlenc#sha256\">"),
            defaults: BTreeMap::new(),
            overrides: Vec::new(),
            threads,
        }
    }

    /// One file of `len` bytes from `r`, in the block map. `progress` gets the bytes read as they are packed.
    pub fn add(&mut self, rel: &str, r: &mut dyn Read, len: u64, try_deflate: bool, mut progress: impl FnMut(usize)) -> std::io::Result<()> {
        self.add_entry(rel, r, len, try_deflate, true, &mut progress)?;
        let ext = rel.rsplit('/').next().unwrap_or(rel).rsplit_once('.').map(|(_, e)| e.to_lowercase());
        let pn = format!("/{}", part_name(rel));
        match ext {
            _ if rel == "AppxManifest.xml" => self.overrides.push((pn, "application/vnd.ms-appx.manifest+xml")),
            Some(e) if !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') => {
                let t = content_type(&e);
                self.defaults.entry(e).or_insert(t);
            }
            _ => self.overrides.push((pn, "application/octet-stream")),
        }
        Ok(())
    }

    fn add_entry(&mut self, rel: &str, r: &mut dyn Read, len: u64, try_deflate: bool, in_blockmap: bool, progress: &mut dyn FnMut(usize)) -> std::io::Result<()> {
        // the content types file is the one zip item named as it is, not as a part name
        let name = if rel == "[Content_Types].xml" { rel.to_string() } else { part_name(rel) }.into_bytes();
        let offset = self.w.stream_position()?;
        // zip64 sizes in the local header when the file may not fit in 32 bits (deflate can grow a little)
        let zip64 = len >= 0xFFFF_0000;
        let mut header = Vec::with_capacity(30 + name.len() + 20);
        header.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        header.extend_from_slice(&(if zip64 { 45u16 } else { 20 }).to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes()); // flags
        header.extend_from_slice(&0u16.to_le_bytes()); // method, set below
        header.extend_from_slice(&DOS_TIME.to_le_bytes());
        header.extend_from_slice(&DOS_DATE.to_le_bytes());
        header.extend_from_slice(&[0; 12]); // crc, sizes
        header.extend_from_slice(&(name.len() as u16).to_le_bytes());
        header.extend_from_slice(&(if zip64 { 20u16 } else { 0 }).to_le_bytes());
        header.extend_from_slice(&name);
        if zip64 {
            header.extend_from_slice(&1u16.to_le_bytes());
            header.extend_from_slice(&16u16.to_le_bytes());
            header.extend_from_slice(&[0; 16]);
        }
        let lfh = header.len();
        self.w.write_all(&header)?;

        let mut crc = Crc::new();
        let mut csize = 0u64;
        let mut read = 0u64;
        let mut blocks: Vec<(String, Option<usize>)> = Vec::new();
        let mut deflate: Option<bool> = if try_deflate && len > 0 { None } else { Some(false) };
        let batch_len = self.threads * 16;
        let mut eof = false;
        while !eof {
            // a batch of blocks, read in order, then deflated in parallel
            let mut batch: Vec<Vec<u8>> = Vec::with_capacity(batch_len);
            while batch.len() < batch_len {
                let mut b = vec![0u8; BLOCK];
                let mut n = 0;
                while n < BLOCK {
                    let k = r.read(&mut b[n..])?;
                    if k == 0 {
                        break;
                    }
                    n += k;
                }
                b.truncate(n);
                read += n as u64;
                if n < BLOCK {
                    eof = true;
                }
                if n > 0 {
                    batch.push(b);
                }
                if eof {
                    break;
                }
            }
            // the last block of the file ends the deflate stream
            let last_index = if eof { batch.len().checked_sub(1) } else { None };
            if deflate.is_none() {
                if let Some(first) = batch.first() {
                    let c = deflate_block(first, last_index == Some(0));
                    deflate = Some(c.len() < first.len() * 95 / 100);
                }
            }
            let packed: Vec<Option<Vec<u8>>> = if deflate == Some(true) {
                let chunk = batch.len().div_ceil(self.threads).max(1);
                std::thread::scope(|s| {
                    let handles: Vec<_> = batch.chunks(chunk).enumerate().map(|(ci, blocks)| {
                        s.spawn(move || blocks.iter().enumerate().map(|(i, b)| deflate_block(b, last_index == Some(ci * chunk + i))).collect::<Vec<_>>())
                    }).collect();
                    handles.into_iter().flat_map(|h| h.join().unwrap()).map(Some).collect()
                })
            } else {
                vec![None; batch.len()]
            };
            for (b, p) in batch.iter().zip(packed) {
                crc.update(b);
                let hash = base64(&Sha256::digest(b));
                match p {
                    Some(c) => {
                        self.w.write_all(&c)?;
                        csize += c.len() as u64;
                        blocks.push((hash, Some(c.len())));
                    }
                    None => {
                        self.w.write_all(b)?;
                        csize += b.len() as u64;
                        blocks.push((hash, None));
                    }
                }
                progress(b.len());
            }
            if eof && last_index.is_none() && deflate == Some(true) {
                // the file was a whole number of batches: an empty final block ends the stream
                let c = deflate_block(&[], true);
                self.w.write_all(&c)?;
                csize += c.len() as u64;
                if let Some((_, Some(s))) = blocks.last_mut() {
                    *s += c.len();
                }
            }
        }
        if read != len {
            return Err(std::io::Error::other(t!("{file} changed while being packed", file = rel)));
        }
        let method: u16 = if deflate == Some(true) { 8 } else { 0 };
        if !zip64 && csize >= 0xFFFF_FFFF {
            return Err(std::io::Error::other(t!("{file} grew past 4 GB when compressed", file = rel)));
        }
        let end = self.w.stream_position()?;
        self.w.seek(SeekFrom::Start(offset + 8))?;
        self.w.write_all(&method.to_le_bytes())?;
        self.w.seek(SeekFrom::Start(offset + 14))?;
        self.w.write_all(&crc.sum().to_le_bytes())?;
        if zip64 {
            self.w.write_all(&[0xFF; 8])?;
            self.w.seek(SeekFrom::Start(offset + 30 + name.len() as u64 + 4))?;
            self.w.write_all(&read.to_le_bytes())?;
            self.w.write_all(&csize.to_le_bytes())?;
        } else {
            self.w.write_all(&(csize as u32).to_le_bytes())?;
            self.w.write_all(&(read as u32).to_le_bytes())?;
        }
        self.w.seek(SeekFrom::Start(end))?;

        if in_blockmap {
            let win = xml_escape(&rel.replace('/', "\\"));
            self.blockmap.push_str(&format!("<File Name=\"{win}\" Size=\"{read}\" LfhSize=\"{lfh}\">"));
            for (h, s) in &blocks {
                match s {
                    Some(s) => self.blockmap.push_str(&format!("<Block Hash=\"{h}\" Size=\"{s}\"/>")),
                    None => self.blockmap.push_str(&format!("<Block Hash=\"{h}\"/>")),
                }
            }
            self.blockmap.push_str("</File>");
        }
        self.entries.push(Entry { name, crc: crc.sum(), csize, usize: read, offset, method });
        Ok(())
    }

    /// The block map, the content types and the zip's central directory.
    pub fn finish(mut self) -> std::io::Result<W> {
        let mut bm = std::mem::take(&mut self.blockmap);
        bm.push_str("</BlockMap>");
        self.add_entry("AppxBlockMap.xml", &mut bm.as_bytes(), bm.len() as u64, true, false, &mut |_| {})?;
        let mut ct = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">");
        for (e, t) in &self.defaults {
            ct.push_str(&format!("<Default Extension=\"{}\" ContentType=\"{t}\"/>", xml_escape(e)));
        }
        let mut overrides = std::mem::take(&mut self.overrides);
        overrides.push(("/AppxBlockMap.xml".into(), "application/vnd.ms-appx.blockmap+xml"));
        for (p, t) in &overrides {
            ct.push_str(&format!("<Override PartName=\"{}\" ContentType=\"{t}\"/>", xml_escape(p)));
        }
        ct.push_str("</Types>");
        self.add_entry("[Content_Types].xml", &mut ct.as_bytes(), ct.len() as u64, true, false, &mut |_| {})?;

        let cd_start = self.w.stream_position()?;
        for e in &self.entries {
            let mut extra = Vec::new();
            if e.usize >= 0xFFFF_FFFF { extra.extend_from_slice(&e.usize.to_le_bytes()); }
            if e.csize >= 0xFFFF_FFFF { extra.extend_from_slice(&e.csize.to_le_bytes()); }
            if e.offset >= 0xFFFF_FFFF { extra.extend_from_slice(&e.offset.to_le_bytes()); }
            let z64 = !extra.is_empty();
            let mut h = Vec::with_capacity(46 + e.name.len() + 20);
            h.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            h.extend_from_slice(&45u16.to_le_bytes()); // made by
            h.extend_from_slice(&(if z64 { 45u16 } else { 20 }).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&e.method.to_le_bytes());
            h.extend_from_slice(&DOS_TIME.to_le_bytes());
            h.extend_from_slice(&DOS_DATE.to_le_bytes());
            h.extend_from_slice(&e.crc.to_le_bytes());
            h.extend_from_slice(&(e.csize.min(0xFFFF_FFFF) as u32).to_le_bytes());
            h.extend_from_slice(&(e.usize.min(0xFFFF_FFFF) as u32).to_le_bytes());
            h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            h.extend_from_slice(&(if z64 { extra.len() as u16 + 4 } else { 0 }).to_le_bytes());
            h.extend_from_slice(&[0; 6]); // comment length, disk, internal attributes
            h.extend_from_slice(&0u32.to_le_bytes()); // external attributes
            h.extend_from_slice(&(e.offset.min(0xFFFF_FFFF) as u32).to_le_bytes());
            h.extend_from_slice(&e.name);
            if z64 {
                h.extend_from_slice(&1u16.to_le_bytes());
                h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
                h.extend_from_slice(&extra);
            }
            self.w.write_all(&h)?;
        }
        let cd_end = self.w.stream_position()?;
        let (n, cd_size) = (self.entries.len() as u64, cd_end - cd_start);
        if n >= 0xFFFF || cd_start >= 0xFFFF_FFFF || cd_size >= 0xFFFF_FFFF {
            let mut z = Vec::new();
            z.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
            z.extend_from_slice(&44u64.to_le_bytes());
            z.extend_from_slice(&45u16.to_le_bytes());
            z.extend_from_slice(&45u16.to_le_bytes());
            z.extend_from_slice(&[0; 8]); // disk numbers
            z.extend_from_slice(&n.to_le_bytes());
            z.extend_from_slice(&n.to_le_bytes());
            z.extend_from_slice(&cd_size.to_le_bytes());
            z.extend_from_slice(&cd_start.to_le_bytes());
            z.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
            z.extend_from_slice(&0u32.to_le_bytes());
            z.extend_from_slice(&cd_end.to_le_bytes());
            z.extend_from_slice(&1u32.to_le_bytes());
            self.w.write_all(&z)?;
        }
        let mut e = Vec::new();
        e.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        e.extend_from_slice(&[0; 4]);
        e.extend_from_slice(&(n.min(0xFFFF) as u16).to_le_bytes());
        e.extend_from_slice(&(n.min(0xFFFF) as u16).to_le_bytes());
        e.extend_from_slice(&(cd_size.min(0xFFFF_FFFF) as u32).to_le_bytes());
        e.extend_from_slice(&(cd_start.min(0xFFFF_FFFF) as u32).to_le_bytes());
        e.extend_from_slice(&0u16.to_le_bytes());
        self.w.write_all(&e)?;
        Ok(self.w)
    }
}

/// One block deflated on its own (raw deflate, no references to earlier blocks), ending in a sync point, or the end of
/// the stream for the file's last block.
fn deflate_block(data: &[u8], last: bool) -> Vec<u8> {
    let mut c = Compress::new(Compression::new(6), false);
    let mut out = Vec::with_capacity(data.len() + data.len() / 8 + 64);
    let flush = if last { FlushCompress::Finish } else { FlushCompress::Full };
    loop {
        let consumed = c.total_in() as usize;
        if out.capacity() - out.len() < 64 {
            out.reserve(out.capacity().max(4096));
        }
        let status = c.compress_vec(&data[consumed..], &mut out, flush).expect("deflate");
        if c.total_in() as usize == data.len() {
            if last && status == flate2::Status::StreamEnd {
                break;
            }
            // a full flush is done once there's room left over after it
            if !last && out.len() < out.capacity() {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(part_name("Assets/My Logo [1].png"), "Assets/My%20Logo%20%5B1%5D.png");
    }

    #[test]
    fn package_round_trip() {
        let dir = std::env::temp_dir().join(format!("uwp-appx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pkg/Assets/Sub dir")).unwrap();
        std::fs::write(dir.join("pkg/AppxManifest.xml"), "<Package><Identity Name=\"A\" Version=\"1.0.0.0\"/></Package>").unwrap();
        std::fs::write(dir.join("pkg/AppxSignature.p7x"), "old").unwrap();
        let big: Vec<u8> = (0..BLOCK * 40 + 123).map(|i| (i % 251) as u8 ^ (i / 7000) as u8).collect();
        std::fs::write(dir.join("pkg/Assets/Sub dir/big.bin"), &big).unwrap();
        let exact: Vec<u8> = (0..BLOCK * 16 * 16).map(|i| (i % 13) as u8).collect();
        std::fs::write(dir.join("pkg/exact.dat"), &exact).unwrap();
        std::fs::write(dir.join("pkg/empty"), "").unwrap();
        let out = pack_to_vec(&dir.join("pkg")).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(&out)).unwrap();
        let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
        assert_eq!(names[0], "AppxManifest.xml");
        assert!(!names.iter().any(|n| n == "AppxSignature.p7x"));
        assert_eq!(names[names.len() - 1], "[Content_Types].xml");
        let mut read = |n: &str| { let mut v = Vec::new(); z.by_name(n).unwrap().read_to_end(&mut v).unwrap(); v };
        assert_eq!(read("Assets/Sub%20dir/big.bin"), big);
        assert_eq!(read("exact.dat"), exact);
        assert!(read("empty").is_empty());
        let bm = String::from_utf8(read("AppxBlockMap.xml")).unwrap();
        assert!(bm.contains("Name=\"Assets\\Sub dir\\big.bin\" Size=\"2621563\""));
        assert_eq!(bm.matches("<Block ").count(), 1 + 41 + 256);
        let ct = String::from_utf8(read("[Content_Types].xml")).unwrap();
        assert!(ct.contains("PartName=\"/empty\""));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
