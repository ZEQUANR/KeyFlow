use crate::model::{Library, Macro, Store, Target, err, read_config, write_json};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::Path};

const FORMAT: &str = "KeyFlow";
const VERSION: u32 = 2;

#[derive(Deserialize, Serialize)]
struct Package<T> {
    format: String,
    version: u32,
    macros: T,
}

pub fn filename(lib: &Library, all: bool) -> String {
    if all {
        return "键序 - 全部宏.json".into();
    }
    let safe: String = lib
        .current()
        .name
        .chars()
        .take(80)
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("键序 - {safe}.json")
}

pub fn export(store: &Store, lib: &Library, path: &Path, all: bool) -> Result<usize, String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return Err("请使用 .json 文件扩展名".into());
    }
    if path.try_exists().map_err(err)?
        && fs::canonicalize(path).map_err(err)? == fs::canonicalize(&store.path).map_err(err)?
    {
        return Err("不能覆盖正在使用的宏库，请另选文件名".into());
    }
    let macros = if all {
        lib.items.list.as_slice()
    } else {
        std::slice::from_ref(lib.current())
    };
    // Older readers must reject restricted packages instead of silently
    // treating them as unrestricted. Ordinary exports remain v1-compatible.
    let restricted = macros.iter().any(|m| !m.target.is_any());
    let mut portable = std::borrow::Cow::Borrowed(macros);
    if restricted {
        for m in portable.to_mut() {
            if !m.target.is_any() {
                m.target = Target::Rebind;
            }
        }
    }
    write_json(
        path,
        &Package {
            format: FORMAT.into(),
            version: if restricted { VERSION } else { 1 },
            macros: portable.as_ref(),
        },
    )?;
    Ok(macros.len())
}

fn decode(raw: &str) -> Result<Vec<Macro>, String> {
    let text = raw.trim_start_matches('\u{feff}').trim_start();
    let macros = if text.starts_with('<') {
        quick_xml::de::from_str::<Library>(text)
            .map_err(|_| "无法识别旧版 XML 宏库")?
            .items
            .list
    } else {
        match serde_json::from_str::<Package<Vec<Macro>>>(text) {
            Ok(package) => {
                if package.format != FORMAT {
                    return Err("这不是键序导出的宏文件".into());
                }
                if !(1..=VERSION).contains(&package.version) {
                    return Err(format!(
                        "不支持宏文件版本 {}，请检查键序版本",
                        package.version
                    ));
                }
                package.macros
            }
            Err(_) => {
                serde_json::from_str::<Library>(text)
                    .map_err(|_| "不是有效的键序宏文件，请检查文件格式和内容")?
                    .items
                    .list
            }
        }
    };
    if macros.is_empty() {
        return Err("文件中没有宏".into());
    }
    for (i, m) in macros.iter().enumerate() {
        if !m.valid() || m.name.chars().any(char::is_control) {
            return Err(format!(
                "第 {} 个宏的名称、按键或时间参数无效，未导入",
                i + 1
            ));
        }
    }
    Ok(macros)
}

pub struct Import {
    macros: Vec<Macro>,
    renamed: usize,
}
impl Import {
    pub fn read(path: &Path, lib: &Library) -> Result<Self, String> {
        Self::prepare(&read_config(path)?, lib)
    }
    fn prepare(raw: &str, lib: &Library) -> Result<Self, String> {
        let mut macros = decode(raw)?;
        // Reserve names across both the destination and this batch.
        let mut names: HashMap<String, usize> = lib
            .items
            .list
            .iter()
            .map(|m| (m.name.to_lowercase(), 2))
            .collect();
        let mut renamed = 0;
        for m in &mut macros {
            if !m.target.is_any() {
                m.target = Target::Rebind;
            }
            let key = m.name.to_lowercase();
            if let Some(mut next) = names.get(&key).copied() {
                renamed += 1;
                loop {
                    let suffix = format!(" ({next})");
                    let base: String = m.name.chars().take(60 - suffix.len()).collect();
                    let candidate = format!("{base}{suffix}");
                    next += 1;
                    if !names.contains_key(&candidate.to_lowercase()) {
                        m.name = candidate;
                        names.insert(key, next);
                        break;
                    }
                }
            }
            names.insert(m.name.to_lowercase(), 2);
        }
        Ok(Self { macros, renamed })
    }
    pub fn summary(&self) -> String {
        let mut lines = vec![format!(
            "将添加 {} 个宏，现有宏保持不变。\n",
            self.macros.len()
        )];
        for m in self.macros.iter().take(4) {
            let mut name: String = m.name.chars().take(17).collect();
            if name.len() < m.name.len() {
                name.push('…')
            }
            lines.push(format!("• {name}  ·  {} 个动作", m.active().len()));
        }
        if self.macros.len() > 4 {
            lines.push(format!("另有 {} 个宏", self.macros.len() - 4));
        }
        if self.renamed > 0 {
            lines.push(format!("\n{} 个重名宏已自动添加编号。", self.renamed));
        }
        if self.macros.iter().any(|m| !m.target.is_any()) {
            lines.push("带程序限制的宏需重新指定目标才能运行。".into());
        }
        lines.push("\n导入后不会自动运行。请先核对按键和鼠标坐标。".into());
        lines.join("\n")
    }
    pub fn apply(&mut self, store: &Store, lib: &mut Library) -> Result<usize, String> {
        let old_index = lib.index;
        let first = lib.items.list.len();
        let count = self.macros.len();
        if count == 0 {
            return Err("没有待导入的宏".into());
        }
        lib.items.list.append(&mut self.macros);
        lib.index = first;
        if let Err(e) = store.save(lib) {
            self.macros = lib.items.list.split_off(first);
            lib.index = old_index;
            return Err(format!("导入未保存，原有宏未变动。{e}"));
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Kind, Mode, Step};
    use std::path::PathBuf;

    fn temp(case: &str) -> PathBuf {
        let dir = std::env::current_dir().unwrap().join("build").join(format!(
            "share-{case}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn current_only_roundtrips_settings_and_inactive_steps() {
        let dir = temp("current");
        let (store, mut lib, _) = Store::load(&dir).unwrap();
        lib.index = 1;
        let m = lib.edit();
        m.name = "自定义连发".into();
        m.hold_trigger = true;
        m.rapid_extended = true;
        m.rapid_key = 163;
        m.charge = true;
        m.latch = true;
        m.charge_time = 792;
        m.steps.list = vec![
            Step {
                at: true,
                x: -123,
                y: 445,
                ..Step::tap(2, 110, 60)
            },
            Step {
                kind: Kind::Wheel,
                delta: -120,
                ..Step::tap(1, 60, 0)
            },
        ];
        let file = dir.join(filename(&lib, false));
        assert_eq!(export(&store, &lib, &file, false).unwrap(), 1);
        let raw = fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("三键蓄力"));
        let macros = decode(&raw).unwrap();
        assert_eq!(macros.len(), 1);
        assert_eq!(
            serde_json::to_value(&macros[0]).unwrap(),
            serde_json::to_value(lib.current()).unwrap()
        );
    }

    #[test]
    fn restricted_macros_keep_paths_local_and_require_rebinding() {
        let dir = temp("restricted");
        let (store, mut lib, _) = Store::load(&dir).unwrap();
        let rule = Target::Program(r"C:\PrivateFolder\Game.exe".into());
        lib.edit().target = rule.clone();
        store.save(&lib).unwrap();
        assert_eq!(Store::load(&dir).unwrap().1.current().target, rule);
        let file = dir.join("shared.json");
        for all in [false, true] {
            export(&store, &lib, &file, all).unwrap();
            let raw = fs::read_to_string(&file).unwrap();
            assert!(!raw.contains("PrivateFolder") && !raw.contains("Game.exe"));
            let package = serde_json::from_str::<Package<Vec<Macro>>>(&raw).unwrap();
            assert_eq!(package.version, 2);
            assert_eq!(package.macros[0].target, Target::Rebind);
            if all {
                assert_eq!(package.macros[1].target, Target::Any)
            }
            assert_eq!(
                Import::read(&file, &lib).unwrap().macros[0].target,
                Target::Rebind
            );
        }
        assert_eq!(
            Import::read(&store.path, &lib).unwrap().macros[0].target,
            Target::Rebind
        );
        assert_eq!(lib.current().target, rule);
    }
    #[test]
    fn all_append_and_reload() {
        let dir = temp("all");
        let (store, mut lib, _) = Store::load(&dir).unwrap();
        let file = dir.join(filename(&lib, true));
        assert_eq!(export(&store, &lib, &file, true).unwrap(), 3);
        let mut batch = Import::read(&file, &lib).unwrap();
        assert_eq!(batch.renamed, 3);
        assert_eq!(batch.macros[2].mode, Mode::Loop);
        lib.motion = true;
        assert_eq!(batch.apply(&store, &mut lib).unwrap(), 3);
        let (_, reloaded, _) = Store::load(&dir).unwrap();
        assert!(reloaded.motion);
        assert_eq!(reloaded.items.list.len(), 6);
        assert_eq!(reloaded.index, 3);
        assert_eq!(reloaded.current().name, "三键蓄力 (2)");
        assert_eq!(reloaded.items.list[0].name, "三键蓄力");
        assert_eq!(
            reloaded.items.list[5].steps.list,
            reloaded.items.list[2].steps.list
        );
    }

    #[test]
    fn accepts_old_backups_and_resolves_batch_collisions() {
        let mut lib = Library::examples();
        lib.add(Macro::new("A"));
        lib.add(Macro::new("a (2)"));
        let mut src = Library::examples();
        src.items.list[0].name = "a".into();
        src.items.list[1].name = "A".into();
        let text = format!("\u{feff}{}", serde_json::to_string(&src).unwrap());
        let imp = Import::prepare(&text, &lib).unwrap();
        assert_eq!(imp.macros[0].name, "a (3)");
        assert_eq!(imp.macros[1].name, "A (4)");
        assert_eq!(
            decode(include_str!("../tests/legacy.xml")).unwrap().len(),
            3
        );
    }

    #[test]
    fn rejects_incomplete_invalid_or_unsupported_files() {
        for bad in [
            "",
            "{}",
            "{not-json",
            "<broken>",
            r#"{"format":"KeyFlow","version":1,"macros":[]}"#,
        ] {
            assert!(decode(bad).is_err())
        }
        let mut package = Package {
            format: FORMAT.to_string(),
            version: VERSION + 1,
            macros: Library::examples().items.list,
        };
        assert!(decode(&serde_json::to_string(&package).unwrap()).is_err());
        package.version = VERSION;
        package.macros[2].steps.list[0].code = 123;
        assert!(decode(&serde_json::to_string(&package).unwrap()).is_err());
    }

    #[test]
    fn failed_save_rolls_back_and_can_retry() {
        let dir = temp("rollback");
        let (store, mut lib, _) = Store::load(&dir).unwrap();
        lib.index = 2;
        let before = serde_json::to_string(&lib).unwrap();
        let mut batch = Import::prepare(&before, &lib).unwrap();
        let inaccessible = Store {
            path: store.path.join("invalid.json"),
        };
        assert!(batch.apply(&inaccessible, &mut lib).is_err());
        assert_eq!(serde_json::to_string(&lib).unwrap(), before);
        assert_eq!(batch.apply(&store, &mut lib).unwrap(), 3);
    }

    #[test]
    fn protected_library_filename_and_atomic_replace() {
        let dir = temp("overwrite");
        let (store, mut lib, _) = Store::load(&dir).unwrap();
        let before = fs::read(&store.path).unwrap();
        assert!(export(&store, &lib, &store.path, false).is_err());
        assert_eq!(fs::read(&store.path).unwrap(), before);
        lib.edit().name = "测试:宏/1?*".into();
        assert_eq!(filename(&lib, false), "键序 - 测试_宏_1__.json");
        let dest = dir.join("custom.json");
        let other = dir.join("custom.json.tmp");
        fs::write(&other, "untouched").unwrap();
        export(&store, &lib, &dest, false).unwrap();
        export(&store, &lib, &dest, true).unwrap();
        assert_eq!(fs::read_to_string(other).unwrap(), "untouched");
        assert_eq!(decode(&fs::read_to_string(dest).unwrap()).unwrap().len(), 3);
        assert!(export(&store, &lib, &dir.join("wrong.exe"), false).is_err());
    }
}
