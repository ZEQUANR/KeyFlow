#![cfg_attr(not(test), windows_subsystem = "windows")]
mod desktop;
mod engine;
mod model;
mod output;
mod program;
mod protection;
mod target;
#[cfg(test)]
mod tests;
mod transfer;
mod ui;
slint::include_modules!();
use crate::{
    desktop::{Desktop, Hooks},
    model::*,
    output::Control,
};
use slint::{CloseRequestResponse, ComponentHandle, Model, Timer, TimerMode};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

struct Play {
    control: Control,
    worker: JoinHandle<Result<(), String>>,
}
struct State {
    lib: Library,
    store: Store,
    desktop: Desktop,
    banner: Banner,
    hooks: Option<Hooks>,
    playback: Option<Play>,
    recording: bool,
    previous: isize,
    consent: bool,
    quitting: bool,
    pending: Vec<Step>,
    incoming: Option<transfer::Import>,
    draft: Step,
    start: Instant,
    ticker: Timer,
    save: Timer,
    dirty: bool,
}
fn status(ui: &Editor, msg: impl AsRef<str>, alert: bool) {
    ui.set_status(msg.as_ref().into());
    ui.set_alert(alert);
}
impl State {
    fn refresh(&mut self, ui: &Editor, sel: i32) {
        ui::render(ui, &self.lib, sel);
        self.dirty = true;
        ui.set_saved("保存中…".into());
        let weak = ui.as_weak();
        self.save.start(
            TimerMode::SingleShot,
            Duration::from_millis(350),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_action("save".into(), 0);
                }
            },
        );
    }
    fn persist(&mut self, ui: &Editor) -> Result<(), String> {
        if self.dirty {
            self.save.stop();
            match self.store.save(&self.lib) {
                Ok(()) => {
                    self.dirty = false;
                    ui.set_saved("已保存到本机".into());
                }
                Err(e) => {
                    ui.set_saved("保存失败".into());
                    return Err(format!("未能保存宏库，{e}"));
                }
            }
        }
        Ok(())
    }
    fn busy(&mut self, ui: &Editor, value: bool) {
        ui.set_busy(value);
        if value {
            self.start = Instant::now();
            let weak = ui.as_weak();
            self.ticker
                .start(TimerMode::Repeated, Duration::from_millis(80), move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_action("tick".into(), 0);
                    }
                });
        } else {
            self.ticker.stop();
            self.hooks.take();
        }
    }
    fn tick(&mut self, ui: &Editor) -> Result<(), String> {
        let elapsed = self.start.elapsed().as_secs();
        if self.recording {
            if self.hooks.is_none() {
                if elapsed < 2 && desktop::window(self.banner.window()).is_err() {
                    return Ok(());
                }
                if let Err(e) = self.arm() {
                    self.end_recording(ui, false);
                    return Err(e);
                }
            }
            self.banner.set_info(
                format!(
                    "录制中   {:02}:{:02}    {} 个动作",
                    elapsed / 60,
                    elapsed % 60,
                    desktop::recorded()
                )
                .into(),
            );
            if output::pressed(123) {
                self.end_recording(ui, false);
            }
        } else if let Some(play) = &self.playback {
            if play.worker.is_finished() {
                let result = self
                    .playback
                    .take()
                    .unwrap()
                    .worker
                    .join()
                    .unwrap_or_else(|_| Err("回放线程异常停止".into()));
                self.busy(ui, false);
                match result {
                    Ok(()) => status(ui, "执行完成", false),
                    Err(e) => status(ui, &e, e != "已停止"),
                }
                if self.quitting {
                    self.quit(ui)?
                }
            } else {
                let (round, holding) = play.control.state();
                let msg = if round == 0 {
                    format!(
                        "{} 秒后运行，请切换到目标窗口。按 F12 取消",
                        3u64.saturating_sub(elapsed)
                    )
                } else if holding {
                    "末键保持中    F12 停止".into()
                } else {
                    format!("正在执行    第 {round} 轮    F12 停止")
                };
                status(ui, msg, false)
            }
        }
        Ok(())
    }
    fn commit(&mut self, ui: &Editor) -> Result<(), String> {
        match ui::read_params(ui, self.lib.edit()) {
            Ok(true) => self.refresh(ui, ui.get_selected()),
            Ok(false) => {}
            Err(e) => {
                ui::numbers(ui, self.lib.current());
                return Err(e);
            }
        }
        Ok(())
    }
    fn play(&mut self, ui: &Editor, button: bool) -> Result<(), String> {
        let rule = self.lib.current().target.clone();
        if rule == Target::Rebind {
            return Err(target::REBIND.into());
        }
        let target = if button {
            None
        } else {
            Some(target::Session::lock(&rule)?)
        };
        self.commit(ui)?;
        self.persist(ui)?;
        let m = self.lib.current();
        let plan = engine::Plan::new(m);
        if let Some(e) = plan.error {
            return Err(e);
        }
        let hold = m.hold_trigger && !button;
        let ctrl = Control::new(!rule.is_any())?;
        if let Some(t) = target {
            ctrl.watch(t)?
        }
        let hooks = Hooks::install(false, Some((ctrl.clone(), hold)))?;
        let worker_ctrl = ctrl.clone();
        let worker = thread::Builder::new()
            .name("keyflow-play".into())
            .spawn(move || output::run(plan, worker_ctrl, hold, rule))
            .map_err(err)?;
        self.playback = Some(Play {
            control: ctrl,
            worker,
        });
        self.hooks = Some(hooks);
        self.busy(ui, true);
        status(
            ui,
            if button {
                "3 秒后运行，请切换到目标窗口。按 F12 取消"
            } else {
                "正在执行"
            },
            false,
        );
        Ok(())
    }
    fn record(&mut self, ui: &Editor) -> Result<(), String> {
        if !self.consent {
            self.desktop.restore();
            ui::dialog(
                ui,
                "consent",
                "开始键鼠录制",
                "录制期间会记录各窗口中的按键和鼠标操作。请勿输入密码、验证码等敏感信息。\n\nF8 结束并预览，F12 丢弃。只有确认保留的录制才会保存到本机。",
                "开始录制",
            );
            return Ok(());
        }
        self.persist(ui)?;
        self.banner.set_info("准备录制…".into());
        self.desktop.hide();
        self.previous = desktop::foreground();
        self.banner
            .window()
            .set_position(slint::PhysicalPosition::new(
                (unsafe { GetSystemMetrics(SM_CXSCREEN) } - 396) / 2,
                8,
            ));
        if let Err(e) = self.banner.show() {
            self.desktop.restore();
            return Err(err(e));
        }
        self.recording = true;
        self.busy(ui, true);
        status(ui, "正在录制    F8 结束，F12 丢弃", false);
        Ok(())
    }
    fn arm(&mut self) -> Result<(), String> {
        let previous = self.previous;
        let h = desktop::window(self.banner.window())?;
        unsafe {
            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
                return Err("录制提示条不可见，已取消录制".into());
            }
            SetWindowLongW(
                h,
                GWL_EXSTYLE,
                GetWindowLongW(h, GWL_EXSTYLE) | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as i32,
            );
            SetWindowPos(
                h,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            if previous != 0 && !output::own_window(previous as _) {
                SetForegroundWindow(previous as _);
            }
        }
        self.hooks = Some(Hooks::install(self.lib.motion, None)?);
        self.start = Instant::now();
        Ok(())
    }
    fn end_recording(&mut self, ui: &Editor, keep: bool) {
        if !self.recording {
            return;
        }
        self.recording = false;
        self.pending = match self.hooks.take() {
            Some(h) if keep => h.finish(),
            _ => vec![],
        };
        self.busy(ui, false);
        let _ = self.banner.hide();
        self.desktop.restore();
        if self.pending.is_empty() {
            status(
                ui,
                if keep {
                    "没有录到动作"
                } else {
                    "已丢弃录制"
                },
                false,
            );
            return;
        }
        let preview = self
            .pending
            .iter()
            .take(8)
            .map(|s| s.label())
            .collect::<Vec<_>>()
            .join("  →  ");
        let limit = if self.pending.len() >= RECORD_LIMIT {
            "已达到录制上限。"
        } else {
            ""
        };
        let note = format!(
            "共 {} 个动作，用时 {:.1} 秒。{limit}\n\n{preview}{}\n\n保留后保存到本机，取消将丢弃。",
            self.pending.len(),
            self.start.elapsed().as_secs_f32(),
            if self.pending.len() > 8 { " …" } else { "" }
        );
        status(ui, "录制结束", false);
        ui::dialog(ui, "keep", "录制完成", &note, "保留为新宏");
    }
    fn stop(&mut self, ui: &Editor) {
        if self.recording {
            self.end_recording(ui, false);
        }
        if let Some(p) = &self.playback {
            p.control.stop();
        }
    }
    fn quit(&mut self, ui: &Editor) -> Result<(), String> {
        self.stop(ui);
        if self.playback.is_some() {
            self.quitting = true;
            return Ok(());
        }
        self.quitting = false;
        if let Err(e) = self.persist(ui) {
            self.desktop.restore();
            ui::dialog(
                ui,
                "force",
                "保存失败",
                &format!("{e}\n退出将丢失未保存的更改。"),
                "仍然退出",
            );
            return Ok(());
        }
        slint::quit_event_loop().map_err(err)
    }
    fn choose_macro_file(&self, suggested: Option<&str>) -> Result<Option<PathBuf>, String> {
        if check_ui() {
            return Ok(Some(self.store.path.with_file_name("roundtrip.json")));
        }
        self.desktop.macro_file(suggested)
    }
    fn confirm(&mut self, ui: &Editor) -> Result<(), String> {
        let mut i = ui.get_selected();
        match ui.get_dialog().as_str() {
            "target" => {
                let path = ui.get_program_path();
                let next = if ui.get_clear_target() {
                    Target::Any
                } else if Target::valid_path(&path) {
                    Target::Program(path.into())
                } else {
                    return Err("请从列表选择程序或浏览 EXE 文件".into());
                };
                let mut previous_alias = None;
                if let Target::Program(path) = &next {
                    let alias = ui.get_local_alias();
                    let name = alias.trim();
                    if name.chars().count() > 32 || name.chars().any(char::is_control) {
                        return Err("中文备注最多 32 个字符，请勿使用控制字符".into());
                    }
                    previous_alias = Some((path.clone(), self.lib.alias(path).to_owned()));
                    self.lib.set_alias(path, name);
                }
                let old = std::mem::replace(&mut self.lib.edit().target, next);
                if let Err(e) = self.store.save(&self.lib) {
                    self.lib.edit().target = old;
                    if let Some((path, name)) = previous_alias {
                        self.lib.set_alias(&path, &name);
                    }
                    return Err(format!("未能保存，原设置保持不变。{e}"));
                }
                ui::close_target(ui);
                ui::render(ui, &self.lib, i);
                ui.set_saved("已保存到本机".into());
                return Ok(());
            }
            "export" => {
                let all = ui.get_export_all();
                let suggested = transfer::filename(&self.lib, all);
                let Some(path) = self.choose_macro_file(Some(&suggested))? else {
                    return Ok(());
                };
                let count = transfer::export(&self.store, &self.lib, &path, all)?;
                ui.set_dialog("".into());
                status(
                    ui,
                    format!("已导出 {count} 个宏到 {}", path.display()),
                    false,
                );
                return Ok(());
            }
            "import" => {
                let count = self
                    .incoming
                    .as_mut()
                    .ok_or("请重新选择宏文件")?
                    .apply(&self.store, &mut self.lib)?;
                self.incoming = None;
                ui.set_dialog("".into());
                ui::render(ui, &self.lib, -1);
                ui.set_saved("已保存到本机".into());
                if !ui.get_rebind() {
                    status(
                        ui,
                        format!("已导入 {count} 个宏，请核对动作后再运行"),
                        false,
                    );
                }
                return Ok(());
            }
            "new" | "rename" => {
                let name = ui.get_name();
                let name = name.trim();
                if name.is_empty() || name.chars().count() > 60 {
                    return Err("请填写 1 至 60 个字符的名称".into());
                }
                if ui.get_dialog() == "new" {
                    self.lib.add(Macro::new(name));
                    i = -1;
                } else {
                    self.lib.edit().name = name.into();
                }
            }
            "remove" => {
                self.lib.items.list.remove(self.lib.index);
                if self.lib.items.list.is_empty() {
                    self.lib.add(Macro::new("新建宏"));
                }
                self.lib.index = self.lib.index.min(self.lib.items.list.len() - 1);
                i = -1;
            }
            "add" | "edit" => {
                let s = ui::read_step(ui, self.draft)?;
                let list = &mut self.lib.edit().steps.list;
                if ui.get_dialog() == "add" {
                    i = list.len() as i32;
                    list.push(s);
                } else {
                    *list.get_mut(i as usize).ok_or("请先选中动作")? = s;
                }
            }
            "rapid" => {
                let m = self.lib.edit();
                m.rapid_key = self.draft.code;
                m.rapid_extended = self.draft.extended;
                i = 0;
            }
            "keep" => {
                let mut m = Macro::new(format!("录制 {}", self.lib.items.list.len() + 1));
                m.steps.list = std::mem::take(&mut self.pending);
                self.lib.add(m);
                i = -1;
            }
            "consent" => {
                self.consent = true;
                ui.set_dialog("".into());
                return self.record(ui);
            }
            "force" => return slint::quit_event_loop().map_err(err),
            _ => {
                ui.set_dialog("".into());
                return Ok(());
            }
        }
        ui.set_dialog("".into());
        self.refresh(ui, i);
        Ok(())
    }
    fn handle(&mut self, ui: &Editor, action: &str, n: i32) -> Result<(), String> {
        match action {
            "tick" => return self.tick(ui),
            "save" => return self.persist(ui),
            "quit" => return self.quit(ui),
            "close" => {
                self.stop(ui);
                if ui.get_dialog().is_empty() && !ui.get_busy() {
                    self.commit(ui)?;
                    self.persist(ui)?;
                }
                if !self.desktop.tray {
                    return self.quit(ui);
                }
                desktop::picker(false);
                ui.set_picking(false);
                self.desktop.hide();
                return Ok(());
            }
            "restore" => {
                if !self.recording {
                    self.desktop.restore();
                }
                return Ok(());
            }
            "stop" => {
                self.stop(ui);
                return Ok(());
            }
            "record" | "limit" if self.recording => {
                self.end_recording(ui, true);
                return Ok(());
            }
            "hot-run" if self.playback.is_some() => {
                self.stop(ui);
                return Ok(());
            }
            _ => {}
        }
        if ui.get_busy() {
            return Ok(());
        }
        if !ui.get_dialog().is_empty() {
            if ui.get_dialog() == "target" {
                let path = match action {
                    "cancel" => {
                        ui::close_target(ui);
                        return Ok(());
                    }
                    "confirm" => return self.confirm(ui),
                    "program" => {
                        ui.get_programs()
                            .row_data(n as usize)
                            .ok_or("请重新选择程序")?
                            .path
                    }
                    "browse" => {
                        let Some(path) = self.desktop.program_file()? else {
                            return Ok(());
                        };
                        let path = path
                            .into_os_string()
                            .into_string()
                            .map_err(|_| "无法识别文件路径")?;
                        if !Target::valid_path(&path) {
                            return Err("请选择 EXE 文件".into());
                        }
                        path.into()
                    }
                    "clear-target" if ui.get_restricted() => Default::default(),
                    _ => return Ok(()),
                };
                if ui.get_program_path() != path {
                    ui.set_local_alias(self.lib.alias(&path).into());
                    ui.set_program_path(path);
                }
                ui.set_clear_target(action == "clear-target");
                ui.set_warning("".into());
                return Ok(());
            }
            match action {
                "cancel" => {
                    self.pending.clear();
                    self.incoming = None;
                    desktop::picker(false);
                    ui.set_picking(false);
                    ui.set_dialog("".into());
                }
                "confirm" if !ui.get_picking() => return self.confirm(ui),
                "pick" => {
                    desktop::picker(true);
                    ui.set_picking(true);
                    ui.set_warning("".into());
                }
                "picked" | "record" | "hot-run" if ui.get_picking() => {
                    desktop::picker(false);
                    ui.set_picking(false);
                    if action != "picked" {
                        return Err("F8、F9、F12 为保留键".into());
                    }
                    if n == 0 {
                        return Ok(());
                    }
                    let code = (n & 255) as u16;
                    if !valid_key(code) {
                        return Err("请换用其他按键".into());
                    }
                    self.draft.code = code;
                    self.draft.extended = n & 256 != 0;
                    ui::key(ui, code);
                    ui.set_warning("".into());
                }
                _ => {}
            }
            return Ok(());
        }
        if action == "params" {
            return self.commit(ui);
        }
        if matches!(action, "run" | "hot-run") {
            return self.play(ui, action == "run");
        }
        self.commit(ui)?;
        let mut i = ui.get_selected();
        let m = self.lib.current();
        match action {
            "target" => {
                self.persist(ui)?;
                let windows = if check_ui() {
                    vec![
                        (r"C:\Demo\Game.exe".into(), "演示窗口".into()),
                        (r"C:\Other\Game.exe".into(), "Other".into()),
                    ]
                } else {
                    target::running()
                };
                ui::target_dialog(ui, &self.lib, windows);
                if !check_ui() {
                    ui::load_program_resources(ui)
                }
                return Ok(());
            }
            "export" => {
                self.persist(ui)?;
                ui::export_dialog(ui);
                return Ok(());
            }
            "import" => {
                self.persist(ui)?;
                let Some(path) = self.choose_macro_file(None)? else {
                    return Ok(());
                };
                let batch = transfer::Import::read(&path, &self.lib)?;
                ui::dialog(ui, "import", "确认导入", &batch.summary(), "导入宏");
                self.incoming = Some(batch);
                return Ok(());
            }
            "record" => return self.record(ui),
            "help" => {
                ui::dialog(
                    ui,
                    "help",
                    "使用说明",
                    "F8 录制或结束，F9 在目标窗口执行，F12 停止。回放中切换窗口会自动停止。\n\n双击动作可编辑。组合键可拆成按下、敲击、松开。循环重复整组，连发只重复一个键，次数 0 表示持续重复。\n\n末键蓄力会覆盖最后一次按下的时长。单次模式支持保持到停止。\n\n关闭窗口可收至托盘，右键托盘图标退出。已保留的宏以明文保存于本机。",
                    "知道了",
                );
                return Ok(());
            }
            "select" if (n as usize) < self.lib.items.list.len() => {
                self.lib.index = n as usize;
                i = -1;
            }
            "new" | "rename" => {
                ui.set_name(if action == "new" {
                    format!("新建宏 {}", self.lib.items.list.len() + 1).into()
                } else {
                    m.name.as_str().into()
                });
                ui::dialog(
                    ui,
                    action,
                    if action == "new" {
                        "新建宏"
                    } else {
                        "重命名"
                    },
                    "",
                    "确定",
                );
                return Ok(());
            }
            "remove" => {
                ui::dialog(
                    ui,
                    "remove",
                    "删除宏",
                    &format!("确定删除“{}”及全部动作吗？", m.name),
                    "删除",
                );
                return Ok(());
            }
            "copy" => {
                let mut copy = m.clone();
                copy.name.push_str(" 副本");
                self.lib.add(copy);
                i = -1;
            }
            "mode" => {
                let m = self.lib.edit();
                m.mode = match n {
                    1 => Mode::Loop,
                    2 => Mode::Rapid,
                    _ => Mode::Once,
                };
                if m.mode == Mode::Loop {
                    m.latch = false
                }
                i = -1;
            }
            "charge" => self.lib.edit().charge = !m.charge,
            "latch" => self.lib.edit().latch = n == 1 && m.mode == Mode::Once,
            "trigger" => self.lib.edit().hold_trigger = n == 1,
            "motion" => self.lib.motion = !self.lib.motion,
            "row" | "row-edit" | "edit" | "add" => {
                if action.starts_with("row") {
                    if n < 0 || n as usize >= m.active().len() {
                        return Ok(());
                    }
                    i = n;
                    ui::select(ui, &engine::Plan::new(m), m, i);
                    if action == "row" {
                        return Ok(());
                    }
                }
                let how = if m.mode == Mode::Rapid {
                    "rapid"
                } else if action == "add" {
                    "add"
                } else {
                    "edit"
                };
                self.draft = match how {
                    "rapid" => m.rapid(),
                    "add" => {
                        if m.steps.list.len() >= MAX_STEPS {
                            return Err("已达到 20000 个动作上限".into());
                        }
                        Step::tap(65, 60, if m.steps.list.is_empty() { 0 } else { 100 })
                    }
                    _ => *m.steps.list.get(i as usize).ok_or("请选中动作")?,
                };
                ui::edit_step(ui, self.draft, how);
                return Ok(());
            }
            "up" | "down" | "delete"
                if m.mode != Mode::Rapid && i >= 0 && (i as usize) < m.steps.list.len() =>
            {
                let list = &mut self.lib.edit().steps.list;
                if action == "delete" {
                    list.remove(i as usize);
                    i = i.min(list.len() as i32 - 1);
                } else {
                    let j = if action == "up" { i - 1 } else { i + 1 };
                    if j >= 0 && (j as usize) < list.len() {
                        list.swap(i as usize, j as usize);
                        i = j;
                    }
                }
            }
            _ => return Ok(()),
        }
        self.refresh(ui, i);
        Ok(())
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(p) = &self.playback {
            p.control.stop();
        }
    }
}

fn check_ui() -> bool {
    std::env::args().any(|a| a == "--check-ui")
}
fn app() -> Result<(), String> {
    let ui = Editor::new().map_err(err)?;
    #[cfg(feature = "png")]
    if std::env::args().any(|s| s == "--preview") {
        return ui::previews(&ui);
    }
    let checking = check_ui();
    let _lock = if checking {
        None
    } else {
        Some(desktop::Instance::lock()?)
    };
    let dir = if checking {
        ui.window()
            .set_position(slint::PhysicalPosition::new(-20000, -20000));
        std::env::temp_dir().join(format!(
            "KeyFlow-check-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    } else {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("无法找到用户数据目录")?)
            .join("KeyFlow")
    };
    let (store, lib, saved) = Store::load(&dir).map_err(|e| {
        format!(
            "无法读取或初始化宏库，未覆盖旧文件。\n{}\n{e}",
            dir.display()
        )
    })?;
    ui::render(&ui, &lib, -1);
    ui.set_saved(saved.into());
    ui.show().map_err(err)?;
    // Winit creates HWNDs after the event loop is resumed.
    let result = Rc::new(RefCell::new(None));
    let handle = ui.clone_strong();
    let init = result.clone();
    wait_for_window(handle, Instant::now(), move |ready| {
        let attached = connect(ready, dir, lib, store, checking);
        if attached.is_err() {
            let _ = slint::quit_event_loop();
        }
        init.replace(Some(attached));
    });
    slint::run_event_loop().map_err(err)?;
    if let Some(Err(e)) = result.take() {
        return Err(e);
    }
    Ok(())
}
fn wait_for_window(ui: Editor, start: Instant, connect: impl FnOnce(Editor) + 'static) {
    Timer::single_shot(Duration::from_millis(20), move || {
        if desktop::window(ui.window()).is_ok() || start.elapsed() >= Duration::from_secs(3) {
            connect(ui);
        } else {
            wait_for_window(ui, start, connect);
        }
    });
}
fn connect(
    ui: Editor,
    dir: PathBuf,
    lib: Library,
    store: Store,
    checking: bool,
) -> Result<Rc<RefCell<State>>, String> {
    let banner = Banner::new().map_err(err)?;
    let weak = ui.as_weak();
    let desktop = Desktop::new(
        desktop::window(ui.window())?,
        Box::new(move |s, n| {
            if !checking && let Some(ui) = weak.upgrade() {
                ui.invoke_action(s.into(), n)
            }
        }),
    )?;
    if desktop.keys != [true, true] {
        status(
            &ui,
            "F8 或 F9 已被占用，请退出冲突软件并重启键序。可用按钮启动。",
            true,
        );
    } else if !desktop.tray {
        status(&ui, "无法创建托盘图标，关闭窗口将退出应用", true);
    }
    let weak = ui.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_action("close".into(), 0);
        }
        CloseRequestResponse::KeepWindowShown
    });
    let weak = ui.as_weak();
    banner.on_end(move |keep| {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_action(if keep { "limit" } else { "stop" }.into(), 0)
        }
    });
    let weak = ui.as_weak();
    banner.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_action("stop".into(), 0);
        }
        CloseRequestResponse::KeepWindowShown
    });
    let state = Rc::new(RefCell::new(State {
        lib,
        store,
        desktop,
        banner,
        hooks: None,
        playback: None,
        recording: false,
        previous: 0,
        consent: false,
        quitting: false,
        pending: vec![],
        incoming: None,
        draft: Step::tap(65, 60, 0),
        start: Instant::now(),
        ticker: Timer::default(),
        save: Timer::default(),
        dirty: false,
    }));
    let weak = ui.as_weak();
    let weak_state = Rc::downgrade(&state);
    ui.on_action(move |s, n| {
        if let (Some(ui), Some(state)) = (weak.upgrade(), weak_state.upgrade())
            && let Ok(mut state) = state.try_borrow_mut()
            && let Err(e) = state.handle(&ui, &s, n)
        {
            if ui.get_dialog().is_empty() {
                status(&ui, e, true)
            } else {
                ui.set_warning(e.into());
            }
        }
    });
    if checking {
        let handle = ui.as_weak();
        Timer::single_shot(Duration::from_millis(3500), move || {
            let ui = handle.unwrap();
            let action = |s: &str, n| ui.invoke_action(s.into(), n);
            action("row", 1);
            action("up", 0);
            action("latch", 1);
            assert!(ui.get_latch());
            action("mode", 1);
            assert!(!ui.get_latch());
            action("mode", 2);
            assert_eq!(ui.get_steps().row_count(), 1);
            action("mode", 0);
            assert_eq!(ui.get_steps().row_count(), 3);
            action("add", 0);
            ui.set_wait("200".into());
            action("confirm", 0);
            assert_eq!(ui.get_steps().row_count(), 4);
            action("target", 0);
            assert_eq!(ui.get_programs().row_data(0).unwrap().name, "演示窗口");
            action("program", 0);
            ui.set_local_alias("示例游戏".into());
            action("confirm", 0);
            assert_eq!(ui.get_target_label(), "示例游戏");
            // Test installation on the UI thread without playing a macro.
            drop(Hooks::install(false, Some((Control::new(true).unwrap(), false))).unwrap());
            action("target", 0);
            assert_eq!(ui.get_programs().row_data(0).unwrap().name, "示例游戏");
            assert_eq!(ui.get_local_alias(), "示例游戏");
            action("program", 1);
            assert!(ui.get_local_alias().is_empty());
            action("program", 0);
            assert_eq!(ui.get_local_alias(), "示例游戏");
            action("clear-target", 0);
            action("cancel", 0);
            assert!(ui.get_restricted());
            action("export", 0);
            assert_eq!(ui.get_dialog(), "export");
            assert!(!ui.get_export_all());
            action("confirm", 0);
            assert!(dir.join("roundtrip.json").exists());
            assert!(
                !std::fs::read_to_string(dir.join("roundtrip.json"))
                    .unwrap()
                    .contains("示例游戏")
            );
            action("import", 0);
            assert_eq!(ui.get_dialog(), "import");
            action("cancel", 0);
            assert_eq!(ui.get_library().row_count(), 3);
            action("import", 0);
            action("confirm", 0);
            assert_eq!(ui.get_library().row_count(), 4);
            assert_eq!(ui.get_title_text(), "三键蓄力 (2)");
            assert!(ui.get_rebind());
            action("run", 0);
            assert_eq!(ui.get_status(), target::REBIND);
            action("hot-run", 0);
            assert_eq!(ui.get_status(), target::REBIND);
            assert_eq!(ui.get_steps().row_count(), 4);
            assert!(!ui.get_busy());
            action("new", 0);
            ui.set_name("测试".into());
            action("confirm", 0);
            assert_eq!(ui.get_title_text(), "测试");
            action("save", 0);
            let (_, lib, _) = Store::load(&dir).unwrap();
            assert_eq!(lib.current().name, "测试");
            assert_eq!(lib.alias(r"C:\Demo\Game.exe"), "示例游戏");
            assert_eq!(lib.alias(r"C:\Other\Game.exe"), "");
            assert_eq!(
                lib.items.list[0].target,
                Target::Program(r"C:\Demo\Game.exe".into())
            );
            assert_eq!(lib.items.list[3].target, Target::Rebind);
            assert_eq!(lib.current().target, Target::Any);
            assert_eq!(lib.items.list[0].steps.list[0].code, 87);
            assert_eq!(lib.items.list[0].steps.list[3].wait, 200);
            assert_eq!(lib.items.list[3].steps.list, lib.items.list[0].steps.list);
            let _ = std::fs::remove_file(dir.join("roundtrip.json"));
            let _ = std::fs::remove_file(dir.join("macros.json"));
            let _ = std::fs::remove_dir(dir);
            action("quit", 0);
        });
    }
    Ok(state)
}
fn main() {
    if check_ui() {
        std::panic::set_hook(Box::new(|e| {
            eprintln!("{e}");
            std::process::exit(3)
        }));
    }
    if let Err(e) = app() {
        if check_ui() {
            eprintln!("{e}");
            std::process::exit(2);
        }
        #[cfg(feature = "png")]
        if std::env::args().any(|s| s == "--preview") {
            let _ = std::fs::write("build/preview-error.txt", e);
            std::process::exit(1);
        }
        desktop::message(&e);
    }
}
