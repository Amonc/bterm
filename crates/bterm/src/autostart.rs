//! `bterm autostart`: start bTerm in every new terminal by adding a small,
//! clearly marked block to the user's shell start-up file.

use std::io;
use std::path::{Path, PathBuf};

const BEGIN: &str = "# >>> bterm autostart >>>";
const END: &str = "# <<< bterm autostart <<<";

/// Exit code bTerm uses, when started from the block, to say "I could not
/// run": the shell then carries on as a normal shell instead of closing.
pub const FAILED: u8 = 97;
/// Set by the block for the bTerm it starts.
pub const MARKER: &str = "BTERM_AUTOSTARTED";

#[cfg_attr(windows, allow(dead_code))]
const POSIX_BLOCK: &str = r#"# Start bTerm in every new terminal. Turn off with: bterm autostart off
if [ -z "${BTERM:-}" ] && [ -z "${BTERM_NO_AUTOSTART:-}" ] && [ -t 0 ] && [ -t 1 ] && [ "${TERM:-dumb}" != dumb ]; then
  case $- in *i*)
    if command -v bterm >/dev/null 2>&1; then
      BTERM_AUTOSTARTED=1 bterm
      bterm_status=$?
      [ "$bterm_status" -eq 97 ] || exit "$bterm_status"
      unset bterm_status
    fi ;;
  esac
fi"#;

#[cfg_attr(windows, allow(dead_code))]
const FISH_BLOCK: &str = r#"# Start bTerm in every new terminal. Turn off with: bterm autostart off
if status is-interactive; and not set -q BTERM; and not set -q BTERM_NO_AUTOSTART; and isatty stdin; and isatty stdout; and test "$TERM" != dumb; and command -q bterm
    BTERM_AUTOSTARTED=1 bterm
    set -l bterm_status $status
    test $bterm_status -eq 97; or exit $bterm_status
end"#;

#[cfg_attr(unix, allow(dead_code))]
const POWERSHELL_BLOCK: &str = r#"# Start bTerm in every new terminal. Turn off with: bterm autostart off
if (-not $env:BTERM -and -not $env:BTERM_NO_AUTOSTART -and -not [Console]::IsInputRedirected -and
    -not [Console]::IsOutputRedirected -and (Get-Command bterm -ErrorAction SilentlyContinue)) {
    $env:BTERM_AUTOSTARTED = '1'
    bterm
    $bterm_status = $LASTEXITCODE
    Remove-Item Env:BTERM_AUTOSTARTED -ErrorAction SilentlyContinue
    if ($bterm_status -ne 97) { [Environment]::Exit($bterm_status) }
}"#;

/// The start-up file of the user's shell and the block that goes in it.
pub struct Target {
    pub shell: String,
    pub file: PathBuf,
    block: &'static str,
}

/// Windows: the PowerShell profile of the shell bTerm starts.
#[cfg(windows)]
pub fn target() -> Result<Target, String> {
    let shell_path = crate::sys::default_shell();
    let shell = std::path::Path::new(&shell_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if shell != "pwsh" && shell != "powershell" {
        return Err(format!(
            "autostart works with PowerShell, but bTerm starts {shell_path:?} here.\n\
             Set BTERM_SHELL=pwsh.exe (or powershell.exe), or start bTerm yourself with: bterm"
        ));
    }
    // Ask PowerShell where its profile is (Documents may be redirected).
    let out = std::process::Command::new(&shell_path)
        .args(["-NoLogo", "-NoProfile", "-Command", "$PROFILE.CurrentUserCurrentHost"])
        .output()
        .map_err(|e| format!("cannot run {shell_path}: {e}"))?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if path.is_empty() {
        return Err(format!("{shell_path} did not report its profile path"));
    }
    Ok(Target { shell, file: PathBuf::from(path), block: POWERSHELL_BLOCK })
}

#[cfg(unix)]
pub fn target() -> Result<Target, String> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from).ok_or("HOME is not set")?;
    let shell_path = std::env::var("SHELL").unwrap_or_default();
    let shell = shell_path.rsplit('/').next().unwrap_or("").to_string();
    let (file, block) = match shell.as_str() {
        "zsh" => {
            let dir = std::env::var_os("ZDOTDIR").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or(home);
            (dir.join(".zshrc"), POSIX_BLOCK)
        }
        // Terminals on macOS start login shells, and a login bash reads
        // .bash_profile rather than .bashrc.
        "bash" if cfg!(target_os = "macos") => (home.join(".bash_profile"), POSIX_BLOCK),
        "bash" => (home.join(".bashrc"), POSIX_BLOCK),
        "fish" => {
            let conf = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or(home.join(".config"));
            (conf.join("fish/conf.d/bterm.fish"), FISH_BLOCK)
        }
        _ => {
            return Err(format!(
                "autostart knows zsh, bash and fish, but your shell is {shell_path:?}.\nAdd this to its start-up file yourself:\n\n{POSIX_BLOCK}"
            ))
        }
    };
    Ok(Target { shell, file, block })
}

/// `text` without the bTerm block (and the blank line before it).
fn strip(text: &str) -> (String, bool) {
    let Some(start) = text.find(BEGIN) else { return (text.to_string(), false) };
    let Some(end_rel) = text[start..].find(END) else { return (text.to_string(), false) };
    let mut end = start + end_rel + END.len();
    if text[end..].starts_with('\n') {
        end += 1;
    }
    let mut head = text[..start].to_string();
    if head.ends_with("\n\n") {
        head.pop();
    }
    head.push_str(&text[end..]);
    (head, true)
}

pub fn is_on(file: &Path) -> bool {
    std::fs::read_to_string(file).is_ok_and(|t| strip(&t).1)
}

/// Add the block (replacing an older one). Returns false if nothing changed.
pub fn enable(t: &Target) -> io::Result<bool> {
    let old = match std::fs::read_to_string(&t.file) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let (mut new, _) = strip(&old);
    if !new.is_empty() && !new.ends_with('\n') {
        new.push('\n');
    }
    if !new.is_empty() {
        new.push('\n');
    }
    new.push_str(&format!("{BEGIN}\n{}\n{END}\n", t.block));
    if new == old {
        return Ok(false);
    }
    if let Some(dir) = t.file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&t.file, new)?;
    Ok(true)
}

/// Remove the block. Returns false if it was not there.
pub fn disable(t: &Target) -> io::Result<bool> {
    let old = match std::fs::read_to_string(&t.file) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let (new, found) = strip(&old);
    if !found {
        return Ok(false);
    }
    if new.trim().is_empty() && t.shell == "fish" {
        std::fs::remove_file(&t.file)?; // our own conf.d file
    } else {
        std::fs::write(&t.file, new)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_in(dir: &Path, block: &'static str) -> Target {
        Target { shell: "zsh".into(), file: dir.join("rc"), block }
    }

    #[test]
    fn on_off_round_trip_keeps_the_file() {
        let dir = std::env::temp_dir().join(format!("bterm-autostart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = target_in(&dir, POSIX_BLOCK);
        for original in ["", "export A=1\n", "export A=1", "a\n\nb\n\n"] {
            std::fs::write(&t.file, original).unwrap();
            assert!(enable(&t).unwrap());
            assert!(is_on(&t.file));
            assert!(!enable(&t).unwrap(), "second enable changes nothing");
            let text = std::fs::read_to_string(&t.file).unwrap();
            assert_eq!(text.matches(BEGIN).count(), 1);
            assert!(text.starts_with(original.trim_end_matches('\n')) || original.is_empty());
            assert!(disable(&t).unwrap());
            assert!(!is_on(&t.file));
            let back = std::fs::read_to_string(&t.file).unwrap();
            assert_eq!(back.trim_end(), original.trim_end());
            assert!(!disable(&t).unwrap());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
