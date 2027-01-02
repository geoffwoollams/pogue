//! Windows Store games in the library folders, which are installed without asking: an unpacked package folder with its
//! manifest (a Store app's, or a GDK game's as Windows installed it), or a package file that isn't encrypted. A framework
//! (a runtime that games depend on) isn't one of them. Everything here only reads.
use crate::install::{self, PackageInfo};
use std::path::Path;

/// Kept free on the disk beside what is copied: for the prefix and the framework packages.
pub const SPARE: u64 = 1 << 30;

pub struct Game {
    pub info: PackageInfo,
    /// What installing it puts on the disk (a folder that is linked where it is: nothing).
    pub copies: u64,
}

/// Whether a manifest is an app's, not only a resource pack's or a framework's.
fn names_an_app(manifest: &str) -> bool {
    let x = crate::manifest::strip_comments(manifest);
    x.contains("<Application ") || x.contains("<Application>")
}

/// What a zip's files take unpacked. (A bundle's packages are zips in it, which unpack to more.)
fn unpacked(file: &Path, bundle: bool) -> Option<u64> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(file).ok()?).ok()?;
    let mut all = 0u64;
    for i in 0..z.len() {
        all = all.saturating_add(z.by_index_raw(i).ok()?.size());
    }
    Some(if bundle { all.saturating_mul(2) } else { all })
}

fn file_manifest(file: &Path) -> Option<String> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::fs::File::open(file).ok()?).ok()?;
    let mut xml = String::new();
    z.by_name("AppxManifest.xml").ok()?.take(16 << 20).read_to_string(&mut xml).ok()?;
    Some(xml)
}

/// The Store game at `path`, if that is surely what it is.
pub fn look(path: &Path) -> Option<Game> {
    if path.is_file() {
        if !install::is_package_file(path) {
            return None;
        }
        let info = install::inspect_package_file(path).ok()?;
        let xap = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xap"));
        if info.framework || !info.bundle && !xap && !names_an_app(&file_manifest(path)?) {
            return None;
        }
        let copies = unpacked(path, info.bundle)?;
        return Some(Game { info, copies });
    }
    // as Windows keeps an installed GDK game: its Content folder
    let dir = install::gdk_content_dir(path).filter(|c| c != path && install::is_bundle_folder(c)).unwrap_or_else(|| path.to_path_buf());
    if install::is_gdk_folder(&dir) && install::gdk_encrypted(&dir) {
        return None;
    }
    let (info, copied) = if install::is_bundle_folder(&dir) {
        (install::inspect_bundle_folder(&dir)?, true)
    } else {
        let manifest = std::fs::read_to_string(dir.join("AppxManifest.xml")).ok()?;
        if !install::is_gdk_folder(&dir) && !names_an_app(&manifest) {
            return None;
        }
        (install::inspect_folder(&dir)?, false)
    };
    if info.framework {
        return None;
    }
    let copies = if copied { crate::saves::size_and_newest(&dir).0 } else { 0 };
    Some(Game { info, copies })
}

/// The path that `queue_setup` is given, for a game found at `path`.
pub fn source(path: &Path) -> std::path::PathBuf {
    install::gdk_content_dir(path).filter(|c| c != path && install::is_bundle_folder(c)).unwrap_or_else(|| path.to_path_buf())
}

/// Whether a folder is one package, by the names at its top, whatever their case.
pub fn is_package_folder(files: &[std::path::PathBuf], folders: &[std::path::PathBuf]) -> bool {
    let is = |p: &std::path::PathBuf, n: &str| p.file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(n));
    files.iter().any(|p| is(p, "AppxManifest.xml") || is(p, "MicrosoftGame.config") || is(p, "WMAppManifest.xml"))
        || folders.iter().any(|p| is(p, "AppxMetadata"))
}

/// The order they are tried in: of several builds of one game, the one for this computer first.
pub fn rank(path: &Path) -> u8 {
    let n = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    match () {
        _ if n.contains("_x64_") => 0,
        _ if n.contains("_x86_") => 2,
        _ if n.contains("_arm") => 3,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pogue-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const APP: &str = r#"<Package><Identity Name="Maker.Kites" Version="1.2.0.0"/><Applications><Application Id="G" Executable="k.exe"/></Applications></Package>"#;
    const LIBRARY: &str = r#"<Package><Identity Name="Maker.Runtime" Version="1.0.0.0"/><Properties><Framework>true</Framework></Properties></Package>"#;

    fn package(file: &Path, manifest: &str) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(file).unwrap());
        z.start_file("AppxManifest.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(manifest.as_bytes()).unwrap();
        z.finish().unwrap();
    }

    #[test]
    fn only_what_is_surely_a_store_game() {
        let d = dir("what");
        package(&d.join("kites.msix"), APP);
        package(&d.join("runtime.appx"), LIBRARY);
        package(&d.join("kites.eappx"), APP);
        std::fs::write(d.join("broken.appx"), "not a package").unwrap();
        let g = look(&d.join("kites.msix")).unwrap();
        assert_eq!((g.info.name.as_str(), g.info.version.as_str(), g.copies > 0), ("Maker.Kites", "1.2.0.0", true));
        assert!(look(&d.join("runtime.appx")).is_none() && look(&d.join("kites.eappx")).is_none() && look(&d.join("broken.appx")).is_none());
        // an unpacked folder is linked where it is
        std::fs::create_dir_all(d.join("kites")).unwrap();
        std::fs::write(d.join("kites/AppxManifest.xml"), APP).unwrap();
        assert_eq!(look(&d.join("kites")).unwrap().copies, 0);
        // a GDK game is copied, and an encrypted one isn't offered to it
        let gdk = d.join("gdk");
        std::fs::create_dir_all(&gdk).unwrap();
        std::fs::write(gdk.join("MicrosoftGame.config"), r#"<Game><Identity Name="Maker.Boats" Version="2.0.0.0"/><ExecutableList><Executable Name="b.exe"/></ExecutableList></Game>"#).unwrap();
        std::fs::write(gdk.join("b.exe"), "MZ and more").unwrap();
        assert_eq!(look(&gdk).map(|g| (g.info.name, g.copies > 0)), Some(("Maker.Boats".into(), true)));
        std::fs::write(gdk.join("b.exe"), "scrambled").unwrap();
        assert!(look(&gdk).is_none());
        // a folder of other things
        std::fs::create_dir_all(d.join("plain")).unwrap();
        std::fs::write(d.join("plain/game.exe"), "MZ").unwrap();
        assert!(look(&d.join("plain")).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn this_computer_first() {
        let mut all = ["a_arm_.appx", "a_x86_.appx", "a.appxbundle", "a_x64_.appx"].map(PathBuf::from);
        all.sort_by_key(|p| rank(p));
        assert_eq!(all.map(|p| p.to_string_lossy().to_string()), ["a_x64_.appx", "a.appxbundle", "a_x86_.appx", "a_arm_.appx"]);
    }
}
