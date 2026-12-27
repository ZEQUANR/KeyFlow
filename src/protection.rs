use crate::{engine::Event, model::Kind};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{Condvar, Mutex},
    time::Duration,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

pub const UNCONFIRMED: &str = "未收到钩子确认，已停止回放，未重试";

// Check scheduled key state before playback and live modifier state during it.
pub fn check_key(code: u16, held: impl Fn(u16) -> bool) -> Result<(), String> {
    let reason = match code {
        VK_LWIN | VK_RWIN => "Win 键",
        _ if held(VK_LWIN) || held(VK_RWIN) => "Win 组合键",
        VK_F4 if held(VK_MENU) || held(VK_LMENU) || held(VK_RMENU) => "Alt + F4",
        VK_DELETE if held(VK_SHIFT) || held(VK_LSHIFT) || held(VK_RSHIFT) => "Shift + Delete",
        _ => return Ok(()),
    };
    Err(format!("游戏增强保护已阻止 {reason}，请检查宏和按住的按键"))
}

pub fn check_sequence(events: &[Event]) -> Result<(), String> {
    let mut held = [false; 256];
    for event in events {
        let s = event.step;
        if matches!(s.kind, Kind::Down | Kind::Up) {
            if s.kind == Kind::Down {
                check_key(s.code, |vk| held[vk as usize])?;
            }
            *held.get_mut(s.code as usize).ok_or("无效的按键")? = s.kind == Kind::Down;
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Denied(String),
    // SendInput succeeded, but the hook might have disappeared. A down event
    // in this state needs a compensating release before unwinding the plan.
    Unconfirmed,
}

#[derive(Default)]
struct Slot {
    number: usize,
    pending: bool,
    result: Option<Result<(), String>>,
}

// A single worker issues at most one event at a time. Some low-level mouse
// callbacks preserve only the low DWORD of dwExtraInfo, even on Windows x64.
// Keep the entire per-run random start and sequence in a positive signed DWORD
// so both zero- and sign-extending paths return the exact same tag.
pub struct Gate {
    base: usize,
    slot: Mutex<Slot>,
    ready: Condvar,
}
impl Gate {
    pub fn new() -> Self {
        let id = RandomState::new().hash_one("KeyFlow") as usize;
        Self {
            base: 0x1000_0000 + (id & 0x3fff_ffff),
            slot: Mutex::default(),
            ready: Condvar::new(),
        }
    }
    // Sequence zero is reserved for release-only cleanup after a stop.
    pub fn cleanup_tag(&self) -> usize {
        self.base
    }

    pub fn send(&self, inject: impl FnOnce(usize) -> Result<(), String>) -> Result<(), Failure> {
        let tag = {
            let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            if self.base + slot.number >= i32::MAX as usize {
                return Err(Failure::Denied("本次回放已达到输入上限".into()));
            }
            slot.number += 1;
            slot.pending = true;
            slot.result = None;
            self.base + slot.number
        };
        // SendInput can synchronously call the UI thread. Never hold a lock here.
        let sent = inject(tag);
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if sent.is_ok() && slot.pending {
            (slot, _) = self
                .ready
                .wait_timeout_while(slot, Duration::from_millis(200), |s| s.pending)
                .unwrap_or_else(|e| e.into_inner());
        }
        slot.pending = false;
        match (slot.result.take(), sent) {
            (Some(Err(reason)), _) | (_, Err(reason)) => Err(Failure::Denied(reason)),
            (Some(Ok(())), Ok(())) => Ok(()),
            (None, Ok(())) => Err(Failure::Unconfirmed),
        }
    }

    // Called only for injected events. Return true to consume this event.
    pub fn intercept(&self, tag: usize, verify: impl FnOnce() -> Result<(), String>) -> bool {
        if tag <= self.base || tag > i32::MAX as usize {
            return false;
        }
        let number = tag - self.base;
        {
            let slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            // Ignore unrelated injected input. Suppress a duplicate of the
            // immediately preceding event, never credit it to the current one.
            if slot.number != number {
                return number + 1 == slot.number;
            }
            if !slot.pending {
                return true;
            }
        }
        let result = verify();
        let block = result.is_err();
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if !slot.pending || slot.number != number {
            return true;
        }
        slot.result = Some(result);
        slot.pending = false;
        self.ready.notify_one();
        block
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::Plan,
        model::{Macro, Mode, Step, Target},
    };

    fn bound() -> Macro {
        let mut m = Macro::new("test");
        m.target = Target::Program(r"C:\Demo\Game.exe".into());
        m
    }
    fn button(code: u16, kind: Kind) -> Step {
        Step {
            kind,
            ..Step::tap(code, 50, 0)
        }
    }
    #[test]
    fn scheduled_shortcuts_block_the_entire_bound_plan() {
        for (modifier, key) in [
            (VK_LWIN, VK_R),
            (VK_RWIN, VK_R),
            (VK_MENU, VK_F4),
            (VK_RMENU, VK_F4),
            (VK_LMENU, VK_F4),
            (VK_SHIFT, VK_DELETE),
            (VK_LSHIFT, VK_DELETE),
            (VK_RSHIFT, VK_DELETE),
        ] {
            let mut m = bound();
            m.mode = Mode::Loop;
            m.steps.list = vec![
                button(VK_A, Kind::Tap),
                button(modifier, Kind::Down),
                button(key, Kind::Tap),
                button(modifier, Kind::Up),
            ];
            assert!(Plan::new(&m).error.unwrap().contains("增强保护"));
            m.target = Target::Any;
            assert!(Plan::new(&m).error.is_none());
        }
    }
    #[test]
    fn rapid_and_physical_modifiers_are_checked() {
        let mut m = bound();
        m.mode = Mode::Rapid;
        m.rapid_key = VK_LWIN;
        assert!(Plan::new(&m).error.is_some());
        m.rapid_key = VK_F4;
        assert!(Plan::new(&m).error.is_none());
        assert!(check_key(VK_F4, |k| k == VK_LMENU).is_err());
        assert!(check_key(VK_R, |k| k == VK_RWIN).is_err());
        assert!(check_key(VK_DELETE, |k| k == VK_RSHIFT).is_err());
    }
    #[test]
    fn game_chords_and_released_modifiers_are_allowed() {
        let mut m = bound();
        m.steps.list = vec![
            button(VK_LSHIFT, Kind::Down),
            button(VK_W, Kind::Tap),
            button(VK_LSHIFT, Kind::Up),
            button(VK_DELETE, Kind::Tap),
            button(VK_RMENU, Kind::Tap),
            button(VK_F4, Kind::Tap),
        ];
        assert!(Plan::new(&m).error.is_none());
    }
    #[test]
    fn tags_round_trip_through_dword_callbacks_without_reuse() {
        let gate = Gate::new();
        let mut last = gate.cleanup_tag();
        for _ in 0..65_538 {
            gate.send(|tag| {
                assert!(tag > last);
                assert_eq!(tag, tag as u32 as usize);
                assert_eq!(tag, tag as i32 as usize);
                assert!(!gate.intercept(tag + 1, || panic!()));
                assert!(!gate.intercept(tag as u32 as usize, || Ok(())));
                last = tag;
                Ok(())
            })
            .unwrap();
        }
    }
    #[test]
    fn tag_exhaustion_stops_before_the_next_injection() {
        let gate = Gate::new();
        gate.slot.lock().unwrap().number = i32::MAX as usize - gate.base - 1;
        gate.send(|tag| {
            assert_eq!(tag, i32::MAX as usize);
            assert!(!gate.intercept(tag, || Ok(())));
            Ok(())
        })
        .unwrap();
        assert!(matches!(gate.send(|_| panic!()), Err(Failure::Denied(_))));
    }
    #[test]
    fn only_matching_callbacks_authorize_inputs() {
        let gate = Gate::new();
        let mut prev = 0;
        gate.send(|tag| {
            prev = tag;
            assert!(!gate.intercept(0, || panic!()));
            assert!(!gate.intercept(tag ^ (1usize << 32), || panic!()));
            assert!(!gate.intercept(gate.cleanup_tag(), || panic!()));
            assert!(!gate.intercept(tag, || Ok(())));
            assert!(gate.intercept(tag, || panic!()));
            Ok(())
        })
        .unwrap();
        let result = gate.send(|tag| {
            assert_ne!(prev, tag);
            assert!(gate.intercept(prev, || panic!()));
            assert!(gate.intercept(tag, || Err("失焦".into())));
            Ok(())
        });
        assert_eq!(result, Err(Failure::Denied("失焦".into())));
    }
    #[test]
    fn missing_or_late_hook_fails_closed() {
        let gate = Gate::new();
        let mut saved = 0;
        assert_eq!(
            gate.send(|tag| {
                saved = tag;
                Ok(())
            }),
            Err(Failure::Unconfirmed)
        );
        assert!(gate.intercept(saved, || panic!()));
        assert_eq!(
            gate.send(|_| Err("拒绝".into())),
            Err(Failure::Denied("拒绝".into()))
        );
    }
    #[test]
    fn callback_can_acknowledge_from_another_thread() {
        let gate = Gate::new();
        std::thread::scope(|scope| {
            gate.send(|tag| {
                let hook = &gate;
                scope.spawn(move || {
                    std::thread::sleep(Duration::from_millis(2));
                    assert!(!hook.intercept(tag, || Ok(())));
                });
                Ok(())
            })
            .unwrap();
        });
    }
}
