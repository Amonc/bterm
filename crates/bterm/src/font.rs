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
    /// Installed, but for another version of bTerm (the map id differs).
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
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Fonts"));
    }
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
    if cfg!(windows) {
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        dirs.push(system.join("Fonts"));
        return dirs;
    }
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

/// Regular-style font files in `dir` that bTerm installed. On Windows the
/// file name carries the map id (an installed font file cannot be replaced
/// while a terminal has it open, so each version gets its own file).
fn regular_files(dir: &Path) -> Vec<PathBuf> {
    if cfg!(windows) {
        let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("BanglaTerminalMono-Regular") && n.ends_with(".ttf"))
            })
            .collect();
        found.sort();
        return found;
    }
    let path = dir.join(FONTS[0].0);
    if path.is_file() {
        vec![path]
    } else {
        Vec::new()
    }
}

pub fn status() -> Status {
    let want = ClusterMap::embedded().id();
    let mut stale = None;
    for path in search_dirs().iter().flat_map(|d| regular_files(d)) {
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
    #[cfg(windows)]
    if dir.is_none() {
        return windows::install();
    }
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
    #[cfg(windows)]
    return windows::uninstall();
    #[allow(unreachable_code)]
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
    if cfg!(any(target_os = "macos", windows)) {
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

/// Windows: per-user fonts (Windows 10 1809 and newer) live in
/// `%LOCALAPPDATA%\Microsoft\Windows\Fonts` and are registered under
/// `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts`.
#[cfg(windows)]
mod windows {
    use std::fs;
    use std::io;
    use std::path::PathBuf;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LPARAM, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{AddFontResourceW, RemoveFontResourceW};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_FONTCHANGE};

    use super::{decompress, user_font_dir, FONTS};
    use bterm_core::ClusterMap;

    const KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Registry value name for a font file, e.g. "Bangla Terminal Mono Bold (TrueType)".
    fn value_name(file: &str) -> String {
        if file.contains("Bold") {
            format!("{} Bold (TrueType)", super::FAMILY)
        } else {
            format!("{} (TrueType)", super::FAMILY)
        }
    }

    struct Key(HKEY);

    impl Key {
        fn open() -> io::Result<Key> {
            let mut key: HKEY = null_mut();
            // SAFETY: creating/opening a key under HKCU with valid strings.
            let rc = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    wide(KEY).as_ptr(),
                    0,
                    null_mut(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE | KEY_QUERY_VALUE,
                    null_mut(),
                    &mut key,
                    null_mut(),
                )
            };
            if rc != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(rc as i32));
            }
            Ok(Key(key))
        }

        fn get(&self, name: &str) -> Option<String> {
            let mut buf = vec![0u16; 1024];
            let mut len = (buf.len() * 2) as u32;
            let mut kind = 0u32;
            // SAFETY: buf is valid for len bytes.
            let rc = unsafe {
                RegQueryValueExW(self.0, wide(name).as_ptr(), null_mut(), &mut kind, buf.as_mut_ptr().cast(), &mut len)
            };
            if rc != ERROR_SUCCESS || kind != REG_SZ {
                return None;
            }
            let units = (len as usize / 2).min(buf.len());
            let s = String::from_utf16_lossy(&buf[..units]);
            Some(s.trim_end_matches('\0').to_string())
        }

        fn set(&self, name: &str, value: &str) -> io::Result<()> {
            let data = wide(value);
            // SAFETY: data is a NUL-terminated UTF-16 string of the given size.
            let rc = unsafe {
                RegSetValueExW(self.0, wide(name).as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32)
            };
            if rc != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(rc as i32));
            }
            Ok(())
        }

        fn delete(&self, name: &str) {
            // SAFETY: deleting a value of our own key.
            unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) };
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: closing a key we opened.
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn broadcast_font_change() {
        let mut result = 0usize;
        // SAFETY: a broadcast with no pointers in it.
        unsafe {
            SendMessageTimeoutW(HWND_BROADCAST, WM_FONTCHANGE, 0 as WPARAM, 0 as LPARAM, SMTO_ABORTIFHUNG, 1000, &mut result)
        };
    }

    /// Stop using an older font file and delete it if no program has it open.
    fn retire(path: &str) {
        // SAFETY: a NUL-terminated path.
        unsafe { RemoveFontResourceW(wide(path).as_ptr()) };
        let _ = fs::remove_file(path);
    }

    pub fn install() -> io::Result<Vec<PathBuf>> {
        let dir = user_font_dir().ok_or_else(|| io::Error::other("LOCALAPPDATA is not set"))?;
        fs::create_dir_all(&dir)?;
        let id = ClusterMap::embedded().id();
        let key = Key::open()?;
        let mut written = Vec::new();
        for (name, data) in FONTS {
            // BanglaTerminalMono-Regular.ttf -> BanglaTerminalMono-Regular-<map id>.ttf
            let file = name.replace(".ttf", &format!("-{id}.ttf"));
            let path = dir.join(&file);
            let path_str = path.to_string_lossy().into_owned();
            let value = value_name(name);
            if let Some(old) = key.get(&value) {
                if !old.eq_ignore_ascii_case(&path_str) {
                    retire(&old);
                }
            }
            if !path.is_file() {
                let tmp = dir.join(format!(".{file}.tmp"));
                fs::write(&tmp, decompress(data)?)?;
                fs::rename(&tmp, &path)?;
            }
            key.set(&value, &path_str)?;
            // SAFETY: a NUL-terminated path.
            unsafe { AddFontResourceW(wide(&path_str).as_ptr()) };
            written.push(path);
        }
        broadcast_font_change();
        Ok(written)
    }

    pub fn uninstall() -> io::Result<Vec<PathBuf>> {
        let key = Key::open()?;
        let mut removed = Vec::new();
        for (name, _) in FONTS {
            let value = value_name(name);
            if let Some(old) = key.get(&value) {
                retire(&old);
                key.delete(&value);
                removed.push(PathBuf::from(old));
            }
        }
        broadcast_font_change();
        Ok(removed)
    }
}
