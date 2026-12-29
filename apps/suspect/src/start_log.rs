//! The start's own log, beside the program: `<the program's name>-inicio.log` (where nothing can be written there, in `<home>\logs`, else in the folder for
//! temporary files). It begins before anything else is done and holds what the console says until the game has begun, so a start that ends at once, before
//! there is a play log or without a window anybody could read, leaves something to send. Each start writes it anew; the one before stays as `...-antes.log`.
//!
//! As in the other logs the player's Windows name is left out.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use suspect_core::masked::Mask;

/// Past this it holds no more of what the console says: the play log has all of it.
const ENOUGH: usize = 512 << 10;

struct Log {
    file: std::fs::File,
    path: PathBuf,
    mask: Mask,
    held: usize,
}

static LOG: OnceLock<Option<Mutex<Log>>> = OnceLock::new();

fn of_all(places: Vec<PathBuf>, name: &str) -> Option<Log> {
    places.into_iter().find_map(|folder| {
        std::fs::create_dir_all(&folder).ok()?;
        let path = folder.join(format!("{name}-inicio.log"));
        let _ = std::fs::rename(&path, folder.join(format!("{name}-inicio-antes.log")));
        let file = std::fs::File::create(&path).ok()?;
        Some(Log { file, path, mask: Mask::new(), held: 0 })
    })
}

/// Begins it, with what is known without asking anybody: the program, Windows, the processor, the memory. What ends this process from here on is said in it.
pub(crate) fn begin() {
    let exe = std::env::current_exe().ok();
    let name = exe.as_deref().and_then(|e| e.file_stem()).map_or_else(|| "suspect-native".to_owned(), |s| s.to_string_lossy().into_owned());
    let beside = exe.as_deref().and_then(|e| e.parent()).map(PathBuf::from);
    let home = suspect_core::folders::home().map(|h| h.join("logs"));
    let places = beside.into_iter().chain(home).chain([std::env::temp_dir()]).collect();
    LOG.get_or_init(|| of_all(places, &name).map(Mutex::new));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    say(&format!("start          {} (UTC), build {}, process {}", crate::play_log::stamp(now), crate::header::build_name(), std::process::id()));
    if let Some(exe) = &exe {
        say(&format!("program        {}", exe.display()));
    }
    for line in crate::header::machine() {
        say(&line);
    }
    say(&format!("cpu can        {}", processor().iter().map(|(what, there)| format!("{what} {}", if *there { "yes" } else { "NO" })).collect::<Vec<_>>().join(", ")));
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        say(&format!("panic          {info}"));
        before(info);
    }));
    #[cfg(windows)]
    ends::hear();
}

/// What the game's own code uses of the processor (it is made for the console's, a Zen 2), and whether this one has it.
fn processor() -> [(&'static str, bool); 4] {
    #[cfg(target_arch = "x86_64")]
    return [
        ("AVX2", std::arch::is_x86_feature_detected!("avx2")),
        ("FMA", std::arch::is_x86_feature_detected!("fma")),
        ("BMI2", std::arch::is_x86_feature_detected!("bmi2")),
        ("F16C", std::arch::is_x86_feature_detected!("f16c")),
    ];
    #[cfg(not(target_arch = "x86_64"))]
    [("AVX2", false), ("FMA", false), ("BMI2", false), ("F16C", false)]
}

/// Why the game cannot run on this processor; `None`: it can.
pub(crate) fn processor_lacks() -> Option<String> {
    let without: Vec<_> = processor().iter().filter(|(_, there)| !there).map(|(what, _)| *what).collect();
    (!without.is_empty()).then(|| format!("this PC's processor has no {}, which the game's own code uses", without.join(", ")))
}

/// One line. It is in the file when this returns.
pub(crate) fn say(line: &str) {
    also(format!("{line}\n").as_bytes(), true);
}

/// What the console was told, colours left out.
pub(crate) fn heard(text: &[u8]) {
    also(text, false);
}

fn also(text: &[u8], always: bool) {
    let Some(Some(log)) = LOG.get() else { return };
    // (Whoever panicked in here wrote a line less. And a panic within it is not waited for.)
    let mut log = match log.try_lock() {
        Ok(log) => log,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) if always => match waited_for(log) {
            Some(log) => log,
            None => return,
        },
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    if !always && log.held > ENOUGH {
        return;
    }
    log.held += text.len();
    let mut text = log.mask.next(text);
    if always {
        text.extend(log.mask.rest());
    }
    let _ = log.file.write_all(&text);
}

/// The log once whoever writes to it is done. (Half a second: a thread that panics or faults while it writes would wait for itself for ever.)
fn waited_for<T>(log: &std::sync::Mutex<T>) -> Option<std::sync::MutexGuard<'_, T>> {
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        match log.try_lock() {
            Ok(log) => return Some(log),
            Err(std::sync::TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
    }
    None
}

/// Where it is.
pub(crate) fn path() -> Option<PathBuf> {
    let log = LOG.get()?.as_ref()?;
    match log.try_lock() {
        Ok(log) => Some(log.path.clone()),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner().path.clone()),
        Err(std::sync::TryLockError::WouldBlock) => Some(waited_for(log)?.path.clone()),
    }
}

/// A process of ours that Windows ends for a fault says where that was.
#[cfg(windows)]
mod ends {
    use std::ffi::c_void;

    #[repr(C)]
    struct Fault {
        code: u32,
        flags: u32,
        next: *const Fault,
        at: *const c_void,
        count: u32,
        more: [usize; 15],
    }

    #[repr(C)]
    struct Told {
        fault: *const Fault,
        registers: *const c_void,
    }

    type Hears = unsafe extern "system" fn(*const Told) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(hears: Option<Hears>) -> Option<Hears>;
    }

    unsafe extern "system" fn heard(told: *const Told) -> i32 {
        // SAFETY: Windows gives the fault it is ending the process for.
        let (code, at) = unsafe { told.as_ref().and_then(|t| t.fault.as_ref()) }.map_or((0, 0), |f| (f.code, f.at as usize));
        super::say(&format!("fault          0x{code:08X} at 0x{at:X} (this program's code begins at 0x{:X})", hear as *const () as usize));
        // (EXCEPTION_CONTINUE_SEARCH: Windows ends the process as it would have.)
        0
    }

    pub(super) fn hear() {
        // SAFETY: a function that stays for as long as the process.
        unsafe { SetUnhandledExceptionFilter(Some(heard)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_faults_while_it_writes_does_not_wait_for_itself() {
        let log = std::sync::Mutex::new(1);
        let held = log.lock().unwrap();
        assert!(super::waited_for(&log).is_none());
        drop(held);
        assert_eq!(super::waited_for(&log).map(|n| *n), Some(1));
    }

    #[test]
    fn the_last_start_is_kept_beside_the_new_one_and_a_folder_that_takes_nothing_is_passed_over() {
        let root = std::env::temp_dir().join(format!("suspect-start-log-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        // (A file where the folder would be: nothing can be written in there.)
        let no = root.join("no");
        std::fs::write(&no, "x").unwrap();
        let yes = root.join("yes");
        for n in 0..2 {
            let mut log = of_all(vec![no.clone(), yes.clone()], "x").expect("the second folder takes it");
            assert_eq!(log.path, yes.join("x-inicio.log"));
            write!(log.file, "{n}").unwrap();
        }
        let read = |name: &str| std::fs::read_to_string(yes.join(name)).unwrap();
        assert_eq!((read("x-inicio.log"), read("x-inicio-antes.log")), ("1".into(), "0".into()));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
