//! The key for a screenshot, and the game's own camera for photos: the window's picture as a PNG file, where Darner puts its own. (Folder, names and key are Darner's: `suspect-hle`
//! `modules/display.rs`, GPL-3.0-or-later.)
//!
//! `SUSPECT_NATIVE_SCREENSHOT_DIR`: `suspect` (its folder `screenshots`), `pictures`, `captures`, or a folder; without it the setting `screenshot_folder` says it.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use windows::Win32::Foundation::{E_FAIL, S_OK};
use windows::core::HRESULT;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

use crate::panels;
use crate::render::pictures;

/// One is under way: until it is written there is no other.
static UNDER_WAY: AtomicBool = AtomicBool::new(false);
const WAITS: Duration = Duration::from_secs(10);

fn folder() -> Option<PathBuf> {
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = of("SUSPECT_NATIVE_HOME").or_else(|| of("SUSPECT_NATIVE_FETCHED")).or_else(|| Some(of("LOCALAPPDATA")?.join("suspect-native")));
    let set = std::env::var("SUSPECT_NATIVE_SCREENSHOT_DIR").ok().filter(|set| !set.trim().is_empty());
    folder_for(Some(set.as_deref().unwrap_or(crate::settings::screenshot_folder())), of("USERPROFILE"), home)
}

fn folder_for(set: Option<&str>, profile: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    match set.map(str::trim).unwrap_or_default() {
        "" | "suspect" => home.map(|home| home.join("screenshots")),
        "pictures" => profile.map(|own| own.join("Pictures").join("Frankenstein")),
        "captures" => profile.map(|own| own.join("Videos").join("Captures")),
        path => Some(PathBuf::from(path)),
    }
}

/// A name nothing in `folder` has yet, for a picture taken at `time`.
fn name(folder: &Path, time: &str) -> Option<PathBuf> {
    let of = |n| folder.join(if n == 0 { format!("Frankenstein_{time}.png") } else { format!("Frankenstein_{time}_{n}.png") });
    (0..1000).map(of).find(|path| !path.exists())
}

fn time() -> String {
    // SAFETY: plain numbers, filled in by a plain question.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Whether this key is the one for it.
pub(crate) fn is_key(vk: usize) -> bool {
    suspect_input::screenshot_keys().iter().any(|&key| usize::from(key) == vk)
}

/// Takes one of what is shown now, and says so when it is there. Nobody waits for it.
pub(crate) fn take() {
    begin();
}

/// How long F11's steps may take to be written, on a slow disk too.
const STEPS_WAIT: Duration = Duration::from_secs(180);

/// F11 wants more: beside the picture, each step it was made of and what was drawn in it (`render/sheet.rs`), for whoever looks into a
/// fault of the picture on a card we do not have. Some 80 MB, and only when asked for.
pub(crate) fn take_apart() {
    let Some(path) = begin() else { return };
    let steps = path.with_extension("");
    crate::render::contact_sheet(&steps);
    tracing::info!("screenshot: its steps go to {}-*", steps.display());
    let told = move || {
        if let Err(why) = crate::render::arrays_told(&steps) {
            tracing::warn!("screenshot: the arrays of textures: {why}");
        }
        // (The picture is there long before its steps, and says so: who quits then has half of them. This one is written last.)
        let mut last = steps.into_os_string();
        last.push("-targets.txt");
        let last = PathBuf::from(last);
        let began = std::time::Instant::now();
        while !last.exists() && began.elapsed() < STEPS_WAIT {
            std::thread::sleep(Duration::from_millis(250));
        }
        let said = if last.exists() { "Pronto: todos os arquivos foram gravados" } else { "Nem todos os arquivos foram gravados" };
        panels::notice("Diagnostico", said.to_owned());
    };
    if let Err(why) = std::thread::Builder::new().name("pc-arrays".into()).spawn(told) {
        tracing::warn!("screenshot: the arrays of textures: {why}");
    }
    panels::notice("Diagnostico", format!("Gravando em {}", path.parent().unwrap_or(Path::new("")).display()));
}

/// Shift and F11 point at a fault of the picture: the first time a cross hair comes, the second time the story of the pixel under it is written down
/// (`render/pixel.rs`), beside a picture.
pub(crate) fn aim() {
    use panels::cross;
    if !cross::seen() {
        cross::show(true);
        return panels::notice("Inspetor de pixel", "Ponha a mira em cima do defeito e aperte Shift+F11 de novo");
    }
    cross::show(false);
    let Some(path) = begin() else { return panels::notice("Inspetor de pixel", "Espere a foto anterior ficar pronta") };
    let said = if crate::render::pixel_story(&path.with_extension("")) {
        format!("Gravando em {}. O jogo fica lento por alguns segundos", path.parent().unwrap_or(Path::new("")).display())
    } else {
        "Ainda gravando o anterior".to_owned()
    };
    panels::notice("Inspetor de pixel", said);
}

/// The same; the path it will have, or none if there is one under way or it cannot be.
fn begin() -> Option<PathBuf> {
    if UNDER_WAY.swap(true, Relaxed) {
        return None;
    }
    let failed = |why: String| {
        tracing::warn!("screenshot: {why}");
        panels::notice("Screenshot", format!("not taken: {why}"));
        UNDER_WAY.store(false, Relaxed);
    };
    let path = place().map_err(failed).ok()?;
    // (Now, not when the thread has begun: frames go by meanwhile.)
    pictures::want_next(&path);
    let work = {
        let path = path.clone();
        move || match taken(&path) {
            Ok(()) => {
                panels::notice("Screenshot", path.file_name().unwrap_or_default().to_string_lossy());
                UNDER_WAY.store(false, Relaxed);
            }
            Err(why) => failed(why),
        }
    };
    std::thread::Builder::new().name("pc-screenshot".into()).spawn(work).map_err(|e| failed(e.to_string())).ok()?;
    Some(path)
}

/// What the game's camera for photos gets back: a name for the picture, and in which formats there is one (1: as a plain screen shows it).
#[repr(C)]
pub(crate) struct Shot {
    name: [u8; 250],
    formats: u16,
}

impl Shot {
    fn of(path: &Path) -> Shot {
        let mut shot = Shot { name: [0; 250], formats: 1 };
        // (The last byte stays nought: the name ends there.)
        shot.name[..249].iter_mut().zip(path.file_name().unwrap_or_default().to_string_lossy().bytes()).for_each(|(to, from)| *to = from);
        shot
    }
}

/// The game takes a photo: the picture goes where the key's go. (`XAppCaptureTakeScreenshot`, as Darner's `modules/display.rs` answers it.)
pub(crate) extern "system" fn of_the_game(_user: usize, shot: *mut Shot) -> HRESULT {
    let Some(path) = begin() else { return E_FAIL };
    if !shot.is_null() {
        // SAFETY: the game's room for it, by the function's contract.
        unsafe { shot.write_unaligned(Shot::of(&path)) };
    }
    S_OK
}

fn place() -> Result<PathBuf, String> {
    let folder = folder().ok_or("there is no folder for it")?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    name(&folder, &time()).ok_or_else(|| "every name for it is taken".into())
}

fn taken(path: &Path) -> Result<(), String> {
    let every = Duration::from_millis(20);
    for _ in 0..WAITS.as_millis() / every.as_millis() {
        if let Some(done) = pictures::there(path) {
            done?;
            tracing::info!("screenshot: {}", path.display());
            return Ok(());
        }
        std::thread::sleep(every);
    }
    Err("no picture came".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_where_suspects_go() {
        let of = |set| folder_for(set, Some("U".into()), Some("H".into())).unwrap();
        assert_eq!([of(None), of(Some(" ")), of(Some("suspect"))], [(); 3].map(|()| Path::new("H").join("screenshots")));
        assert_eq!(of(Some("pictures")), Path::new("U").join("Pictures").join("Frankenstein"));
        assert_eq!(of(Some("captures")), Path::new("U").join("Videos").join("Captures"));
        assert_eq!(of(Some(r"D:\Shots")), Path::new(r"D:\Shots"));
        assert_eq!(folder_for(None, Some("U".into()), None), None);
    }

    #[test]
    fn the_game_gets_a_name_that_ends() {
        assert_eq!((size_of::<Shot>(), std::mem::offset_of!(Shot, formats)), (252, 250));
        let shot = Shot::of(&Path::new("H").join("Frankenstein_1.png"));
        assert_eq!((&shot.name[..19], shot.formats), (&b"Frankenstein_1.png\0"[..], 1));
        let long = Shot::of(Path::new(&"x".repeat(400)));
        assert_eq!((long.name[248], long.name[249]), (b'x', 0));
    }

    #[test]
    fn a_second_one_has_a_name_of_its_own() {
        let folder = std::env::temp_dir().join(format!("hustler-shots-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = name(&folder, "2026-12-17_16-35-12").unwrap();
        assert_eq!(first.file_name().unwrap(), "Frankenstein_2026-12-17_16-35-12.png");
        std::fs::write(&first, b"").unwrap();
        assert_eq!(name(&folder, "2026-12-17_16-35-12").unwrap().file_name().unwrap(), "Frankenstein_2026-12-17_16-35-12_1.png");
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(time().len(), 19);
    }
}
