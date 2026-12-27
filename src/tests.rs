use super::{engine::*, model::*};
use std::fs;
#[derive(Default)]
struct Sink {
    log: Vec<(u64, Step)>,
    clock: u64,
    total: u64,
    stop: Option<usize>,
    fail: Option<usize>,
    round: u64,
    latched: bool,
}
impl Output for Sink {
    fn reset_clock(&mut self) {
        self.total += self.clock;
        self.clock = 0;
    }
    fn elapsed_ms(&self) -> u64 {
        self.clock
    }
    fn wait(&mut self, t: u64) -> Result<(), String> {
        if t == u64::MAX || Some(self.log.len()) == self.stop {
            return Err("stop".into());
        }
        self.clock = t;
        Ok(())
    }
    fn send(&mut self, s: Step) -> Result<(), String> {
        if Some(self.log.len()) == self.fail {
            self.fail = None;
            return Err("rejected".into());
        }
        self.log.push((self.total + self.clock, s));
        Ok(())
    }
    fn progress(&mut self, round: u64, holding: bool) {
        self.round = round;
        self.latched = holding;
    }
}
fn event(k: u16, kind: Kind) -> Step {
    Step {
        kind,
        ..Step::tap(k, 10, 0)
    }
}
fn make(steps: Vec<Step>) -> Macro {
    let mut m = Macro::new("演示");
    m.steps.list = steps;
    m
}
fn test_dir(case: &str) -> std::path::PathBuf {
    // Windows can reuse process IDs while previous test artifacts still exist.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::current_dir()
        .unwrap()
        .join("build")
        .join(format!("{case}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}
#[test]
fn xml_import_and_atomic_save() {
    let dir = test_dir("import");
    let xml = include_bytes!("../tests/legacy.xml");
    fs::write(dir.join("macros.xml"), xml).unwrap();
    let (store, mut lib, status) = Store::load(&dir).unwrap();
    assert!(status.contains("导入"));
    assert_eq!(lib.items.list.len(), 3);
    assert_eq!(lib.current().name, "三键蓄力");
    assert_eq!(lib.current().steps.list[1].wait, 100);
    assert!(lib.items.list[1].steps.list.is_empty());
    assert_eq!(lib.items.list[1].mode, Mode::Rapid);
    lib.edit().name = "修改后".into();
    store.save(&lib).unwrap();
    assert_eq!(Store::load(&dir).unwrap().1.current().name, "修改后");
    assert_eq!(fs::read(dir.join("macros.xml")).unwrap(), xml);
}
#[test]
fn corrupt_config_preserved() {
    let dir = test_dir("bad");
    fs::write(dir.join("macros.json"), "{").unwrap();
    assert!(Store::load(&dir).is_err());
    assert_eq!(fs::read_to_string(dir.join("macros.json")).unwrap(), "{");
}
#[test]
fn display_alias_is_local_and_path_specific() {
    let mut lib = Library::examples();
    let old = serde_json::to_string(&lib).unwrap();
    assert!(!old.contains("Aliases"));
    lib = serde_json::from_str(&old).unwrap();
    lib.set_alias(r"C:\Demo\Game.exe", "示例游戏");
    let mut restored: Library =
        serde_json::from_str(&serde_json::to_string(&lib).unwrap()).unwrap();
    assert_eq!(restored.alias(r"c:\demo\GAME.EXE"), "示例游戏");
    assert_eq!(restored.alias(r"C:\Other\Game.exe"), "");
    restored.set_alias(r"C:\Demo\Game.exe", "");
    assert_eq!(serde_json::to_string(&restored).unwrap(), old);
}
#[test]
fn roundtrip() {
    let mut lib = Library::examples();
    lib.motion = true;
    lib.edit().hold_trigger = true;
    let text = serde_json::to_string(&lib).unwrap();
    let l: Library = serde_json::from_str(&text).unwrap();
    assert!(l.motion && l.current().hold_trigger);
    assert_eq!(l.current().steps.list, lib.current().steps.list);
}
#[test]
fn default_timing() {
    let lib = Library::examples();
    let p = Plan::new(lib.current());
    assert_eq!(p.length, 1200);
    assert_eq!(p.charge, Some(2));
    let mut out = Sink::default();
    execute(&p, &mut out).unwrap();
    assert_eq!(
        out.log.iter().map(|l| l.0).collect::<Vec<_>>(),
        vec![0, 80, 180, 260, 400, 1200]
    );
}
#[test]
fn rapid_keeps_sequence() {
    let mut m = Library::examples().current().clone();
    m.mode = Mode::Rapid;
    m.rapid_key = 1;
    m.count = 3;
    m.gap = 70;
    let mut out = Sink::default();
    execute(&Plan::new(&m), &mut out).unwrap();
    assert_eq!(out.log.len(), 6);
    assert_eq!(out.log[5].0, 230);
    assert!(out.log.iter().all(|l| l.1.code == 1));
    m.mode = Mode::Once;
    assert_eq!(Plan::new(&m).length, 1200);
}
#[test]
fn finite_loop() {
    let mut out = Sink::default();
    execute(&Plan::new(&Library::examples().items.list[2]), &mut out).unwrap();
    assert_eq!(out.round, 5);
    assert_eq!(out.log.len(), 20);
    assert_eq!(out.log[4].0, 650);
}
#[test]
fn indefinite_loop_stops() {
    let mut m = make(vec![Step::tap(65, 1, 0)]);
    m.mode = Mode::Loop;
    m.gap = 0;
    let mut out = Sink {
        stop: Some(7),
        ..Sink::default()
    };
    assert!(execute(&Plan::new(&m), &mut out).is_err());
    assert_eq!(out.log[6].0, 30);
    assert_eq!(out.log[7].1.kind, Kind::Up);
}
#[test]
fn hold_until_stop() {
    let mut m = Library::examples().current().clone();
    m.latch = true;
    let mut out = Sink::default();
    assert!(execute(&Plan::new(&m), &mut out).is_err());
    assert!(out.latched);
    assert_eq!(out.log[5].1.kind, Kind::Up);
    assert_eq!(out.log[5].1.code, 69);
}
#[test]
fn overlapping_keys_release_in_reverse() {
    let m = make(vec![
        event(162, Kind::Down),
        event(67, Kind::Tap),
        event(162, Kind::Up),
    ]);
    let mut out = Sink {
        stop: Some(2),
        ..Sink::default()
    };
    assert!(execute(&Plan::new(&m), &mut out).is_err());
    assert_eq!(out.log[2].1.code, 67);
    assert_eq!(out.log[3].1.code, 162);
}
#[test]
fn output_failure_releases_key() {
    let m = make(vec![
        event(162, Kind::Down),
        event(67, Kind::Tap),
        event(162, Kind::Up),
    ]);
    let mut out = Sink {
        fail: Some(1),
        ..Sink::default()
    };
    assert!(execute(&Plan::new(&m), &mut out).is_err());
    assert_eq!(out.log[1].1.kind, Kind::Up);
    assert_eq!(out.log[1].1.code, 162);
}
#[test]
fn raw_down_charge() {
    let mut m = make(vec![event(66, Kind::Down)]);
    m.charge = true;
    m.charge_time = 879;
    let p = Plan::new(&m);
    assert_eq!(p.length, 879);
    assert_eq!(p.events.last().unwrap().step.kind, Kind::Up);
    m.latch = true;
    m.mode = Mode::Loop;
    assert!(Plan::new(&m).error.is_some());
}
#[test]
fn reject_unbalanced() {
    for v in [
        vec![],
        vec![event(65, Kind::Up)],
        vec![event(65, Kind::Down)],
        vec![
            event(65, Kind::Down),
            event(65, Kind::Tap),
            event(65, Kind::Up),
        ],
    ] {
        assert!(Plan::new(&make(v)).error.is_some());
    }
}
#[test]
fn record_chord() {
    let mut c = Capture::default();
    for (t, k, kind) in [
        (0, 119, Kind::Down),
        (1, 70, Kind::Up),
        (10, 162, Kind::Down),
        (20, 162, Kind::Down),
        (30, 67, Kind::Down),
        (52, 67, Kind::Up),
    ] {
        c.push(event(k, kind), t);
    }
    let steps = c.finish(65);
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0].wait, 0);
    assert_eq!(steps[1].hold, 22);
    assert_eq!(steps[2].wait, 13);
}
#[test]
fn mouse_drag() {
    let mut c = Capture::default();
    for (t, kind, x) in [
        (0, Kind::Move, 15),
        (20, Kind::Down, 50),
        (40, Kind::Move, 100),
        (60, Kind::Up, 150),
    ] {
        c.push(
            Step {
                x,
                at: true,
                ..event(1, kind)
            },
            t,
        );
    }
    let mut m = make(c.finish(61));
    assert_eq!(m.steps.list.len(), 3);
    m.charge = true;
    let p = Plan::new(&m);
    assert_eq!(p.length, 800);
    assert_eq!(p.events[2].step.kind, Kind::Move);
    assert_eq!(p.events[2].step.x, 150);
    assert!(!p.events[3].step.at);
}
#[test]
fn sampled_motion_and_wheel() {
    let mut c = Capture::default();
    c.motion = true;
    for t in [0, 5, 15, 16] {
        c.push(event(1, Kind::Move), t)
    }
    c.push(
        Step {
            delta: -120,
            ..event(1, Kind::Horizontal)
        },
        21,
    );
    assert_eq!(c.steps.len(), 3);
    assert_eq!(c.steps[2].label(), "左滚120");
}
#[test]
fn reject_bad_data() {
    let mut l = Library::examples();
    l.edit().steps.list[0].code = 120;
    assert!(l.check().is_err());
    for k in RESERVED {
        assert!(!valid_key(k));
    }
    l.edit().steps.list.clear();
    l.edit().gap = MAX_TIME + 1;
    assert!(l.check().is_err());
}
