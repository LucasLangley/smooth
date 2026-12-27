//! Starting before the other startup programs. Windows holds back whatever is under *Run*, by minutes on a busy computer; a
//! task for signing in is not held back. Making one takes an administrator, once; taking it away does not.
use smooth_core::APP;
use std::time::{Duration, Instant};
use windows::core::{Error, Interface, Result, BSTR, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Com::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, SW_HIDE};

/// What the task starts Smooth with.
pub const ARG: &str = "--logon";

fn folder() -> Result<ITaskFolder> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let no = VARIANT::default();
        s.Connect(&no, &no, &no, &no)?;
        s.GetFolder(&BSTR::from("\\"))
    }
}
/// Whether the task is there, switched on, and starts this very program.
pub fn on() -> bool {
    let look = || unsafe {
        let t = folder()?.GetTask(&BSTR::from(APP))?;
        let a: IExecAction = t.Definition()?.Actions()?.get_Item(1)?.cast()?;
        let mut path = BSTR::new();
        a.Path(&mut path)?;
        Ok::<_, Error>(t.Enabled()?.as_bool() && same(&path.to_string()))
    };
    look().unwrap_or(false)
}
fn exe() -> String {
    std::env::current_exe().unwrap_or_default().to_string_lossy().into_owned()
}
fn same(path: &str) -> bool {
    path.trim_matches('"').eq_ignore_ascii_case(&exe())
}
pub fn remove() -> Result<()> {
    match unsafe { folder().and_then(|f| f.DeleteTask(&BSTR::from(APP), 0)) } {
        Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
        r => r,
    }
}
/// The user, as Windows writes it: `S-1-5-21-…`.
fn user() -> Result<String> {
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t)?;
        let mut n = 0;
        let _ = GetTokenInformation(t, TokenUser, None, 0, &mut n);
        // Of u64, for a structure with pointers in it.
        let mut b = vec![0u64; (n as usize).div_ceil(8).max(1)];
        let r = GetTokenInformation(t, TokenUser, Some(b.as_mut_ptr() as _), n, &mut n);
        let _ = CloseHandle(t);
        r?;
        let mut s = PWSTR::null();
        ConvertSidToStringSidW((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s)?;
        let text = s.to_string().unwrap_or_default();
        LocalFree(Some(HLOCAL(s.0 as _)));
        Ok(text)
    }
}
fn is_sid(s: &str) -> bool {
    s.len() < 200 && s.strip_prefix("S-1-").is_some_and(|r| r.split('-').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
/// Priority 4 is that of any program somebody opens; tasks have less of it unless told otherwise.
fn xml(sid: &str, exe: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>{APP}</Author><Description>{APP}</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{}</Command><Arguments>{ARG}</Arguments></Exec></Actions>
</Task>"#,
        escape(exe)
    )
}
/// Runs as an administrator, who may be somebody else; hence the user is named.
pub fn register(sid: &str) -> Result<()> {
    if !is_sid(sid) {
        return Err(E_INVALIDARG.into());
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        // The user may take it away again without an administrator.
        let who = VARIANT::from(BSTR::from(format!("D:(A;;FA;;;BA)(A;;FA;;;SY)(A;;FA;;;{sid})")));
        let no = VARIANT::default();
        folder()?.RegisterTask(&BSTR::from(APP), &BSTR::from(xml(sid, &exe())), TASK_CREATE_OR_UPDATE.0, &no, &no, TASK_LOGON_INTERACTIVE_TOKEN, &who)?;
    }
    Ok(())
}
/// Ask for an administrator and wait for the answer. `Ok(false)`: somebody said no. Not for the thread that draws.
pub fn ask() -> Result<bool> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let (exe, args) = (HSTRING::from(exe()), HSTRING::from(format!("--early {}", user()?)));
        let mut i = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: windows::core::w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if let Err(e) = ShellExecuteExW(&mut i) {
            return if e.code() == ERROR_CANCELLED.to_hresult() { Ok(false) } else { Err(e) };
        }
        let mut code = 1;
        WaitForSingleObject(i.hProcess, 60_000);
        let _ = GetExitCodeProcess(i.hProcess, &mut code);
        let _ = CloseHandle(i.hProcess);
        if code == 0 { Ok(true) } else { Err(E_FAIL.into()) }
    }
}

/// Started by the task, maybe before Explorer: wait for its desktop and its taskbar. `true` when there is nothing left to do here.
pub fn logon() -> bool {
    let since = Instant::now();
    while unsafe { GetShellWindow() }.is_invalid() || !smooth_platform::taskbar::there() {
        if since.elapsed() > Duration::from_secs(90) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if crate::guard::running() {
        return true;
    }
    as_explorer().is_ok()
}
/// Start Smooth as if Explorer had. Windows counts what a task starts, and what that starts, as one and may end it together:
/// every program opened from the bar would be part of it.
fn as_explorer() -> Result<()> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        let parent = OpenProcess(PROCESS_CREATE_PROCESS, false, pid)?;
        let mut n = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut n);
        let mut b = vec![0u64; n.div_ceil(8).max(1)];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(b.as_mut_ptr() as _);
        let mut p = PROCESS_INFORMATION::default();
        let r = InitializeProcThreadAttributeList(Some(list), 1, None, &mut n).and_then(|()| {
            let handle = Some(&parent as *const HANDLE as *const _);
            let r = UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize, handle, size_of::<HANDLE>(), None, None).and_then(|()| {
                let mut i = STARTUPINFOEXW { lpAttributeList: list, ..Default::default() };
                i.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
                let mut line: Vec<u16> = format!("\"{}\"", exe()).encode_utf16().chain([0]).collect();
                CreateProcessW(None, Some(PWSTR(line.as_mut_ptr())), None, None, false, EXTENDED_STARTUPINFO_PRESENT, None, None, &i.StartupInfo, &mut p)
            });
            DeleteProcThreadAttributeList(list);
            r
        });
        let _ = CloseHandle(parent);
        r?;
        let _ = CloseHandle(p.hThread);
        let _ = CloseHandle(p.hProcess);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn who_and_what() {
        let me = user().unwrap();
        assert!(is_sid(&me), "{me}");
        assert!(["", "S-1-", "S-1-5-", "S-1-5-21;;;WD)", "S-1-5-21-1<x>", "ana"].iter().all(|s| !is_sid(s)));
        let x = xml(&me, r"C:\A & B\smooth.exe");
        assert!(x.contains(r"<Command>C:\A &amp; B\smooth.exe</Command>") && x.matches(&me).count() == 2);
    }
    /// Windows itself reads the text. Nothing is registered.
    #[test]
    fn windows_accepts_it() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let no = VARIANT::default();
            let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).unwrap();
            s.Connect(&no, &no, &no, &no).unwrap();
            let t = s.NewTask(0).unwrap();
            t.SetXmlText(&BSTR::from(xml(&user().unwrap(), &exe()))).unwrap();
            let mut p = 0;
            t.Settings().unwrap().Priority(&mut p).unwrap();
            assert_eq!(p, 4);
        }
        assert!(!on());
    }
}
