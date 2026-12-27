use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

pub const MAX_STEPS: usize = 20_000;
pub const RECORD_LIMIT: usize = 19_500;
pub const MAX_TIME: u32 = 600_000;
const MAX_FILE: usize = 64 * 1024 * 1024;
pub const RESERVED: [u16; 3] = [119, 120, 123];
pub fn mouse(k: u16) -> bool {
    matches!(k, 1 | 2 | 4 | 5 | 6)
}
pub fn valid_key(k: u16) -> bool {
    (1..255).contains(&k) && !RESERVED.contains(&k)
}
pub fn extended(k: u16) -> bool {
    matches!(k,33..=40|44..=46|91..=93|111|144|163|165)
}
pub fn key_name(k: u16) -> String {
    match k {
        1 => "鼠标左键",
        2 => "鼠标右键",
        4 => "鼠标中键",
        5 => "侧键 1",
        6 => "侧键 2",
        8 => "Backspace",
        9 => "Tab",
        13 => "Enter",
        16 => "Shift",
        17 => "Ctrl",
        18 => "Alt",
        19 => "Pause",
        20 => "Caps Lock",
        27 => "Esc",
        32 => "空格",
        33 => "Page Up",
        34 => "Page Down",
        35 => "End",
        36 => "Home",
        37 => "←",
        38 => "↑",
        39 => "→",
        40 => "↓",
        44 => "截屏",
        45 => "Insert",
        46 => "Delete",
        91 => "左 Win",
        92 => "右 Win",
        48..=57 | 65..=90 => return (k as u8 as char).to_string(),
        96..=105 => return format!("Num {}", k - 96),
        106 => "Num *",
        107 => "Num +",
        109 => "Num -",
        110 => "Num .",
        111 => "Num /",
        112..=135 => return format!("F{}", k - 111),
        144 => "Num Lock",
        145 => "Scroll Lock",
        160 => "左 Shift",
        161 => "右 Shift",
        162 => "左 Ctrl",
        163 => "右 Ctrl",
        164 => "左 Alt",
        165 => "右 Alt",
        186 => ";",
        187 => "=",
        188 => ",",
        189 => "-",
        190 => ".",
        191 => "/",
        192 => "\x60",
        219 => "[",
        220 => "\\",
        221 => "]",
        222 => "'",
        _ => return format!("VK {k}"),
    }
    .to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Mode {
    #[default]
    Once,
    Loop,
    Rapid,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Kind {
    #[default]
    Tap,
    Down,
    Up,
    Move,
    Wheel,
    Horizontal,
}
impl Kind {
    pub const ALL: [Kind; 6] = [
        Self::Tap,
        Self::Down,
        Self::Up,
        Self::Move,
        Self::Wheel,
        Self::Horizontal,
    ];
    pub fn button(self) -> bool {
        matches!(self, Self::Tap | Self::Down | Self::Up)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Step {
    pub kind: Kind,
    pub code: u16,
    pub wait: u32,
    pub hold: u32,
    pub x: i32,
    pub y: i32,
    pub delta: i32,
    pub at: bool,
    pub extended: bool,
}
impl Step {
    pub fn tap(code: u16, hold: u32, wait: u32) -> Self {
        Self {
            kind: Kind::Tap,
            code,
            hold,
            wait,
            x: 0,
            y: 0,
            delta: 120,
            at: false,
            extended: extended(code),
        }
    }
    pub fn label(self) -> String {
        match self.kind {
            Kind::Move => "移动".into(),
            Kind::Wheel | Kind::Horizontal => format!(
                "{}{}",
                match (self.kind == Kind::Wheel, self.delta > 0) {
                    (true, true) => "上滚",
                    (true, false) => "下滚",
                    (false, true) => "右滚",
                    _ => "左滚",
                },
                self.delta.unsigned_abs()
            ),
            _ => key_name(self.code),
        }
    }
    pub fn verb(self) -> &'static str {
        match self.kind {
            Kind::Tap if mouse(self.code) => "点击",
            Kind::Tap => "敲击",
            Kind::Down => "按下",
            Kind::Up => "松开",
            Kind::Move => "移动",
            _ => "滚轮",
        }
    }
    pub fn position(self) -> bool {
        self.kind == Kind::Move || self.at && (!self.kind.button() || mouse(self.code))
    }
    pub fn valid(self) -> bool {
        self.wait <= MAX_TIME
            && (self.kind != Kind::Tap || (1..=MAX_TIME).contains(&self.hold))
            && (!self.kind.button() || valid_key(self.code))
            && (!matches!(self.kind, Kind::Wheel | Kind::Horizontal) || self.delta != 0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    #[default]
    Any,
    Program(String),
    // Portable files preserve the restriction without disclosing local paths.
    Rebind,
}
impl Target {
    pub fn is_any(&self) -> bool {
        matches!(self, Self::Any)
    }
    pub fn valid_path(path: &str) -> bool {
        let p = Path::new(path);
        p.is_absolute()
            && p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            && !path.chars().any(char::is_control)
    }
    pub fn label(&self) -> &str {
        match self {
            Self::Any => "未指定",
            Self::Rebind => "需重新指定",
            Self::Program(path) => Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("路径无效"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Macro {
    pub name: String,
    #[serde(default, skip_serializing_if = "Target::is_any")]
    pub target: Target,
    pub steps: Steps,
    pub mode: Mode,
    pub gap: u32,
    pub count: u32,
    pub charge_time: u32,
    pub rapid_key: u16,
    pub rapid_time: u32,
    pub charge: bool,
    pub latch: bool,
    pub hold_trigger: bool,
    #[serde(default)]
    pub rapid_extended: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Steps {
    #[serde(default, rename = "Step")]
    pub list: Vec<Step>,
}
impl Macro {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            target: Target::Any,
            steps: Steps::default(),
            mode: Mode::Once,
            gap: 100,
            count: 0,
            charge_time: 800,
            rapid_key: 1,
            rapid_time: 30,
            charge: false,
            latch: false,
            hold_trigger: false,
            rapid_extended: false,
        }
    }
    pub fn rapid(&self) -> Step {
        let mut s = Step::tap(self.rapid_key, self.rapid_time, 0);
        s.extended |= self.rapid_extended;
        s
    }
    pub fn active(&self) -> std::borrow::Cow<'_, [Step]> {
        if self.mode == Mode::Rapid {
            vec![self.rapid()].into()
        } else {
            self.steps.list.as_slice().into()
        }
    }
    pub(crate) fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && !matches!(&self.target,Target::Program(p) if !Target::valid_path(p))
            && self.gap <= MAX_TIME
            && self.count <= 99_999
            && valid_key(self.rapid_key)
            && (1..=MAX_TIME).contains(&self.charge_time)
            && (1..=MAX_TIME).contains(&self.rapid_time)
            && self.steps.list.len() <= MAX_STEPS
            && self.steps.list.iter().all(|s| s.valid())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Items {
    #[serde(rename = "Macro")]
    pub list: Vec<Macro>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Library {
    pub items: Items,
    pub index: usize,
    pub motion: bool,
    // Display-only names stay in the local library, outside exported macros.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub aliases: std::collections::BTreeMap<String, String>,
}
impl Library {
    pub fn examples() -> Self {
        let mut a = Macro::new("三键蓄力");
        a.charge = true;
        a.steps.list = vec![
            Step::tap(81, 80, 0),
            Step::tap(87, 80, 100),
            Step::tap(69, 60, 140),
        ];
        let mut b = Macro::new("左键连发");
        b.mode = Mode::Rapid;
        b.gap = 70;
        let mut c = Macro::new("双键循环");
        c.mode = Mode::Loop;
        c.count = 5;
        c.gap = 300;
        c.steps.list = vec![Step::tap(65, 100, 0), Step::tap(68, 100, 150)];
        Self {
            items: Items {
                list: vec![a, b, c],
            },
            index: 0,
            motion: false,
            aliases: Default::default(),
        }
    }
    pub fn current(&self) -> &Macro {
        &self.items.list[self.index]
    }
    pub fn alias(&self, path: &str) -> &str {
        self.aliases
            .get(&path.to_ascii_lowercase())
            .map_or("", String::as_str)
    }
    pub fn set_alias(&mut self, path: &str, name: &str) {
        let key = path.to_ascii_lowercase();
        if name.is_empty() {
            self.aliases.remove(&key);
        } else {
            self.aliases.insert(key, name.into());
        }
    }
    pub fn edit(&mut self) -> &mut Macro {
        &mut self.items.list[self.index]
    }
    pub fn add(&mut self, m: Macro) {
        self.index = self.items.list.len();
        self.items.list.push(m);
    }
    pub fn check(&mut self) -> Result<(), String> {
        if self.items.list.is_empty() || !self.items.list.iter().all(Macro::valid) {
            return Err("宏库含无效参数".into());
        }
        if self.index >= self.items.list.len() {
            self.index = 0
        }
        Ok(())
    }
}

pub struct Store {
    pub path: PathBuf,
}
impl Store {
    pub fn load(dir: &Path) -> Result<(Self, Library, String), String> {
        let path = dir.join("macros.json");
        let old = dir.join("macros.xml");
        let legacy = !path.try_exists().map_err(err)?;
        let src = if legacy { &old } else { &path };
        let mut lib = if !src.try_exists().map_err(err)? {
            Library::examples()
        } else {
            let raw = read_config(src)?;
            let data = raw.trim_start_matches('\u{feff}');
            if legacy {
                quick_xml::de::from_str(data).map_err(err)?
            } else {
                serde_json::from_str(data).map_err(err)?
            }
        };
        lib.check()?;
        let store = Self { path };
        let status = if legacy {
            store.save(&lib)?;
            if old.exists() {
                "旧版宏已导入，XML 已保留"
            } else {
                "已创建示例宏"
            }
        } else {
            "已保存到本机"
        };
        Ok((store, lib, status.into()))
    }
    pub fn save(&self, lib: &Library) -> Result<(), String> {
        fs::create_dir_all(self.path.parent().ok_or("无效目录")?).map_err(err)?;
        write_json(&self.path, lib)
    }
}
pub fn read_config(path: &Path) -> Result<String, String> {
    let f = fs::File::open(path).map_err(err)?;
    let meta = f.metadata().map_err(err)?;
    if !meta.is_file() {
        return Err("请选择一个宏文件".into());
    }
    if meta.len() > MAX_FILE as u64 {
        return Err("文件超过 64 MiB".into());
    }
    let mut text = String::new();
    f.take(MAX_FILE as u64 + 1)
        .read_to_string(&mut text)
        .map_err(err)?;
    if text.len() > MAX_FILE {
        return Err("文件超过 64 MiB".into());
    }
    Ok(text)
}

// Export destinations can be shared directories. Never truncate an existing
// sibling file, and only replace the destination after the full write succeeds.
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec(value).map_err(err)?;
    if json.len() > MAX_FILE {
        return Err("宏文件不能超过 64 MiB".into());
    }
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(err)?
        .as_nanos();
    let temp = path.with_file_name(format!(".keyflow-{}-{id}.tmp", std::process::id()));
    let mut out = fs::File::create_new(&temp).map_err(err)?;
    let write = out.write_all(&json).and_then(|_| out.sync_all());
    drop(out);
    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain([0]).collect()
    }
    let result = write.and_then(|_| {
        if unsafe {
            MoveFileExW(
                wide(&temp).as_ptr(),
                wide(path).as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    });
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(err)
}
pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
