//! Local display information only. Playback always uses the original path.
use std::{path::Path, ptr::null_mut};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    Storage::FileSystem::*,
    UI::{Shell::ExtractIconExW, WindowsAndMessaging::*},
};

pub fn chinese(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'))
}

pub fn filename(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or(path)
}

pub fn known(path: &str) -> Option<&'static str> {
    Some(match filename(path).to_ascii_lowercase().as_str() {
        "petitplanet.exe" | "petit_planet.exe" => "星布谷地",
        "notepad.exe" => "记事本",
        "explorer.exe" => "文件资源管理器",
        "mspaint.exe" => "画图",
        "calculatorapp.exe" | "calc.exe" => "计算器",
        "taskmgr.exe" => "任务管理器",
        "windowsterminal.exe" => "Windows 终端",
        "chrome.exe" => "谷歌浏览器",
        "msedge.exe" => "微软 Edge 浏览器",
        "firefox.exe" => "火狐浏览器",
        "wechat.exe" | "weixin.exe" => "微信",
        "qq.exe" => "腾讯 QQ",
        "cloudmusic.exe" => "网易云音乐",
        "steam.exe" => "Steam 客户端",
        "hoyoplay.exe" => "米哈游启动器",
        _ => return None,
    })
}

pub fn display_name(path: &str, caption: &str, description: &str) -> String {
    let caption = caption.trim();
    let description = description.trim();
    let name = if let Some(name) = known(path) {
        name
    } else if chinese(description) {
        description
    } else if chinese(caption) {
        caption
    } else if !description.is_empty() {
        description
    } else if !caption.is_empty() {
        caption
    } else {
        filename(path)
    };
    name.chars().filter(|c| !c.is_control()).take(120).collect()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn query<'a>(block: &'a [u16], name: &str) -> Option<&'a [u16]> {
    let mut value = null_mut();
    let mut count = 0;
    if unsafe {
        VerQueryValueW(
            block.as_ptr().cast(),
            wide(name).as_ptr(),
            &mut value,
            &mut count,
        )
    } == 0
    {
        return None;
    }
    // Translation length is in bytes, string lengths are in UTF-16 units.
    let bytes = value.addr().checked_sub(block.as_ptr().addr())?;
    let words = if name == r"\VarFileInfo\Translation" {
        count / 2
    } else {
        count
    };
    if !bytes.is_multiple_of(2) {
        return None;
    }
    block.get(bytes / 2..)?.get(..words as usize)
}

fn description(path: &[u16]) -> Option<String> {
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), null_mut()) };
    if !(1..=4 * 1024 * 1024).contains(&size) {
        return None;
    }
    let mut data = vec![0u16; (size as usize).div_ceil(2)];
    if unsafe { GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let languages = query(&data, r"\VarFileInfo\Translation")?;
    let mut fallback = None;
    for pair in languages.as_chunks::<2>().0.iter().take(32) {
        for field in ["FileDescription", "ProductName"] {
            let key = format!(r"\StringFileInfo\{:04x}{:04x}\{field}", pair[0], pair[1]);
            if let Some(value) = query(&data, &key) {
                let end = value
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(value.len())
                    .min(256);
                let text = String::from_utf16_lossy(&value[..end]);
                if chinese(&text) {
                    return Some(text);
                }
                if !text.trim().is_empty() {
                    fallback.get_or_insert(text);
                }
            }
        }
    }
    fallback
}

pub const SIZE: u32 = 32;
const N: usize = SIZE as usize * SIZE as usize;

fn pixels(icon: HICON) -> Option<Vec<u8>> {
    let side = SIZE as i32;
    // Render once on black and once on white. The difference recovers
    // opacity, including for older icons which only have a 1-bit mask.
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -2 * side,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = null_mut();
    let mut rgba = vec![0u8; N * 4];
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        let ok = if old.is_null() || bits.is_null() {
            false
        } else {
            let ptr = bits.cast::<u8>();
            ptr.write_bytes(0, N * 4);
            ptr.add(N * 4).write_bytes(255, N * 4);
            let black = DrawIconEx(dc, 0, 0, icon, side, side, 0, null_mut(), DI_NORMAL);
            let white = DrawIconEx(dc, 0, side, icon, side, side, 0, null_mut(), DI_NORMAL);
            let ok = GdiFlush() != 0 && black != 0 && white != 0;
            if ok {
                let bgra = std::slice::from_raw_parts(ptr, N * 8);
                for i in (0..N * 4).step_by(4) {
                    let alpha = 255 - bgra[N * 4 + i].saturating_sub(bgra[i]);
                    rgba[i..i + 4].copy_from_slice(&[bgra[i + 2], bgra[i + 1], bgra[i], alpha]);
                }
            }
            SelectObject(dc, old);
            ok
        };
        DeleteDC(dc);
        DeleteObject(bitmap);
        ok.then_some(rgba)
    }
}

fn icon(path: &[u16]) -> Option<Vec<u8>> {
    let mut handle = null_mut();
    let count = unsafe { ExtractIconExW(path.as_ptr(), 0, &mut handle, null_mut(), 1) };
    if count != 1 || handle.is_null() {
        return None;
    }
    let result = pixels(handle);
    unsafe {
        DestroyIcon(handle);
    }
    result
}

pub fn resources(path: &str) -> (String, Option<Vec<u8>>) {
    let path = wide(path);
    (description(&path).unwrap_or_default(), icon(&path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chinese_names_and_fallbacks() {
        assert_eq!(
            display_name("Game.exe", "星布谷地", "Petit Planet"),
            "星布谷地"
        );
        assert_eq!(display_name("Game.exe", "其他窗口", "中文应用"), "中文应用");
        assert_eq!(display_name("NOTEPAD.EXE", "文件.txt", "Notepad"), "记事本");
        assert_eq!(display_name("Test.exe", "", "Example App"), "Example App");
        assert_eq!(display_name(r"C:\Demo\Game.exe", "", ""), "Game.exe");
        assert_eq!(display_name("Game.exe", "游戏\n窗口", ""), "游戏窗口");
    }
    #[test]
    fn native_exe_resources() {
        let exe = std::env::current_exe().unwrap();
        let (name, icon) = resources(exe.to_str().unwrap());
        assert!(name.contains("键序"), "{name}");
        let rgba = icon.unwrap();
        assert_eq!(rgba.len(), N * 4);
        let pixels = rgba.as_chunks::<4>().0;
        assert!(pixels.iter().any(|p| p[3] == 255));
        assert!(pixels.iter().any(|p| p[3] == 0));
        assert_eq!(
            resources(r"C:\Demo\KeyFlowMissingFile-test.exe"),
            (String::new(), None)
        );
    }
}
