//! The Bangla Terminal Mono font travels inside the binary, so the font a
//! user installs always matches the cluster map this build was compiled with.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bterm_core::ClusterMap;

pub const FAMILY: &str = "Bangla Terminal Mono";

static FONTS: &[(&str, &[u8])] = &[
    ("BanglaTerminalMono-Regular.ttf", include_bytes!("../assets/BanglaTerminalMono-Regular.ttf.br")),
    ("BanglaTerminalMono-Bold.ttf", include_bytes!("../assets/BanglaTerminalMono-Bold.ttf.br")),
];

/// State of the font on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Installed and built for the same map as this binary.
    Current(PathBuf),
    /// Installed, but for another version of bterm (the map id differs).
    Stale { path: PathBuf, found: String },
    Missing,
}

fn decompress(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() * 4);
    brotli_decompressor::BrotliDecompress(&mut io::Cursor::new(data), &mut out)?;
    Ok(out)
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// Where user fonts live on this platform.
pub fn user_font_dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return home().map(|h| h.join("Library/Fonts"));
    }
    if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
        return Some(PathBuf::from(x).join("fonts"));
    }
    home().map(|h| h.join(".local/share/fonts"))
}

/// Every directory a bterm font might have been installed to.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    dirs.extend(user_font_dir());
    if let Some(h) = home() {
        dirs.push(h.join(".fonts"));
    }
    if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/Library/Fonts"));
    } else {
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/share/fonts/truetype"));
    }
    dirs
}

/// The map id recorded in a font file's version string (`bterm-map <id>`).
fn map_id_of(path: &Path) -> Option<String> {
    let data = fs::read(path).ok()?;
    let needle = b"bterm-map ";
    let pos = data.windows(needle.len()).position(|w| w == needle)?;
    // The id is 12 hex digits; whatever follows it in the file is unrelated.
    let id: String = data[pos + needle.len()..]
        .iter()
        .take(12)
        .take_while(|b| b.is_ascii_hexdigit())
        .map(|&b| b as char)
        .collect();
    (!id.is_empty()).then_some(id)
}

pub fn status() -> Status {
    let want = ClusterMap::embedded().id();
    let mut stale = None;
    for dir in search_dirs() {
        let path = dir.join(FONTS[0].0);
        if !path.is_file() {
            continue;
        }
        match map_id_of(&path) {
            Some(id) if id == want => return Status::Current(path),
            Some(id) => stale = stale.or(Some(Status::Stale { path, found: id })),
            None => stale = stale.or(Some(Status::Stale { path, found: String::from("unknown") })),
        }
    }
    stale.unwrap_or(Status::Missing)
}

/// Write the fonts to `dir` (default: the user font directory).
pub fn install(dir: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    let dir = match dir {
        Some(d) => d.to_path_buf(),
        None => user_font_dir().ok_or_else(|| io::Error::other("cannot find a home directory; pass a directory"))?,
    };
    fs::create_dir_all(&dir)?;
    let mut written = Vec::new();
    for (name, data) in FONTS {
        let bytes = decompress(data)?;
        let path = dir.join(name);
        // Write next to the target and rename, so a terminal that has the old
        // file mapped never sees a half-written font.
        let tmp = dir.join(format!(".{name}.tmp"));
        fs::write(&tmp, &bytes)?;
        fs::rename(&tmp, &path)?;
        written.push(path);
    }
    refresh_font_cache();
    Ok(written)
}

/// Remove the fonts from the user font directory.
pub fn uninstall() -> io::Result<Vec<PathBuf>> {
    let mut removed = Vec::new();
    for dir in user_font_dir().into_iter().chain(home().map(|h| h.join(".fonts"))) {
        for (name, _) in FONTS {
            let path = dir.join(name);
            if path.is_file() {
                fs::remove_file(&path)?;
                removed.push(path);
            }
        }
    }
    refresh_font_cache();
    Ok(removed)
}

fn refresh_font_cache() {
    if cfg!(target_os = "macos") {
        return; // CoreText notices new files in ~/Library/Fonts on its own.
    }
    let _ = std::process::Command::new("fc-cache")
        .arg("-f")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Write the fonts somewhere without installing them (for packaging).
pub fn export(dir: &Path) -> io::Result<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let mut written = Vec::new();
    for (name, data) in FONTS {
        let path = dir.join(name);
        fs::write(&path, decompress(data)?)?;
        written.push(path);
    }
    Ok(written)
}
