//! The AppImage of a standalone export: AppImage's own runtime (appimage/runtime-x86_64 or -aarch64, from
//! github.com/AppImage/type2-runtime release 20251108: the one for the Wine in it) followed by a squashfs image of the finished export folder, made
//! here (backhand), so neither appimagetool nor mksquashfs is needed.
//!
//! The image is read-only when it runs, so AppRun (appimage/AppRun.sh) keeps the prefix, game.conf and logs in a folder
//! beside the AppImage and links the game's files into that prefix from the mounted image.
use crate::jobs::Ctx;
use crate::util;
use backhand::compression::Compressor;
use backhand::{FilesystemCompressor, FilesystemWriter, NodeHeader};
use std::cell::Cell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[cfg(not(target_arch = "aarch64"))]
const RUNTIME: &[u8] = include_bytes!("appimage/runtime-x86_64");
#[cfg(target_arch = "aarch64")]
const RUNTIME: &[u8] = include_bytes!("appimage/runtime-aarch64");
const RUNTIME_LICENSE: &str = include_str!("appimage/LICENSE.type2-runtime");
const APPRUN: &str = include_str!("appimage/AppRun.sh");

/// What the image says about the game.
pub struct Meta<'a> {
    pub title: &'a str,
    pub package: &'a str,
    /// The wine-pogue version and the time of the export: AppRun renews the Windows folder of a prefix laid out from
    /// another export.
    pub stamp: &'a str,
}

/// The files an AppImage has beside a folder export's: AppRun, its desktop entry and icon.
pub fn add_app_dir_files(dir: &Path, meta: &Meta) -> std::io::Result<()> {
    let run = dir.join("AppRun");
    std::fs::write(&run, APPRUN)?;
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(dir.join(".pogue-appimage"), format!("PACKAGE={}\nSTAMP={}\n", util::shell_quote(meta.package), util::shell_quote(meta.stamp)))?;
    std::fs::write(dir.join("LICENSE.appimage-runtime"), RUNTIME_LICENSE)?;
    let title: String = meta.title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut desktop = format!("[Desktop Entry]\nType=Application\nName={}\nExec=AppRun\nTerminal=false\nCategories=Game;\n", title.replace('\\', "\\\\"));
    let icon = dir.join("icon.png");
    if icon.is_file() {
        std::fs::copy(&icon, dir.join(format!("{}.png", meta.package)))?;
        std::fs::copy(&icon, dir.join(".DirIcon"))?;
        desktop += &format!("Icon={}\n", meta.package);
    }
    std::fs::write(dir.join(format!("{}.desktop", meta.package)), desktop)
}

/// A file read into the image: opened only when its turn comes (a game has more files than may be open at once), and
/// counted for the progress bar.
struct Source<'a> {
    path: PathBuf,
    file: Option<std::fs::File>,
    /// Read to its end: the writer asks again after that, which mustn't start the file over.
    ended: bool,
    done: Rc<Cell<u64>>,
    reported: Rc<Cell<u64>>,
    total: u64,
    ctx: &'a Ctx,
}

impl Read for Source<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.ended {
            return Ok(0);
        }
        if self.file.is_none() {
            self.file = Some(std::fs::File::open(&self.path)?);
        }
        let n = self.file.as_mut().map_or(Ok(0), |f| f.read(buf))?;
        if n == 0 && !buf.is_empty() {
            (self.file, self.ended) = (None, true);
            return Ok(0);
        }
        self.done.set(self.done.get() + n as u64);
        if self.total > 0 && (self.done.get() - self.reported.get() > 32 << 20 || self.done.get() >= self.total) {
            self.reported.set(self.done.get());
            self.ctx.progress(Some((self.done.get() as f64 / self.total as f64).min(1.0) as f32));
        }
        Ok(n)
    }
}

/// `dir` (with no symlinks in it) as an AppImage at `dest`. `total` is the size of its files, for the progress bar.
pub fn write(ctx: &Ctx, dir: &Path, dest: &Path, total: u64) -> Result<(), String> {
    let fail = |e: String| t!("couldn't make the AppImage: {e}", e);
    let mut fs = FilesystemWriter::default();
    // zstd at its low default level: games' data is mostly compressed already, and it unpacks fast while they play
    let compressor = FilesystemCompressor::new(Compressor::Zstd, None).map_err(|e| fail(e.to_string()))?;
    fs.set_compressor(compressor);
    fs.set_current_time();
    fs.set_root_mode(0o755);
    fs.set_only_root_id();
    // never: backhand 0.25.1 takes files that start with the same block for the same file (image_reads_back catches it)
    fs.set_no_duplicate_files(false);

    let (done, reported) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let mut entries = std::fs::read_dir(dir.join(&rel))
            .and_then(|r| r.collect::<std::io::Result<Vec<_>>>())
            .map_err(|e| fail(format!("{}: {e}", dir.join(&rel).display())))?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let rel = rel.join(e.file_name());
            let meta = e.metadata().map_err(|e| fail(format!("{}: {e}", dir.join(&rel).display())))?;
            let mode = (meta.permissions().mode() & 0o777) as u16;
            let header = |mode| NodeHeader::new(mode, 0, 0, 0);
            if meta.is_dir() {
                fs.push_dir(&rel, header(mode | 0o755)).map_err(|e| fail(e.to_string()))?;
                stack.push(rel);
            } else if meta.is_file() {
                let source = Source { path: e.path(), file: None, ended: false, done: done.clone(), reported: reported.clone(), total, ctx };
                fs.push_file(source, &rel, header(mode | 0o444)).map_err(|e| fail(e.to_string()))?;
            }
        }
    }

    let part = dest.with_extension("AppImage.part");
    let result = (|| -> Result<(), String> {
        let mut out = std::fs::File::create(&part).map_err(|e| fail(e.to_string()))?;
        out.write_all(RUNTIME).map_err(|e| fail(e.to_string()))?;
        out.seek(SeekFrom::Start(RUNTIME.len() as u64)).map_err(|e| fail(e.to_string()))?;
        fs.write_with_offset(&mut out, RUNTIME.len() as u64).map_err(|e| fail(e.to_string()))?;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755)).map_err(|e| fail(e.to_string()))?;
        std::fs::rename(&part, dest).map_err(|e| fail(e.to_string()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_reads_back() {
        let root = std::env::temp_dir().join(format!("appimage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("dir");
        std::fs::create_dir_all(dir.join("prefix/drive_c/empty")).unwrap();
        // empty, under one block, exactly one, and several with a tail: the writer reads each differently
        let sizes = [0usize, 5, 128 << 10, (128 << 10) * 3 + 17];
        let data = |n: usize| (0..n).map(|i| (i % 251) as u8).collect::<Vec<u8>>();
        for n in sizes {
            std::fs::write(dir.join(format!("prefix/drive_c/f{n}")), data(n)).unwrap();
        }
        std::fs::write(dir.join("AppRun"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(dir.join("AppRun"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let dest = root.join("Game.AppImage");
        let (tx, _rx) = std::sync::mpsc::channel();
        write(&Ctx::for_test(tx), &dir, &dest, sizes.iter().sum::<usize>() as u64).unwrap();

        assert_eq!(crate::arch::Arch::of_program(&dest), Some(crate::arch::Arch::HERE));
        let file = std::io::BufReader::new(std::fs::File::open(&dest).unwrap());
        let fs = backhand::FilesystemReader::from_reader_with_offset(file, RUNTIME.len() as u64).unwrap();
        let mut seen = 0;
        for node in fs.files() {
            if let backhand::InnerNode::File(f) = &node.inner {
                let mut got = Vec::new();
                fs.file(f).reader().read_to_end(&mut got).unwrap();
                let path = node.fullpath.strip_prefix("/").unwrap();
                let want = std::fs::read(dir.join(path)).unwrap();
                assert!(got == want, "{}: {} bytes read back, not {}", path.display(), got.len(), want.len());
                seen += 1;
                if path == Path::new("AppRun") {
                    assert_eq!(node.header.permissions & 0o755, 0o755);
                }
            }
        }
        assert_eq!(seen, sizes.len() + 1);
        assert!(!root.join("Game.AppImage.part").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
