use super::*;
use crate::engine::Plan;
use crate::model::*;
use slint::{ModelRc, SharedString, VecModel};
use std::rc::Rc;
fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(v)).into()
}

pub fn render(ui: &Editor, lib: &Library, index: i32) {
    let m = lib.current();
    let label = match &m.target {
        Target::Program(path) if !lib.alias(path).is_empty() => lib.alias(path),
        Target::Program(path) => program::known(path).unwrap_or_else(|| m.target.label()),
        _ => m.target.label(),
    };
    ui.set_target_label(label.into());
    ui.set_restricted(!m.target.is_any());
    ui.set_rebind(m.target == Target::Rebind);
    let p = Plan::new(m);
    ui.set_library(model(
        lib.items
            .list
            .iter()
            .map(|m| Item {
                name: m.name.as_str().into(),
                symbol: match m.mode {
                    Mode::Once => "\u{e765}",
                    Mode::Loop => "\u{e8ee}",
                    Mode::Rapid => "\u{e945}",
                }
                .into(),
                detail: match m.mode {
                    Mode::Rapid => format!("{} · 连发", key_name(m.rapid_key)),
                    _ => format!(
                        "{} 个动作 · {}",
                        m.steps.list.len(),
                        if m.mode == Mode::Once {
                            "单次"
                        } else {
                            "循环"
                        }
                    ),
                }
                .into(),
            })
            .collect(),
    ));
    ui.set_current(lib.index as i32);
    ui.set_title_text(m.name.as_str().into());
    ui.set_motion(lib.motion);
    ui.set_mode(m.mode as i32);
    ui.set_held(m.hold_trigger);
    ui.set_latch(m.latch);
    ui.set_charge(m.charge);
    ui.set_rapid_key(key_name(m.rapid_key).into());
    numbers(ui, m);
    let steps = m.active();
    ui.set_steps(model(
        steps
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let charged = Some(i) == p.charge;
                Row {
                    key: s.label().into(),
                    verb: s.verb().into(),
                    wait: format!("{} ms", s.wait).into(),
                    charged,
                    coord: if s.position() {
                        format!("{}, {}", s.x, s.y).into()
                    } else {
                        Default::default()
                    },
                    hold: if charged && p.latch {
                        "保持".into()
                    } else if charged || s.kind == Kind::Tap {
                        format!("{} ms", if charged { m.charge_time } else { s.hold }).into()
                    } else {
                        "–".into()
                    },
                }
            })
            .collect(),
    ));
    ui.set_charge_hint(match p.charge {
        None => "添加按键后可设置蓄力。".into(),
        Some(i) => format!(
            "末键 {} 将{}",
            steps[i].label(),
            if m.latch {
                "保持至停止。".to_owned()
            } else {
                format!("按住 {} 毫秒。", m.charge_time)
            }
        )
        .into(),
    });
    ui.set_summary(if p.latch {
        "保持到停止".into()
    } else if m.mode == Mode::Rapid {
        format!(
            "每秒约 {:.1} 次",
            1000.0 / (p.length + m.gap as u64).max(10) as f64
        )
        .into()
    } else {
        format!("单轮 {:.2} 秒", p.length as f64 / 1000.).into()
    });
    let length = p.length.max(p.bars.last().map_or(0, |b| b.end)).max(1);
    ui.set_ticks(model(
        (0..=4)
            .map(|i| {
                if p.latch && i == 4 {
                    "保持".into()
                } else if length >= 1000 {
                    format!("{:.2}s", length as f64 * i as f64 / 4000.).into()
                } else {
                    format!("{}ms", (length * i + 2) / 4).into()
                }
            })
            .collect(),
    ));
    select(ui, &p, m, index);
    if ui.get_rebind() {
        status(ui, target::REBIND, true);
        return;
    }
    ui.set_alert(p.error.is_some() && !steps.is_empty());
    ui.set_status(
        p.error
            .unwrap_or_else(|| "就绪    在目标窗口按 F9 运行，按 F12 停止".into())
            .into(),
    );
}
pub fn numbers(ui: &Editor, m: &Macro) {
    ui.set_gap(m.gap.to_string().into());
    ui.set_charge_time(m.charge_time.to_string().into());
    ui.set_count(m.count.to_string().into());
    ui.set_rapid_time(m.rapid_time.to_string().into());
}
pub fn select(ui: &Editor, p: &Plan, m: &Macro, index: i32) {
    ui.set_selected(index);
    let steps = m.active();
    let length = p.length.max(p.bars.last().map_or(0, |b| b.end)).max(1);
    let start = p
        .bars
        .iter()
        .position(|b| b.index as i32 == index)
        .unwrap_or(0)
        .saturating_sub(1)
        .min(p.bars.len().saturating_sub(3));
    ui.set_lanes(model(
        p.bars
            .iter()
            .skip(start)
            .take(3)
            .map(|b| {
                let charged = Some(b.index) == p.charge;
                Lane {
                    index: b.index as i32,
                    charged,
                    name: steps[b.index].label().into(),
                    start: b.start as f32 / length as f32,
                    size: (b.end - b.start) as f32 / length as f32,
                    label: if charged && p.latch {
                        "保持到停止".into()
                    } else {
                        format!(
                            "{}{} ms",
                            if charged { "蓄力  " } else { "" },
                            b.end - b.start
                        )
                        .into()
                    },
                }
            })
            .collect(),
    ));
    ui.invoke_reveal(index);
}
pub fn num(s: SharedString, min: u32, max: u32, label: &str) -> Result<u32, String> {
    s.trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n >= min && *n <= max)
        .ok_or_else(|| format!("{label}应为 {min} 至 {max} 的整数"))
}
pub fn read_params(ui: &Editor, m: &mut Macro) -> Result<bool, String> {
    let values = (
        num(ui.get_gap(), 0, MAX_TIME, "间隔")?,
        num(ui.get_count(), 0, 99999, "次数")?,
        num(ui.get_rapid_time(), 1, MAX_TIME, "按住时长")?,
        num(ui.get_charge_time(), 1, MAX_TIME, "蓄力时长")?,
    );
    if values == (m.gap, m.count, m.rapid_time, m.charge_time) {
        return Ok(false);
    }
    (m.gap, m.count, m.rapid_time, m.charge_time) = values;
    Ok(true)
}
pub fn dialog(ui: &Editor, kind: &str, heading: &str, note: &str, ok: &str) {
    ui.invoke_unfocus();
    ui.set_heading(heading.into());
    ui.set_note(note.into());
    ui.set_confirm(ok.into());
    ui.set_warning("".into());
    ui.set_dialog(kind.into());
}
pub fn target_dialog(ui: &Editor, lib: &Library, windows: Vec<(String, String)>) {
    ui.set_clear_target(false);
    ui.set_program_path(if let Target::Program(path) = &lib.current().target {
        path.as_str().into()
    } else {
        Default::default()
    });
    ui.set_local_alias(lib.alias(&ui.get_program_path()).into());
    ui.set_programs(model(
        windows
            .into_iter()
            .map(|(path, caption)| {
                let alias = lib.alias(&path);
                ProgramRow {
                    name: if alias.is_empty() {
                        program::display_name(&path, &caption, "").into()
                    } else {
                        alias.into()
                    },
                    custom: !alias.is_empty(),
                    file: program::filename(&path).into(),
                    path: path.into(),
                    ..Default::default()
                }
            })
            .collect(),
    ));
    dialog(
        ui,
        "target",
        "指定目标程序",
        "按 EXE 路径绑定，图标和名称仅供辨认。失焦或退出即停，切回后需手动启动。增强保护会拦截宏中的 Win 键、Alt + F4 和 Shift + Delete。",
        "保存设置",
    );
}
fn apply_resources(ui: &Editor, i: usize, path: &str, description: &str, pixels: Option<Vec<u8>>) {
    let rows = ui.get_programs();
    let Some(mut row) = rows.row_data(i) else {
        return;
    };
    if row.path != path {
        return;
    }
    if !row.custom && !description.is_empty() {
        row.name = program::display_name(path, &row.name, description).into();
    }
    if let Some(pixels) = pixels {
        let mut image =
            slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(program::SIZE, program::SIZE);
        image.make_mut_bytes().copy_from_slice(&pixels);
        row.icon = slint::Image::from_rgba8_premultiplied(image);
    }
    rows.set_row_data(i, row);
}

// File resources can be on slow drives. Show captions immediately and
// populate each row in place, keeping the selected path and order stable.
pub fn load_program_resources(ui: &Editor) {
    let paths: Vec<_> = ui
        .get_programs()
        .iter()
        .map(|row| row.path.to_string())
        .collect();
    let weak = ui.as_weak();
    let _ = std::thread::Builder::new()
        .name("keyflow-icons".into())
        .spawn(move || {
            for (i, path) in paths.into_iter().enumerate() {
                let (description, pixels) = program::resources(&path);
                if weak
                    .upgrade_in_event_loop(move |ui| {
                        apply_resources(&ui, i, &path, &description, pixels)
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
}
pub fn close_target(ui: &Editor) {
    ui.set_dialog("".into());
    ui.set_programs(Default::default());
    ui.set_program_path(Default::default());
    ui.set_local_alias(Default::default());
    ui.set_clear_target(false);
}
pub fn export_dialog(ui: &Editor) {
    ui.set_export_all(false);
    dialog(
        ui,
        "export",
        "导出宏",
        "JSON 文件保留动作和执行设置，不包含目标程序路径。受限宏导入后需重新指定程序。分享前请检查敏感内容。",
        "选择保存位置",
    );
}
pub fn edit_step(ui: &Editor, s: Step, how: &str) {
    ui.set_kind(s.kind as i32);
    ui.set_at(s.at);
    ui.set_px(s.x.to_string().into());
    ui.set_py(s.y.to_string().into());
    ui.set_hold(s.hold.to_string().into());
    ui.set_wait(s.wait.to_string().into());
    ui.set_delta(s.delta.to_string().into());
    key(ui, s.code);
    dialog(
        ui,
        how,
        match how {
            "rapid" => "更换连发键",
            "add" => "添加动作",
            _ => "编辑动作",
        },
        "",
        "确定",
    );
}
pub fn key(ui: &Editor, k: u16) {
    ui.set_key_name(key_name(k).into());
    ui.set_mouse_key(mouse(k));
}
pub fn read_step(ui: &Editor, mut s: Step) -> Result<Step, String> {
    s.kind = *Kind::ALL
        .get(ui.get_kind() as usize)
        .ok_or("请先选择动作")?;
    s.wait = num(ui.get_wait(), 0, MAX_TIME, "等待时间")?;
    if s.kind == Kind::Tap {
        s.hold = num(ui.get_hold(), 1, MAX_TIME, "按住时长")?
    }
    if matches!(s.kind, Kind::Wheel | Kind::Horizontal) {
        s.delta = ui.get_delta().trim().parse().map_err(|_| "请输入滚动量")?;
        if s.delta == 0 {
            return Err("滚动量不能为 0".into());
        }
    }
    s.at = s.kind == Kind::Move || ui.get_at() && (!s.kind.button() || mouse(s.code));
    if s.at {
        s.x = ui.get_px().trim().parse().map_err(|_| "横坐标应为整数")?;
        s.y = ui.get_py().trim().parse().map_err(|_| "纵坐标应为整数")?;
    }
    if !s.valid() {
        return Err("请检查动作参数".into());
    }
    Ok(s)
}

#[cfg(feature = "png")]
pub fn previews(ui: &Editor) -> Result<(), String> {
    use std::{fs::File, io::BufWriter};
    fn shot(ui: &Editor, path: &str) -> Result<(), String> {
        let img = ui.window().take_snapshot().map_err(err)?;
        let mut enc = png::Encoder::new(
            BufWriter::new(File::create(path).map_err(err)?),
            img.width(),
            img.height(),
        );
        enc.set_color(png::ColorType::Rgba);
        enc.write_header()
            .map_err(err)?
            .write_image_data(img.as_bytes())
            .map_err(err)
    }
    let mut lib = Library::examples();
    ui.window().set_size(slint::LogicalSize::new(1060., 674.));
    render(ui, &lib, -1);
    ui.set_saved("已保存到本机".into());
    let demo = r"C:\Demo\Game.exe";
    lib.edit().target = Target::Program(demo.into());
    lib.set_alias(demo, "示例游戏");
    render(ui, &lib, -1);
    shot(ui, "build/rust.png")?;
    target_dialog(
        ui,
        &lib,
        vec![
            (demo.into(), "Demo".into()),
            (r"C:\Windows\System32\notepad.exe".into(), "Notepad".into()),
            (r"C:\Windows\explorer.exe".into(), "Explorer".into()),
        ],
    );
    for (i, row) in ui.get_programs().iter().enumerate() {
        let icon = if i == 0 {
            std::env::current_exe()
                .ok()
                .and_then(|p| program::resources(p.to_str()?).1)
        } else {
            program::resources(&row.path).1
        };
        apply_resources(ui, i, &row.path, "", icon);
    }
    shot(ui, "build/target-picker.png")?;
    close_target(ui);
    lib.edit().target = Target::Any;
    render(ui, &lib, -1);
    export_dialog(ui);
    shot(ui, "build/export.png")?;
    let batch = crate::transfer::Import::read(std::path::Path::new("tests/legacy.xml"), &lib)?;
    dialog(ui, "import", "确认导入", &batch.summary(), "导入宏");
    shot(ui, "build/import.png")?;
    edit_step(ui, Step::tap(1, 30, 0), "edit");
    shot(ui, "build/dialog.png")?;
    ui.set_dialog("".into());
    lib.index = 1;
    ui.window().set_size(slint::LogicalSize::new(920., 540.));
    render(ui, &lib, -1);
    shot(ui, "build/burst.png")?;
    Ok(())
}
