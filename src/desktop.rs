use crate::{
    engine::Capture,
    model::*,
    output::{Control, own_window, pressed},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{
            Accessibility::*, Controls::Dialogs::*, Input::KeyboardAndMouse::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

type Route = Box<dyn Fn(&str, i32)>;
thread_local! {
    static ROUTE:RefCell<Option<Route>>=RefCell::new(None);
    static PICK:Cell<bool>=const{Cell::new(false)};
    static RECORD:RefCell<Option<(Capture,Instant)>>=const{RefCell::new(None)};
    static PLAY:RefCell<Option<(Control,bool)>>=const{RefCell::new(None)};
}
fn post(action: &'static str, value: i32) {
    let _ = slint::invoke_from_event_loop(move || {
        ROUTE.with_borrow(|f| {
            if let Some(f) = f {
                f(action, value)
            }
        })
    });
}
pub fn picker(enable: bool) {
    PICK.set(enable);
}
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() as isize }
}
pub fn recorded() -> usize {
    RECORD.with_borrow(|r| r.as_ref().map_or(0, |r| r.0.steps.len()))
}
fn push(s: Step) {
    RECORD.with_borrow_mut(|r| {
        if let Some((capture, start)) = r
            && capture.steps.len() < RECORD_LIMIT
        {
            capture.push(s, start.elapsed().as_millis() as u64);
            if capture.steps.len() >= RECORD_LIMIT {
                post("limit", 0)
            }
        }
    });
}
fn mouse_key(msg: u32, data: u32) -> Option<u16> {
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONUP => Some(1),
        WM_RBUTTONDOWN | WM_RBUTTONUP => Some(2),
        WM_MBUTTONDOWN | WM_MBUTTONUP => Some(4),
        WM_XBUTTONDOWN | WM_XBUTTONUP => Some(4 + (data >> 16) as u16),
        _ => None,
    }
}
unsafe extern "system" fn key_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n == HC_ACTION as i32 {
        let key = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
        if key.flags & LLKHF_INJECTED != 0 {
            let down = (key.flags & LLKHF_UP == 0).then_some(key.vkCode as u16);
            if PLAY.with_borrow(|p| {
                p.as_ref()
                    .is_some_and(|(ctrl, _)| ctrl.intercept(key.dwExtraInfo, None, down))
            }) {
                return 1;
            }
        } else {
            let up = key.flags & LLKHF_UP != 0;
            let code = key.vkCode as u16;
            if code == 123 {
                if !up {
                    PLAY.with_borrow(|p| {
                        if let Some((control, _)) = p {
                            control.stop()
                        }
                    });
                    post("stop", 0);
                }
                return 1;
            }
            if code == 120 && up {
                PLAY.with_borrow(|p| {
                    if let Some((ctrl, true)) = p {
                        ctrl.stop()
                    }
                });
            }
            if matches!(code, 119 | 120) && !up && [16, 17, 18, 91, 92].into_iter().any(pressed) {
                if code == 119 && RECORD.with_borrow(|r| r.is_some()) {
                    post("limit", 0);
                }
                if code == 120 {
                    PLAY.with_borrow(|p| {
                        if let Some((ctrl, false)) = p {
                            ctrl.stop()
                        }
                    });
                }
                return 1;
            }
            if !RESERVED.contains(&code) && RECORD.with_borrow(|r| r.is_some()) {
                push(Step {
                    kind: if up { Kind::Up } else { Kind::Down },
                    extended: key.flags & LLKHF_EXTENDED != 0,
                    ..Step::tap(code, 60, 0)
                });
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), n, w, l) }
}
unsafe extern "system" fn mouse_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n == HC_ACTION as i32 {
        let m = unsafe { &*(l as *const MSLLHOOKSTRUCT) };
        if m.flags & LLMHF_INJECTED != 0 {
            if PLAY.with_borrow(|p| {
                p.as_ref()
                    .is_some_and(|(ctrl, _)| ctrl.intercept(m.dwExtraInfo, Some(m.pt), None))
            }) {
                return 1;
            }
        } else if RECORD.with_borrow(|r| r.is_some())
            && !own_window(unsafe { WindowFromPoint(m.pt) })
        {
            let mut s = Step {
                x: m.pt.x,
                y: m.pt.y,
                at: true,
                ..Step::tap(1, 60, 0)
            };
            match w as u32 {
                WM_MOUSEMOVE => s.kind = Kind::Move,
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    s.kind = if w as u32 == WM_MOUSEWHEEL {
                        Kind::Wheel
                    } else {
                        Kind::Horizontal
                    };
                    s.delta = (m.mouseData as i32) >> 16;
                }
                msg => {
                    let Some(code) = mouse_key(msg, m.mouseData) else {
                        return unsafe { CallNextHookEx(null_mut(), n, w, l) };
                    };
                    s.code = code;
                    s.kind = if matches!(
                        msg,
                        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                    ) {
                        Kind::Down
                    } else {
                        Kind::Up
                    };
                }
            }
            push(s);
        }
    }
    unsafe { CallNextHookEx(null_mut(), n, w, l) }
}

// Exercise the real callbacks with synthetic records only, without SendInput.
#[cfg(test)]
pub fn rejected_without_target(control: Control, tag: usize, mouse: bool) -> bool {
    PLAY.replace(Some((control, false)));
    let blocked = if mouse {
        let m = MSLLHOOKSTRUCT {
            dwExtraInfo: tag,
            flags: LLMHF_INJECTED,
            ..Default::default()
        };
        unsafe {
            mouse_hook(
                HC_ACTION as i32,
                WM_LBUTTONDOWN as usize,
                (&m as *const _) as isize,
            )
        }
    } else {
        let k = KBDLLHOOKSTRUCT {
            dwExtraInfo: tag,
            flags: LLKHF_INJECTED,
            vkCode: 65,
            ..Default::default()
        };
        unsafe {
            key_hook(
                HC_ACTION as i32,
                WM_KEYDOWN as usize,
                (&k as *const _) as isize,
            )
        }
    };
    PLAY.take();
    blocked == 1
}

unsafe extern "system" fn foreground_event(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    PLAY.with_borrow(|p| {
        if let Some((control, _)) = p {
            control.foreground_changed(hwnd as isize)
        }
    })
}
pub struct Hooks {
    key: HHOOK,
    mouse: HHOOK,
    foreground: HWINEVENTHOOK,
}
impl Hooks {
    pub fn install(motion: bool, play: Option<(Control, bool)>) -> Result<Self, String> {
        unsafe {
            let module = GetModuleHandleW(null());
            let mut h = Self {
                key: SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), module, 0),
                mouse: null_mut(),
                foreground: null_mut(),
            };
            if h.key.is_null() {
                return Err("无法安装快捷键钩子".into());
            }
            if play.as_ref().is_none_or(|(ctrl, _)| ctrl.enhanced()) {
                h.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0);
                if h.mouse.is_null() {
                    return Err("无法安装鼠标钩子，已取消操作".into());
                }
            }
            if play.is_none() {
                let mut cap = Capture::default();
                cap.motion = motion;
                RECORD.replace(Some((cap, Instant::now())));
            } else {
                h.foreground = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    null_mut(),
                    Some(foreground_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                );
                if h.foreground.is_null() {
                    return Err("无法监听前台窗口切换，已拒绝运行".into());
                }
            }
            PLAY.replace(play);
            Ok(h)
        }
    }
    pub fn finish(self) -> Vec<Step> {
        let r = RECORD.take();
        drop(self);
        r.map_or_else(Vec::new, |(cap, t)| {
            cap.finish(t.elapsed().as_millis() as u64)
        })
    }
}
impl Drop for Hooks {
    fn drop(&mut self) {
        unsafe {
            if !self.key.is_null() {
                UnhookWindowsHookEx(self.key);
            }
            if !self.mouse.is_null() {
                UnhookWindowsHookEx(self.mouse);
            }
            if !self.foreground.is_null() {
                UnhookWinEvent(self.foreground);
            }
        }
        RECORD.take();
        PLAY.take();
    }
}

const TRAY: u32 = WM_APP + 37;
fn pick_code(msg: u32, w: usize, l: isize) -> Option<i32> {
    if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) {
        let ext = l & (1 << 24) != 0;
        let code = match w {
            16 => {
                if (l >> 16) & 255 == 54 {
                    161
                } else {
                    160
                }
            }
            17 => {
                if ext {
                    163
                } else {
                    162
                }
            }
            18 => {
                if ext {
                    165
                } else {
                    164
                }
            }
            _ => w as i32,
        };
        return Some(code + if ext { 256 } else { 0 });
    }
    if matches!(
        msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
    ) {
        return mouse_key(msg, w as u32).map(i32::from);
    }
    None
}
unsafe extern "system" fn subclass(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if matches!(msg, WM_HOTKEY | TRAY) && unsafe { IsWindowEnabled(h) } == 0 {
        return 0;
    }
    if PICK.get() {
        if let Some(k) = pick_code(msg, w, l) {
            picker(false);
            post("picked", k);
            return 0;
        }
        if msg == WM_KILLFOCUS {
            picker(false);
            post("picked", 0);
        }
    }
    match msg {
        WM_HOTKEY => {
            post(if w == 119 { "record" } else { "hot-run" }, 0);
            return 0;
        }
        TRAY => {
            match l as u32 {
                WM_LBUTTONUP => post("restore", 0),
                WM_RBUTTONUP => unsafe {
                    let mut pt = POINT::default();
                    GetCursorPos(&mut pt);
                    let menu = CreatePopupMenu();
                    if !menu.is_null() {
                        AppendMenuW(menu, MF_STRING, 1, w!("打开键序"));
                        AppendMenuW(menu, MF_STRING, 2, w!("停止并退出"));
                        SetForegroundWindow(h);
                        let choice = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_RIGHTBUTTON,
                            pt.x,
                            pt.y,
                            0,
                            h,
                            null(),
                        );
                        DestroyMenu(menu);
                        if choice == 1 {
                            post("restore", 0)
                        } else if choice == 2 {
                            post("quit", 0)
                        }
                    }
                },
                _ => {}
            }
            return 0;
        }
        _ => {}
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}
pub fn window(window: &slint::Window) -> Result<HWND, String> {
    let wh = window.window_handle();
    if let RawWindowHandle::Win32(w) = wh.window_handle().map_err(err)?.as_raw() {
        Ok(w.hwnd.get() as HWND)
    } else {
        Err("无法取得窗口句柄".into())
    }
}
pub fn message(text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            w!("键序"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
pub struct Instance(HANDLE);
impl Instance {
    pub fn lock() -> Result<Self, String> {
        unsafe {
            let h = CreateMutexW(null(), 0, w!("Local\\KeyFlow.Macro.Editor.1"));
            let result = GetLastError();
            if h.is_null() {
                return Err("无法创建应用锁".into());
            }
            if result == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                return Err(
                    "键序已经在运行，请从任务栏或托盘打开。切换版本前请先退出旧版。".into(),
                );
            }
            Ok(Self(h))
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub struct Desktop {
    pub hwnd: HWND,
    pub tray: bool,
    pub keys: [bool; 2],
}
impl Desktop {
    pub fn macro_file(&self, suggested: Option<&str>) -> Result<Option<PathBuf>, String> {
        self.choose_file(suggested, false)
    }
    pub fn program_file(&self) -> Result<Option<PathBuf>, String> {
        self.choose_file(None, true)
    }
    fn choose_file(
        &self,
        suggested: Option<&str>,
        program: bool,
    ) -> Result<Option<PathBuf>, String> {
        let mut file = vec![0u16; 32768];
        let saving = suggested.is_some();
        if let Some(name) = suggested {
            for (unit, c) in file.iter_mut().zip(name.encode_utf16()) {
                *unit = c
            }
        }
        let mut picker = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: self.hwnd,
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: file.len() as u32,
            nFilterIndex: 1,
            lpstrTitle: if program {
                w!("选择目标程序")
            } else if saving {
                w!("导出键序宏")
            } else {
                w!("导入键序宏")
            },
            lpstrDefExt: if program { w!("exe") } else { w!("json") },
            lpstrFilter: if program {
                w!("可执行程序 (*.exe)\0*.exe\0")
            } else if saving {
                w!("键序宏文件 (*.json)\0*.json\0")
            } else {
                w!("键序宏文件 (*.json;*.xml)\0*.json;*.xml\0")
            },
            Flags: OFN_EXPLORER
                | OFN_NOCHANGEDIR
                | OFN_HIDEREADONLY
                | OFN_PATHMUSTEXIST
                | OFN_DONTADDTORECENT
                | if saving {
                    OFN_OVERWRITEPROMPT
                } else {
                    OFN_FILEMUSTEXIST
                },
            ..Default::default()
        };
        // The common dialog is modal. Its file buffer stays live until it returns.
        let ok = unsafe {
            if saving {
                GetSaveFileNameW(&mut picker)
            } else {
                GetOpenFileNameW(&mut picker)
            }
        };
        if ok == 0 {
            let code = unsafe { CommDlgExtendedError() };
            if code == 0 {
                return Ok(None);
            }
            return Err(format!("无法打开文件选择窗口（{code:#x}）"));
        }
        let len = file.iter().position(|&u| u == 0).ok_or("文件路径过长")?;
        Ok(Some(OsString::from_wide(&file[..len]).into()))
    }
    fn icon(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            // MAKEINTRESOURCEW(1) names the embedded application icon.
            uCallbackMessage: TRAY,
            hIcon: unsafe { LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance(1)) },
            ..Default::default()
        };
        for (p, c) in data
            .szTip
            .iter_mut()
            .zip("键序 · 左键打开，右键退出".encode_utf16())
        {
            *p = c
        }
        data
    }
    pub fn new(hwnd: HWND, route: Route) -> Result<Self, String> {
        unsafe {
            if SetWindowSubclass(hwnd, Some(subclass), 1, 0) == 0 {
                return Err("无法连接窗口消息".into());
            }
            ROUTE.replace(Some(route));
            let keys = [119, 120].map(|k| RegisterHotKey(hwnd, k, MOD_NOREPEAT, k as u32) != 0);
            let mut d = Self {
                hwnd,
                tray: false,
                keys,
            };
            let data = d.icon();
            d.tray = Shell_NotifyIconW(NIM_ADD, &data) != 0;
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, data.hIcon as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, data.hIcon as isize);
            Ok(d)
        }
    }
    pub fn restore(&self) {
        unsafe {
            ShowWindow(
                self.hwnd,
                if IsIconic(self.hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(self.hwnd);
        }
    }
    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.hwnd, if self.tray { SW_HIDE } else { SW_MINIMIZE });
        }
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            for (i, ok) in self.keys.iter().enumerate() {
                if *ok {
                    UnregisterHotKey(self.hwnd, 119 + i as i32);
                }
            }
            if self.tray {
                Shell_NotifyIconW(NIM_DELETE, &self.icon());
            }
            RemoveWindowSubclass(self.hwnd, Some(subclass), 1);
        }
        ROUTE.take();
    }
}
