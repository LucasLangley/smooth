//! Smooth Apps, a set of small programs that can stand in for those that come with Windows. Where one of
//! them is installed the shell opens it instead; where it is not, everything stays as it is.
use crate::util;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_NONE, ASSOCSTR, ASSOCSTR_APPID, ASSOCSTR_EXECUTABLE};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, RegisterWindowMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG};

/// (what Windows knows its own program by, ours)
const PAIRS: [(&str, &str); 17] = [
    ("Microsoft.Windows.Explorer", FILES),
    ("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", SETTINGS),
    ("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Smooth Calc.exe"),
    ("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Smooth Notes.exe"),
    ("Microsoft.Paint_8wekyb3d8bbwe!App", PAINT),
    ("Microsoft.WindowsAlarms_8wekyb3d8bbwe!App", "Smooth Clock.exe"),
    ("Microsoft.ScreenSketch_8wekyb3d8bbwe!App", SNIP),
    ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "Smooth Play.exe"),
    ("Microsoft.WindowsSoundRecorder_8wekyb3d8bbwe!App", "Smooth Voice.exe"),
    ("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Smooth Terminal.exe"),
    ("Microsoft.Windows.Photos_8wekyb3d8bbwe!App", "Smooth Photos.exe"),
    ("Microsoft.WindowsCamera_8wekyb3d8bbwe!App", "Smooth Camera.exe"),
    ("Microsoft.BingWeather_8wekyb3d8bbwe!App", "Smooth Weather.exe"),
    ("Microsoft.MicrosoftStickyNotes_8wekyb3d8bbwe!App", "Smooth Sticky.exe"),
    ("Microsoft.Todos_8wekyb3d8bbwe!App", "Smooth Todo.exe"),
    ("Microsoft.Windows.Shell.RunDialog", RUN),
    ("Microsoft.SecHealthUI_8wekyb3d8bbwe!SecHealthUI", GUARD),
];
/// (a tool in the folders of Windows, ours, what to start it with)
const TOOLS: [(&str, &str, &str); 16] = [
    ("explorer.exe", FILES, ""),
    ("taskmgr.exe", TASKS, ""),
    ("regedit.exe", "Smooth Registry.exe", ""),
    ("cleanmgr.exe", "Smooth Clean.exe", ""),
    ("dfrgui.exe", "Smooth Drives.exe", ""),
    ("wfs.exe", "Smooth Scan.exe", ""),
    ("magnify.exe", LENS, ""),
    ("osk.exe", "Smooth Keys.exe", ""),
    ("charmap.exe", "Smooth Fonts.exe", "--caracteres"),
    ("sndvol.exe", MIXER, ""),
    ("write.exe", WRITE, ""),
    ("wordpad.exe", WRITE, ""),
    ("msinfo32.exe", MANAGE, "--pc"),
    ("services.msc", MANAGE, "--servicos"),
    ("eventvwr.exe", MANAGE, "--eventos"),
    ("eventvwr.msc", MANAGE, "--eventos"),
];
/// How Windows writes its own folders in the names of apps: System32, and the one above it.
const PLACES: [&str; 2] = ["{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}", "{f38bf404-1d43-42f2-9305-67de0b28fc23}"];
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
const PAINT: &str = "Smooth Paint.exe";
const FIND: &str = "Smooth Find.exe";
const MIXER: &str = "Smooth Mixer.exe";
const WRITE: &str = "Smooth Write.exe";
const PEOPLE: &str = "Smooth People.exe";
const RUN: &str = "Smooth Run.exe";
const LENS: &str = "Smooth Lens.exe";
const GUARD: &str = "Smooth Guard.exe";
const NIGHT: &str = "Smooth Night.exe";
const MANAGE: &str = "Smooth Manage.exe";
const BIN: &str = "Smooth Bin.exe";
/// What Win+R, Win+Plus and Win+Minus ask for.
pub const RUNS: &str = "Microsoft.Windows.Shell.RunDialog";
pub const LARGER: &str = "smooth-lens:more";
pub const SMALLER: &str = "smooth-lens:less";
/// This and what to look for: a search of every file on the computer.
pub const FINDING: &str = "smooth-find:";
/// What Win+. asks for. Windows has no name of its own for it that could be started.
pub const EMOJIS: &str = "smooth-emoji:";

/// Which program of ours to start for this, and with what.
fn choose(target: &str) -> Option<(&'static str, &'static str)> {
    if let Some(page) = target.strip_prefix("ms-settings:") {
        if page == "apps-volume" {
            return Some((MIXER, ""));
        }
        if page == "nightlight" {
            return Some((NIGHT, ""));
        }
        return PAGES.iter().find(|p| p.0 == page).map(|p| (SETTINGS, p.1));
    }
    match target {
        "windowsdefender:" => return Some((GUARD, "")),
        EMOJIS => return Some((EMOJI, "")),
        LARGER => return Some((LENS, "--mais")),
        SMALLER => return Some((LENS, "--menos")),
        _ => {}
    }
    if target.starts_with("ms-screenclip:") {
        return Some((SNIP, "--agora"));
    }
    if let Some(p) = PAIRS.iter().find(|p| p.0.eq_ignore_ascii_case(target)) {
        return Some((p.1, ""));
    }
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    let t = target.to_lowercase();
    match t.as_str() {
        "shell:mycomputerfolder" => return Some((FILES, "")),
        "shell:recyclebinfolder" => return Some((BIN, "")),
        _ => {}
    }
    let (place, name) = t.rsplit_once('\\').unwrap_or(("", &t));
    let own = place.is_empty() || PLACES.contains(&place) || !windows.is_empty() && (place == windows || place == format!("{windows}\\system32"));
    TOOLS.iter().find(|x| own && x.0 == name).map(|x| (x.1, x.2))
}
/// What Windows would open a file of this kind with, if that is a program of its own we have one for. What somebody chose
/// themselves stays.
fn opener(app: &str, exe: &str, ext: &str) -> Option<&'static str> {
    if let Some(p) = PAIRS.iter().find(|p| p.0.eq_ignore_ascii_case(app)) {
        return Some(p.1);
    }
    match exe.to_lowercase().rsplit('\\').next()? {
        "notepad.exe" => Some("Smooth Notes.exe"),
        "wordpad.exe" => Some(WRITE),
        // Nothing opens it: Windows would ask what to use.
        "openwith.exe" | "" if app.is_empty() => match ext.to_lowercase().as_str() {
            "rtf" | "docx" => Some(WRITE),
            "vcf" => Some(PEOPLE),
            "ics" => Some("Smooth Calendar.exe"),
            _ => None,
        },
        "mspaint.exe" => Some(PAINT),
        "wmplayer.exe" => Some("Smooth Play.exe"),
        // The browser that comes with Windows reads PDF for those who never chose anything.
        "msedge.exe" if ext.eq_ignore_ascii_case("pdf") => Some("Smooth PDF.exe"),
        _ => None,
    }
}
fn file(path: &str) -> Option<PathBuf> {
    let p = Path::new(path);
    let ext = p.extension()?.to_str()?;
    if !p.is_absolute() || !p.is_file() {
        return None;
    }
    let ask = |what: ASSOCSTR| {
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let r = unsafe { AssocQueryStringW(ASSOCF_NONE, what, &HSTRING::from(format!(".{ext}")), windows::core::w!("open"), Some(PWSTR(b.as_mut_ptr())), &mut n) };
        if r.is_ok() { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]) } else { String::new() }
    };
    installed(opener(&ask(ASSOCSTR_APPID), &ask(ASSOCSTR_EXECUTABLE), ext)?)
}
/// Open a picture to draw on it. False if our program for that is not there.
pub fn draw(path: &str) -> bool {
    installed(PAINT).is_some_and(|p| util::run(&p.to_string_lossy(), &format!("\"{path}\""), false))
}
fn installed(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Programs\Smooth Apps").join(name);
    p.is_file().then_some(p)
}
/// The shortcuts of Windows we have a program for: files, settings, screenshot, tasks, emoji, Print Screen, unless the user
/// told Windows that this key is only for copying, run, and the magnifier.
pub fn keys() -> [bool; 8] {
    let [a, b, snip, c, d, run, lens] = [FILES, SETTINGS, SNIP, TASKS, EMOJI, RUN, LENS].map(|n| installed(n).is_some());
    let print = util::reg_u32(windows::Win32::System::Registry::HKEY_CURRENT_USER, r"Control Panel\Keyboard", "PrintScreenKeyForSnippingEnabled") != Some(0);
    [a, b, snip, c, d, snip && print, run, lens]
}
/// Is there a program of ours that knows every file?
pub fn finds() -> bool {
    installed(FIND).is_some()
}
/// Start ours in place of what Windows would open. False if there is none.
pub fn start(target: &str) -> bool {
    if let Some(q) = target.strip_prefix(FINDING) {
        return installed(FIND).is_some_and(|p| util::run(&p.to_string_lossy(), &format!("\"{}\"", q.replace('"', "")), false));
    }
    if let Some(p) = file(target) {
        return util::run(&p.to_string_lossy(), &format!("\"{target}\""), false);
    }
    choose(target).and_then(|(name, args)| Some((installed(name)?, args))).is_some_and(|(p, args)| util::run(&p.to_string_lossy(), args, false))
}
/// Show a file selected in its folder. False if our files program is not there.
pub fn reveal(path: &str) -> bool {
    installed(FILES).is_some_and(|p| util::run(&p.to_string_lossy(), &format!("\"{path}\""), false))
}

const MUSIC: &str = "Smooth Music.exe";
/// What Smooth Music understands and answers. Nothing: how loud is it? Else, set it. A volume goes as hundredths, one more so
/// that nothing is something, and a thousand more if muted. An older Smooth Music does not answer.
const DIAL: &str = "SmoothMusicVolume";
fn dial(app: &str, say: usize) -> Option<usize> {
    if !app.eq_ignore_ascii_case(MUSIC) {
        return None;
    }
    unsafe {
        let h = FindWindowW(&HSTRING::from("SmoothMusic"), None).ok()?;
        let mut r = 0;
        SendMessageTimeoutW(h, RegisterWindowMessageW(&HSTRING::from(DIAL)), WPARAM(say), LPARAM(0), SMTO_ABORTIFHUNG, 300, Some(&mut r));
        Some(r).filter(|r| *r != 0)
    }
}
fn packed(volume: f32, muted: bool) -> usize {
    (volume.clamp(0.0, 1.0) * 100.0).round() as usize + 1 + if muted { 1000 } else { 0 }
}
fn unpacked(r: usize) -> (f32, bool) {
    ((r % 1000).saturating_sub(1).min(100) as f32 / 100.0, r > 1000)
}
/// How loud Smooth Music is, if that is the player. Its sound comes from another program, so the mixer does not know.
pub(crate) fn music_volume(app: &str) -> Option<(f32, bool)> {
    dial(app, 0).map(unpacked)
}
pub(crate) fn set_music_volume(app: &str, volume: f32, muted: bool) -> bool {
    dial(app, packed(volume, muted)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_survives_the_way() {
        for v in [(0.0, false), (0.37, true), (1.0, false), (1.0, true), (0.0, true)] {
            assert_eq!(unpacked(packed(v.0, v.1)), v);
        }
        assert!(dial("Spotify.exe", 0).is_none());
    }

    #[test]
    fn knows_what_it_can_replace() {
        let root = std::env::var("SystemRoot").unwrap();
        assert_eq!(choose("explorer.exe"), Some((FILES, "")));
        assert_eq!(choose(&format!("{root}\\explorer.exe")), Some((FILES, "")));
        assert_eq!(choose("microsoft.windows.explorer"), Some((FILES, "")));
        assert_eq!(choose(&format!("{root}\\System32\\Taskmgr.exe")), Some((TASKS, "")));
        assert_eq!(choose("ms-settings:"), Some((SETTINGS, "")));
        assert_eq!(choose("ms-settings:sound"), Some((SETTINGS, "som")));
        assert_eq!(choose("ms-settings:apps-volume"), Some((MIXER, "")));
        assert_eq!(choose("ms-settings:nightlight"), Some((NIGHT, "")));
        assert_eq!(choose("windowsdefender:"), Some((GUARD, "")));
        assert_eq!(choose("ms-screenclip:"), Some((SNIP, "--agora")));
        assert_eq!(choose(EMOJIS), Some((EMOJI, "")));
        assert_eq!(choose("shell:MyComputerFolder"), Some((FILES, "")));
        assert_eq!(choose("shell:RecycleBinFolder"), Some((BIN, "")));
        assert_eq!(choose(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\services.msc"), Some((MANAGE, "--servicos")));
        assert_eq!(choose(r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\regedit.exe"), Some(("Smooth Registry.exe", "")));
        assert_eq!(choose(RUNS), Some((RUN, "")));
        assert_eq!(choose(SMALLER), Some((LENS, "--menos")));
    }
    #[test]
    fn opens_files_in_place_of_windows_only() {
        assert_eq!(opener("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "", "txt"), Some("Smooth Notes.exe"));
        assert_eq!(opener("", r"C:\Windows\System32\NOTEPAD.EXE", "ini"), Some("Smooth Notes.exe"));
        assert_eq!(opener("", r"C:\Edge\msedge.exe", "pdf"), Some("Smooth PDF.exe"));
        assert_eq!(opener("", r"C:\Edge\msedge.exe", "html"), None);
        assert_eq!(opener("", r"C:\Code\code.exe", "txt"), None);
        assert_eq!(opener("", "", "txt"), None);
        assert_eq!(opener("", r"C:\Windows\System32\OpenWith.exe", "rtf"), Some(WRITE));
        assert_eq!(opener("", r"C:\Office\WINWORD.EXE", "docx"), None);
        assert_eq!(opener("Other.Editor!App", "", "docx"), None);
        assert_eq!(file("https://example.com/a.txt"), None);
        assert_eq!(file(&std::env::var("SystemRoot").unwrap()), None);
    }
    #[test]
    fn leaves_the_rest_to_windows() {
        for t in ["", "ms-settings:windowsupdate", "ms-settings:personalization-colors", r"C:\Games\explorer.exe", r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\regedit.exe", "diskmgmt.msc", "https://example.com/explorer.exe", "notepad.exe", "ms-gamebar:", "windowsdefender://threat", "shell:Downloads"] {
            assert_eq!(choose(t), None, "{t}");
        }
    }
}
