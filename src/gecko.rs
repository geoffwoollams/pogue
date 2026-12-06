//! Games that show web pages inside them (web views: WebView, WebView2, the casual games' ads) need Wine Gecko, which
//! only the wine-pogue-runner-gecko runner has. A game that would use one is offered that runner, once.
use crate::apps::App;
use std::io::Read;
use std::path::Path;

/// Microsoft's casual games, whose ads (and Solitaire's events and daily challenges pages) are web views.
pub const CASUAL_GAMES: [&str; 6] = [
    "Microsoft.MicrosoftMahjong",
    "Microsoft.MicrosoftSolitaireCollection",
    "Microsoft.MicrosoftMinesweeper",
    "Microsoft.MicrosoftSudoku",
    "Microsoft.MicrosoftJigsaw",
    "Microsoft.Studios.Wordament",
];

/// The key the answer is kept under: a new version is looked at again.
pub fn key(app: &App) -> String {
    format!("{}@{}", app.name, app.version.clone().unwrap_or_default())
}

/// Would this game use a web view? One of the casual games, a dependency on the WebView2 framework, or a WinRT metadata
/// file (.winmd) or XAML page (.xaml, or compiled: .xbf) of its own that names WebView or WebView2.
pub fn uses_web_views(app: &App) -> bool {
    if CASUAL_GAMES.contains(&app.name.as_str()) {
        return true;
    }
    if app.dependencies.iter().any(|d| d.starts_with("Microsoft.Web.WebView2")) {
        return true;
    }
    let dir = app.source.clone().filter(|s| s.is_dir()).unwrap_or_else(|| app.app_dir.clone());
    let mut budget = 20_000usize;
    scan(&dir, 8, &mut budget)
}

fn scan(dir: &Path, depth: usize, budget: &mut usize) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        let Ok(t) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().to_lowercase();
        if t.is_dir() {
            // framework packages a game carries are runtimes, not the game's pages
            if name != "redist" {
                subdirs.push(e.path());
            }
        } else if t.is_file() && (name.ends_with(".winmd") || name.ends_with(".xbf") || name.ends_with(".xaml")) && mentions_web_view(&e.path()) {
            return true;
        }
    }
    depth > 0 && subdirs.iter().any(|d| scan(d, depth - 1, budget))
}

/// "WebView" (which WebView2 starts with) in a file, as ASCII/UTF-8 or as UTF-16 (the string table of a compiled XAML
/// page). Only the first 64 MB are read.
fn mentions_web_view(p: &Path) -> bool {
    let Ok(f) = std::fs::File::open(p) else { return false };
    let mut data = Vec::new();
    if f.take(64 << 20).read_to_end(&mut data).is_err() {
        return false;
    }
    contains_web_view(&data)
}

fn contains_web_view(data: &[u8]) -> bool {
    const ASCII: &[u8] = b"WebView";
    const UTF16: &[u8] = b"W\0e\0b\0V\0i\0e\0w\0";
    data.windows(ASCII.len()).any(|w| w == ASCII) || data.windows(UTF16.len()).any(|w| w == UTF16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_web_views() {
        assert!(contains_web_view(b"<Grid><WebView x:Name=\"Ad\"/></Grid>"));
        assert!(contains_web_view(b"..W\0e\0b\0V\0i\0e\0w\x002\0.."));
        assert!(!contains_web_view(b"<Grid><TextBlock/></Grid>"));
        let dir = std::env::temp_dir().join(format!("gecko-scan-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Pages")).unwrap();
        std::fs::create_dir_all(dir.join("redist")).unwrap();
        std::fs::write(dir.join("redist/x.winmd"), b"WebView").unwrap();
        let app = App { name: "Some.Game".into(), source: Some(dir.clone()), ..Default::default() };
        assert!(!uses_web_views(&app));
        std::fs::write(dir.join("Pages/Main.xbf"), b"W\0e\0b\0V\0i\0e\0w\0").unwrap();
        assert!(uses_web_views(&app));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(uses_web_views(&App { name: "Microsoft.MicrosoftJigsaw".into(), ..Default::default() }));
        assert!(uses_web_views(&App { name: "X".into(), dependencies: vec!["Microsoft.Web.WebView2".into()], ..Default::default() }));
    }
}
