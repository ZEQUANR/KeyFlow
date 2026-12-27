use crate::model::Target;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::{
    Foundation::*,
    System::Threading::*,
    UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
};

pub const EXITED: &str = "目标进程已退出或无法确认状态，已停止回放";
pub const LOST: &str = "目标窗口已切换或不可用，已停止回放";
pub const REBIND: &str = "此宏需要重新指定目标程序，不能直接运行";

fn owner(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (pid, tid)
}

fn open(pid: u32, rights: u32) -> Result<OwnedHandle, String> {
    let h = unsafe { OpenProcess(rights, 0, pid) };
    if h.is_null() {
        return Err("无法验证目标进程，已拒绝运行".into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

fn image(process: &OwnedHandle) -> Result<String, String> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len) }
        == 0
    {
        return Err("无法读取目标程序路径，已拒绝运行".into());
    }
    String::from_utf16(&buf[..len as usize]).map_err(|_| "无法识别目标路径".into())
}

fn authorize(rule: &Target, actual: &str) -> Result<(), String> {
    match rule {
        Target::Any => Ok(()),
        Target::Rebind => Err(REBIND.into()),
        Target::Program(path) if Target::valid_path(path) && path.eq_ignore_ascii_case(actual) => {
            Ok(())
        }
        _ => Err(format!("当前窗口不是指定程序 {}，未启动宏", rule.label())),
    }
}

// Only query visible top-level application windows while the picker is open.
pub fn running() -> Vec<(String, String)> {
    unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> i32 {
        let (pid, _) = owner(h);
        if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
            return 1;
        }
        if unsafe {
            IsWindowVisible(h) == 0 || GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as i32 != 0
        } {
            return 1;
        }
        let mut caption = [0u16; 256];
        let len = unsafe { GetWindowTextW(h, caption.as_mut_ptr(), caption.len() as i32) };
        if len > 0 {
            let windows = unsafe { &mut *(data as *mut Vec<(u32, String)>) };
            windows.push((pid, String::from_utf16_lossy(&caption[..len as usize])));
        }
        1
    }
    let mut windows = Vec::<(u32, String)>::new();
    unsafe {
        EnumWindows(
            Some(collect),
            (&mut windows as *mut Vec<(u32, String)>) as LPARAM,
        );
    }
    windows.sort_by_key(|(pid, title)| (*pid, !crate::program::chinese(title)));
    windows.dedup_by_key(|(pid, _)| *pid);
    let mut paths: Vec<_> = windows
        .into_iter()
        .filter_map(|(pid, caption)| {
            let path = image(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?).ok()?;
            Target::valid_path(&path).then_some((path, caption))
        })
        .collect();
    paths
        .sort_by_cached_key(|(p, title)| (p.to_ascii_lowercase(), !crate::program::chinese(title)));
    paths.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    paths
}

// Keep a real process handle for the entire run. Do not resolve the program
// by name again if its window disappears or the executable restarts.
pub struct Session {
    window: isize,
    identity: (u32, u32),
    process: OwnedHandle,
    restricted: bool,
}
impl Session {
    pub fn lock(rule: &Target) -> Result<Self, String> {
        if *rule == Target::Rebind {
            return Err(REBIND.into());
        }
        let hwnd = unsafe { GetForegroundWindow() };
        let (pid, tid) = owner(hwnd);
        if hwnd.is_null() || pid == 0 || tid == 0 || pid == unsafe { GetCurrentProcessId() } {
            return Err("请先切到目标窗口，再按 F9".into());
        }
        let restricted = !rule.is_any();
        let rights = PROCESS_SYNCHRONIZE
            | if restricted {
                PROCESS_QUERY_LIMITED_INFORMATION
            } else {
                0
            };
        let process = open(pid, rights)?;
        if restricted {
            authorize(rule, &image(&process)?)?;
        }
        let session = Self {
            window: hwnd as isize,
            identity: (pid, tid),
            process,
            restricted,
        };
        session.check()?;
        Ok(session)
    }
    pub fn window(&self) -> isize {
        self.window
    }
    pub fn process(&self) -> HANDLE {
        self.process.as_raw_handle()
    }
    pub fn check(&self) -> Result<(), String> {
        let hwnd = self.window as HWND;
        unsafe {
            if WaitForSingleObject(self.process(), 0) != WAIT_TIMEOUT {
                return Err(EXITED.into());
            }
            if GetForegroundWindow() != hwnd
                || owner(hwnd) != self.identity
                || IsWindowVisible(hwnd) == 0
                || IsIconic(hwnd) != 0
                || IsWindowEnabled(hwnd) == 0
            {
                return Err(LOST.into());
            }
        }
        Ok(())
    }
    fn belongs(&self, h: HWND) -> bool {
        !h.is_null()
            && owner(h).0 == self.identity.0
            && unsafe { GetAncestor(h, GA_ROOT) } == self.window as HWND
    }
    // For an actual click/wheel, verify the current cursor again after moving.
    pub fn recipient(&self, is_mouse: bool, destination: Option<POINT>) -> Result<(), String> {
        if !self.restricted {
            return Ok(());
        }
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(0, &mut info) } == 0
            || info.hwndActive != self.window as HWND
            || info.flags
                & (GUI_INMENUMODE | GUI_INMOVESIZE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)
                != 0
        {
            return Err("无法确认目标窗口的输入状态，已停止回放".into());
        }
        if is_mouse {
            let mut pt = POINT::default();
            if let Some(dest) = destination {
                pt = dest
            } else if unsafe { GetCursorPos(&mut pt) } == 0 {
                return Err("无法确认鼠标位置，已停止回放".into());
            }
            if !self.belongs(unsafe { WindowFromPoint(pt) })
                || (!info.hwndCapture.is_null() && !self.belongs(info.hwndCapture))
            {
                return Err("鼠标位置或捕获窗口不属于指定程序，已停止回放".into());
            }
        } else if !self.belongs(info.hwndFocus) {
            return Err("键盘焦点不属于指定程序，已停止回放".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_name_elsewhere_does_not_match() {
        let rule = Target::Program(r"C:\游戏\Game.exe".into());
        assert!(authorize(&rule, r"c:\游戏\GAME.EXE").is_ok());
        assert!(authorize(&rule, r"C:\Other\Game.exe").is_err());
        assert!(authorize(&rule, "Game.exe").is_err());
        assert!(!Target::valid_path("Game.exe"));
        assert!(!Target::valid_path(r"C:\游戏\Game.lnk"));
        assert!(Session::lock(&Target::Rebind).is_err());
    }
    #[test]
    fn process_image_is_full_path() {
        let p = open(
            unsafe { GetCurrentProcessId() },
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
        )
        .unwrap();
        let path = image(&p).unwrap();
        assert_eq!(
            std::path::Path::new(&path).canonicalize().unwrap(),
            std::env::current_exe().unwrap().canonicalize().unwrap()
        );
        assert!(Target::valid_path(&path));
    }
}
