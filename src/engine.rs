use crate::model::*;
use std::collections::HashMap;

#[derive(Default)]
pub struct Capture {
    pub motion: bool,
    pub steps: Vec<Step>,
    held: Vec<Step>,
    last: u64,
    last_move: Option<u64>,
}
impl Capture {
    pub fn push(&mut self, mut s: Step, now: u64) {
        if s.kind.button()
            && (!valid_key(s.code)
                || (s.kind == Kind::Down) == self.held.iter().any(|a| a.code == s.code))
        {
            return;
        }
        if s.kind == Kind::Move {
            if (!self.motion && !self.held.iter().any(|a| mouse(a.code)))
                || self.last_move.is_some_and(|t| now.saturating_sub(t) < 16)
            {
                return;
            }
            self.last_move = Some(now);
        }
        s.wait = if self.steps.is_empty() {
            0
        } else {
            now.saturating_sub(self.last).min(MAX_TIME as u64) as u32
        };
        self.last = now;
        match s.kind {
            Kind::Down => self.held.push(s),
            Kind::Up => {
                self.held.retain(|a| a.code != s.code);
                if let Some(prev) = self.steps.last_mut()
                    && prev.kind == Kind::Down
                    && prev.code == s.code
                    && (!mouse(s.code) || (prev.x, prev.y) == (s.x, s.y))
                {
                    prev.kind = Kind::Tap;
                    prev.hold = s.wait.max(1);
                    return;
                }
            }
            _ => {}
        }
        self.steps.push(s);
    }
    pub fn finish(mut self, now: u64) -> Vec<Step> {
        while let Some(&s) = self.held.last() {
            self.push(
                Step {
                    kind: Kind::Up,
                    at: false,
                    ..s
                },
                now,
            );
        }
        self.steps
    }
}

pub struct Bar {
    pub index: usize,
    pub start: u64,
    pub end: u64,
}
pub struct Event {
    pub time: u64,
    pub step: Step,
}
#[derive(Default)]
pub struct Plan {
    pub bars: Vec<Bar>,
    pub events: Vec<Event>,
    pub length: u64,
    pub rounds: u32,
    pub gap: u32,
    pub charge: Option<usize>,
    pub latch: bool,
    pub error: Option<String>,
}
impl Plan {
    pub fn new(m: &Macro) -> Self {
        let steps = m.active();
        let charging = m.charge && m.mode != Mode::Rapid;
        let mut p = Self {
            rounds: if m.mode == Mode::Once { 1 } else { m.count },
            gap: m.gap,
            latch: charging && m.latch,
            ..Self::default()
        };
        if charging {
            p.charge = steps
                .iter()
                .rposition(|s| matches!(s.kind, Kind::Tap | Kind::Down))
        }
        if steps.is_empty() {
            p.error = Some("请先添加动作或录制".into())
        } else if charging && p.charge.is_none() {
            p.error = Some("蓄力需要一个按键或鼠标按下动作".into())
        } else if p.latch && m.mode != Mode::Once {
            p.error = Some("循环请使用定时蓄力".into())
        }
        let mut down = HashMap::<u16, usize>::new();
        let mut t = 0;
        for (i, &s) in steps.iter().enumerate() {
            t += s.wait as u64;
            match s.kind {
                Kind::Down | Kind::Tap => {
                    if down.contains_key(&s.code) {
                        p.error = Some(format!("第 {} 步重复按下了 {}", i + 1, s.label()));
                    }
                    let idx = p.bars.len();
                    let charged = p.charge == Some(i);
                    p.events.push(Event {
                        time: t,
                        step: Step {
                            kind: Kind::Down,
                            ..s
                        },
                    });
                    let start = t;
                    let mut end = t;
                    if s.kind == Kind::Down {
                        down.insert(s.code, idx);
                    }
                    if charged || s.kind == Kind::Tap {
                        if charged && p.latch {
                            end = start + 500;
                        } else {
                            end = start + if charged { m.charge_time } else { s.hold } as u64;
                            p.events.push(Event {
                                time: end,
                                step: Step {
                                    kind: Kind::Up,
                                    at: false,
                                    ..s
                                },
                            });
                            if s.kind == Kind::Tap {
                                t = end;
                            }
                        }
                    }
                    p.bars.push(Bar {
                        index: i,
                        start,
                        end,
                    });
                }
                Kind::Up => {
                    let Some(idx) = down.remove(&s.code) else {
                        p.error = Some(format!("第 {} 步缺少对应的按下动作", i + 1));
                        continue;
                    };
                    let b = &mut p.bars[idx];
                    if p.charge == Some(b.index) {
                        // A timed charge replaces the original up, not the drag endpoint.
                        if s.position() {
                            p.events.push(Event {
                                time: t,
                                step: Step {
                                    kind: Kind::Move,
                                    ..s
                                },
                            })
                        }
                    } else {
                        b.end = t;
                        p.events.push(Event { time: t, step: s });
                    }
                }
                _ => p.events.push(Event { time: t, step: s }),
            }
        }
        for idx in down.into_values() {
            let i = p.bars[idx].index;
            if p.charge != Some(i) {
                p.error = Some(format!(
                    "请为 {} 添加松开动作，或改为敲击",
                    steps[i].label()
                ));
            }
        }
        p.events.sort_by_key(|e| e.time);
        if !m.target.is_any() && p.error.is_none() {
            p.error = crate::protection::check_sequence(&p.events).err();
        }
        p.length = p.events.last().map_or(0, |e| e.time);
        if p.latch
            && let Some(b) = p.bars.last_mut()
        {
            b.end = b.end.max(p.length);
        }
        p
    }
}

pub trait Output {
    fn reset_clock(&mut self);
    fn elapsed_ms(&self) -> u64;
    fn wait(&mut self, until: u64) -> Result<(), String>;
    fn send(&mut self, s: Step) -> Result<(), String>;
    fn release_key(&mut self, s: Step) -> Result<(), String> {
        self.send(s)
    }
    fn progress(&mut self, round: u64, holding: bool);
}

// Always attempt releases, including when a target disappears mid-chord.
struct Guard<'a, T: Output> {
    out: &'a mut T,
    held: Vec<Step>,
}
impl<T: Output> Guard<'_, T> {
    fn release(&mut self) -> Result<(), String> {
        let mut failed = false;
        for s in self.held.drain(..).rev() {
            if self
                .out
                .release_key(Step {
                    kind: Kind::Up,
                    at: false,
                    ..s
                })
                .is_err()
            {
                failed = true;
            }
        }
        if failed {
            Err("系统拒绝释放，请手动按下并松开相关键".into())
        } else {
            Ok(())
        }
    }
    fn play(&mut self, p: &Plan) -> Result<(), String> {
        for round in 1u64.. {
            self.out.reset_clock();
            self.out.progress(round, false);
            for e in &p.events {
                self.out.wait(e.time)?;
                self.out.send(e.step)?;
                match e.step.kind {
                    Kind::Down => self.held.push(e.step),
                    Kind::Up => self.held.retain(|k| k.code != e.step.code),
                    _ => {}
                }
            }
            if p.latch {
                self.out.progress(round, true);
                self.out.wait(u64::MAX)?;
                break;
            }
            if round == p.rounds as u64 {
                break;
            }
            self.out
                .wait((self.out.elapsed_ms() + p.gap as u64).max(10))?;
        }
        Ok(())
    }
}
impl<T: Output> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
pub fn execute(p: &Plan, out: &mut impl Output) -> Result<(), String> {
    if let Some(e) = &p.error {
        return Err(e.clone());
    }
    let mut g = Guard {
        out,
        held: Vec::with_capacity(16),
    };
    let result = g.play(p);
    g.release()?;
    result
}
