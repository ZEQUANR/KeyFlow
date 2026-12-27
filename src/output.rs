use crate::{
    engine::{self, Output, Plan},
    model::*,
};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::Threading::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn handle(h: HANDLE) -> Result<OwnedHandle, String> {
    if h.is_null() {
        Err(std::io::Error::last_os_error().to_string())
    } else {
        Ok(unsafe { OwnedHandle::from_raw_handle(h) })
    }
}
#[derive(Clone)]
pub struct Control {
    cancel: Arc<OwnedHandle>,
    progress: Arc<AtomicU64>,
}
impl Control {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            cancel: Arc::new(handle(unsafe { CreateEventW(null(), 1, 0, null()) })?),
            progress: Arc::default(),
        })
    }
    pub fn stop(&self) {
        unsafe {
            SetEvent(self.cancel.as_raw_handle());
        }
    }
    pub fn state(&self) -> (u64, bool) {
        let v = self.progress.load(Ordering::Relaxed);
        (v >> 1, v & 1 == 1)
    }
}
pub fn own_window(hwnd: HWND) -> bool {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut id);
        id == GetCurrentProcessId()
    }
}
pub fn pressed(key: i32) -> bool {
    unsafe { GetAsyncKeyState(key) < 0 }
}
pub fn normalize(v: i32, origin: i32, size: i32) -> Result<i32, String> {
    let d = v as i64 - origin as i64;
    if !(0..size as i64).contains(&d) {
        return Err("坐标超出桌面，回放已停止".into());
    }
    Ok(((d * 65536 + 32768) / (size as i64)).min(65535) as i32)
}
fn input(s: Step) -> INPUT {
    let up = s.kind == Kind::Up;
    let (flags, data) = match s.kind {
        Kind::Wheel => (MOUSEEVENTF_WHEEL, s.delta as u32),
        Kind::Horizontal => (MOUSEEVENTF_HWHEEL, s.delta as u32),
        _ if mouse(s.code) => {
            let f = match s.code {
                1 => MOUSEEVENTF_LEFTDOWN,
                2 => MOUSEEVENTF_RIGHTDOWN,
                4 => MOUSEEVENTF_MIDDLEDOWN,
                _ => MOUSEEVENTF_XDOWN,
            };
            (if up { f * 2 } else { f }, s.code.saturating_sub(4) as u32)
        }
        _ => {
            let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
            if s.extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            return INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: s.code,
                        wScan: unsafe { MapVirtualKeyW(s.code as u32, MAPVK_VK_TO_VSC) } as u16,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            };
        }
    };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: data,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
fn send_input(data: INPUT) -> Result<(), String> {
    if unsafe { SendInput(1, &data, size_of::<INPUT>() as i32) } == 1 {
        Ok(())
    } else {
        Err("系统拒绝输入，请检查目标窗口权限".into())
    }
}
struct WindowsOutput {
    control: Control,
    timer: OwnedHandle,
    start: Instant,
    target: HWND,
    hold: bool,
}
impl WindowsOutput {
    fn new(control: Control, hold: bool, target: HWND) -> Result<Self, String> {
        let timer = unsafe {
            handle(CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            ))
            .or_else(|_| handle(CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS)))?
        };
        Ok(Self {
            control,
            timer,
            start: Instant::now(),
            target,
            hold,
        })
    }
    fn check(&self) -> Result<(), String> {
        if unsafe { WaitForSingleObject(self.control.cancel.as_raw_handle(), 0) } == WAIT_OBJECT_0
            || pressed(123)
            || self.hold && !pressed(120)
        {
            return Err("已停止".into());
        }
        if !self.target.is_null() && unsafe { GetForegroundWindow() } != self.target {
            return Err("目标窗口已切换，回放已停止".into());
        }
        Ok(())
    }
}
impl Output for WindowsOutput {
    fn reset_clock(&mut self) {
        self.start = Instant::now()
    }
    fn elapsed_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn progress(&mut self, round: u64, holding: bool) {
        self.control
            .progress
            .store((round << 1) | holding as u64, Ordering::Relaxed)
    }
    fn wait(&mut self, until: u64) -> Result<(), String> {
        let deadline = Duration::from_millis(until);
        let handles = [
            self.control.cancel.as_raw_handle(),
            self.timer.as_raw_handle(),
        ];
        loop {
            self.check()?;
            let Some(left) = deadline.checked_sub(self.start.elapsed()) else {
                return Ok(());
            };
            let ticks = -((left.min(Duration::from_millis(16)).as_nanos() / 100).max(1) as i64);
            unsafe {
                if SetWaitableTimer(handles[1], &ticks, 0, None, null(), 0) == 0 {
                    return Err("启动计时器失败".into());
                }
                match WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) {
                    WAIT_OBJECT_0 => return Err("已停止".into()),
                    1 => {}
                    _ => return Err("计时等待失败".into()),
                }
            }
        }
    }
    fn send(&mut self, s: Step) -> Result<(), String> {
        if s.position() {
            let metric = |i| unsafe { GetSystemMetrics(i) };
            let dx = normalize(s.x, metric(SM_XVIRTUALSCREEN), metric(SM_CXVIRTUALSCREEN))?;
            let dy = normalize(s.y, metric(SM_YVIRTUALSCREEN), metric(SM_CYVIRTUALSCREEN))?;
            send_input(INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx,
                        dy,
                        dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        ..Default::default()
                    },
                },
            })?;
        }
        if s.kind != Kind::Move {
            send_input(input(s))?;
        }
        Ok(())
    }
}
pub fn run(plan: Plan, control: Control, hold: bool, target: Option<isize>) -> Result<(), String> {
    let mut out = WindowsOutput::new(control, hold, target.unwrap_or_default() as HWND)?;
    if target.is_none() {
        out.wait(3000)?;
        out.target = unsafe { GetForegroundWindow() };
    }
    if out.target.is_null() || own_window(out.target) {
        return Err("请切换到目标窗口后按 F9".into());
    }
    engine::execute(&plan, &mut out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn virtual_screen() {
        assert_eq!(normalize(-1920, -1920, 3840).unwrap(), 8);
        assert!(normalize(1920, -1920, 3840).is_err());
        assert!(normalize(i32::MAX, -1, 1920).is_err());
    }
    #[test]
    fn input_layout() {
        let mut s = Step::tap(6, 20, 1);
        s.kind = Kind::Up;
        unsafe {
            assert_eq!(input(s).Anonymous.mi.mouseData, 2);
            assert_eq!(input(s).Anonymous.mi.dwFlags, MOUSEEVENTF_XUP);
            s.code = 163;
            s.extended = true;
            assert_eq!(
                input(s).Anonymous.ki.dwFlags,
                KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP
            );
        }
    }
    #[test]
    fn interrupt_timer() {
        let ctrl = Control::new().unwrap();
        let mut out = WindowsOutput::new(ctrl.clone(), false, std::ptr::null_mut()).unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            ctrl.stop()
        });
        let start = Instant::now();
        assert!(out.wait(10_000).is_err());
        t.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
