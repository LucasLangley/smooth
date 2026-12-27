//! Smooth Apps, a set of small programs that can stand in for those that come with Windows. Where one of
//! them is installed the shell opens it instead; where it is not, everything stays as it is.
use crate::util;
use std::path::PathBuf;

/// (what Windows knows its own program by, ours)
const PAIRS: [(&str, &str); 11] = [
    ("Microsoft.Windows.Explorer", FILES),
    ("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", SETTINGS),
    ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Smooth Calc.exe"),
    ("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Smooth Notes.exe"),
    ("Microsoft.Paint_8wekyb3d8bbwe!App", "Smooth Paint.exe"),
    ("Microsoft.WindowsAlarms_8wekyb3d8bbwe!App", "Smooth Clock.exe"),
    ("Microsoft.ScreenSketch_8wekyb3d8bbwe!App", SNIP),
    ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "Smooth Play.exe"),
    ("Microsoft.WindowsSoundRecorder_8wekyb3d8bbwe!App", "Smooth Voice.exe"),
    ("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Smooth Terminal.exe"),
    ("Microsoft.Windows.Photos_8wekyb3d8bbwe!App", "Smooth Photos.exe"),
];
/// Pages of the Windows settings that ours has too. The others still open in Windows.
const PAGES: [(&str, &str); 12] = [
    ("", ""),
    ("display", "tela"),
    ("sound", "som"),
    ("bluetooth", "rede"),
    ("network", "rede"),
    ("network-status", "rede"),
    ("network-wifi", "rede"),
    ("personalization-background", "aparencia"),
    ("appsfeatures", "programas"),
    ("startupapps", "inicializacao"),
    ("powersleep", "energia"),
    ("mousetouchpad", "mouse"),
];
const FILES: &str = "Smooth Files.exe";
const SETTINGS: &str = "Smooth Settings.exe";
const SNIP: &str = "Smooth Snip.exe";
const TASKS: &str = "Smooth Tasks.exe";
const EMOJI: &str = "Smooth Emoji.exe";
/// What Win+. asks for. Windows has no name of its own for it that could be started.
pub const EMOJIS: &str = "smooth-emoji:";

/// Which program of ours to start for this, and with what.
fn choose(target: &str) -> Option<(&'static str, &'static str)> {
    if let Some(page) = target.strip_prefix("ms-settings:") {
        return PAGES.iter().find(|p| p.0 == page).map(|p| (SETTINGS, p.1));
    }
    if target == EMOJIS {
        return Some((EMOJI, ""));
    }
    if target.starts_with("ms-screenclip:") {
        return Some((SNIP, "--agora"));
    }
    if let Some(p) = PAIRS.iter().find(|p| p.0.eq_ignore_ascii_case(target)) {
        return Some((p.1, ""));
    }
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    let t = target.to_lowercase();
    let own = |name: &str| t == name || !windows.is_empty() && (t == format!("{windows}\\{name}") || t == format!("{windows}\\system32\\{name}"));
    if own("explorer.exe") {
        Some((FILES, ""))
    } else if own("taskmgr.exe") {
        Some((TASKS, ""))
    } else {
        None
    }
}
fn installed(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Programs\Smooth Apps").join(name);
    p.is_file().then_some(p)
}
/// The shortcuts of Windows we have a program for: files, settings, screenshot, tasks, emoji.
pub fn keys() -> [bool; 5] {
    [FILES, SETTINGS, SNIP, TASKS, EMOJI].map(|n| installed(n).is_some())
}
/// Start ours in place of what Windows would open. False if there is none.
pub fn start(target: &str) -> bool {
    choose(target).and_then(|(name, args)| Some((installed(name)?, args))).is_some_and(|(p, args)| util::run(&p.to_string_lossy(), args, false))
}
/// Show a file selected in its folder. False if our files program is not there.
pub fn reveal(path: &str) -> bool {
    installed(FILES).is_some_and(|p| util::run(&p.to_string_lossy(), &format!("\"{path}\""), false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_it_can_replace() {
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(choose("explorer.exe"), Some((FILES, "")));
        assert_eq!(choose(&format!("{root}\\explorer.exe")), Some((FILES, "")));
        assert_eq!(choose("microsoft.windows.explorer"), Some((FILES, "")));
        assert_eq!(choose(&format!("{root}\\System32\\Taskmgr.exe")), Some((TASKS, "")));
        assert_eq!(choose("ms-settings:"), Some((SETTINGS, "")));
        assert_eq!(choose("ms-settings:sound"), Some((SETTINGS, "som")));
        assert_eq!(choose("ms-screenclip:"), Some((SNIP, "--agora")));
        assert_eq!(choose(EMOJIS), Some((EMOJI, "")));
    }
    #[test]
    fn leaves_the_rest_to_windows() {
        for t in ["", "ms-settings:windowsupdate", "ms-settings:personalization-colors", r"C:\Games\explorer.exe", "https://example.com/explorer.exe", "notepad.exe", "ms-gamebar:"] {
            assert_eq!(choose(t), None, "{t}");
        }
    }
}
