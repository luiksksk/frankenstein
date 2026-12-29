//! Intel's libraries, which the player has and this program does not bring: XeSS's upscaler ([`xess`]) and its frame generation ([`xefg`]).
//!
//! * `xess`: the upscaler, as far as its library is concerned ([`crate::render`]'s `xess.rs` has the engine's side).
//! * `xefg`: frame generation, which is a window's buffers of its own ([`crate::render`]'s `screen.rs`).
//!
//! The rest of this file is what they ask of the rest of the engine. Both are Mandy's ways with the libraries (GPL-3.0).
use std::path::{Path, PathBuf};

pub(crate) mod xefg;
pub(crate) mod xess;

/// On unless the variable `name` says that it is off.
fn on_by_default(name: &str) -> bool {
    !std::env::var(name).is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// What `frankenstein.exe get-xess` makes in the program's own folder.
const FETCHED: &str = "intel-xess";

/// The folders looked in, in order: the one `SUSPECT_NATIVE_XESS_PATH` names; `xess` beside this program; `xess` beside `suspect-native.exe`, one folder
/// above `native`; beside each of them; and the one `get-xess` fills.
fn folders() -> Vec<PathBuf> {
    let of = |name: &str| std::env::var_os(name).filter(|v| !v.to_string_lossy().trim().is_empty()).map(PathBuf::from);
    let program = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
    all(of("SUSPECT_NATIVE_XESS_PATH"), program.as_deref(), crate::render::home().as_deref())
}

fn all(named: Option<PathBuf>, program: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
    let above = program.filter(|p| p.file_name().is_some_and(|name| name.eq_ignore_ascii_case("native"))).and_then(Path::parent);
    let beside = program.into_iter().chain(above).flat_map(|folder| [folder.join("xess"), folder.to_path_buf()]);
    named.into_iter().chain(beside).chain(home.map(|home| home.join(FETCHED))).collect()
}

/// The first folder that has all of `files`; or, in words, that none has.
fn folder_with(files: &[&str]) -> Result<PathBuf, String> {
    first(folders(), files)
}

fn first(folders: Vec<PathBuf>, files: &[&str]) -> Result<PathBuf, String> {
    folders
        .into_iter()
        .find(|folder| files.iter().all(|file| folder.join(file).is_file()))
        .ok_or_else(|| format!("Intel's {} not found (`frankenstein.exe get-xess` fetches what it takes)", files.join(" and ")))
}

/// What is known of generated pictures.
mod dlssfg {
    use std::sync::Arc;

    use windows::Win32::Graphics::Direct3D12::*;

    use crate::render::generate;

    /// Whether Intel's is who is to make them, by its number, and how many to a frame.
    pub(super) fn asked_generator() -> u32 {
        if generate::asks_intel() { super::xefg::GENERATOR } else { 0 }
    }

    pub(super) fn asked_count() -> u32 {
        generate::asked()
    }

    /// Where ours of a frame's depth and movements lie between lists.
    pub(super) const XEFG_INPUT_STATE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_COMMON;

    pub(super) fn take_for_xefg() -> Option<XefgInputs> {
        generate::for_xefg()
    }

    pub(crate) struct XefgInputs {
        pub(crate) depth: ID3D12Resource,
        pub(crate) vectors: ID3D12Resource,
        pub(crate) vectors_size: [u32; 2],
        pub(crate) vectors_scale: [f32; 2],
        pub(crate) jitter: [f32; 2],
        pub(crate) reset: bool,
        pub(crate) depth_inverted: bool,
        pub(crate) vectors_jittered: bool,
        pub(crate) vectors_at_output: bool,
        pub(crate) camera: Option<([[f32; 4]; 4], [[f32; 4]; 4])>,
        pub(crate) keep: Arc<dyn std::any::Any + Send + Sync>,
    }
}
pub(crate) use dlssfg::XefgInputs;

mod slfg {
    /// Whether Windows finds the file signed by somebody it trusts. (An error: `TRUST_E_NOSIGNATURE`, whatever it is.)
    pub(super) fn authenticode(file: &std::path::Path) -> Result<(), u32> {
        if crate::render::is_signed(file) { Ok(()) } else { Err(0x800B_0100) }
    }
}

/// Marks of the engine's upscaler (`ffx_upscale.h`).
mod fsr {
    pub(super) const DISPLAY_RESOLUTION_MV: u32 = 1 << 1;
    pub(super) const MV_JITTERED: u32 = 1 << 2;
    pub(super) const DEPTH_INVERTED: u32 = 1 << 3;
}

pub(crate) mod host {
    use std::any::Any;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use windows::Win32::Graphics::Direct3D12::ID3D12Device;

    pub(crate) struct Host {
        pub(crate) device: ID3D12Device,
    }

    impl Host {
        /// The number of the card's maker.
        pub(super) fn adapter_vendor_id(&self) -> Option<u32> {
            crate::render::card_maker()
        }
    }

    static HOST: OnceLock<Host> = OnceLock::new();

    /// The card that everything here draws with. (The first one stays.)
    pub(crate) fn is(device: &ID3D12Device) {
        HOST.get_or_init(|| Host { device: device.clone() });
    }

    pub(super) fn host() -> Option<&'static Host> {
        HOST.get()
    }

    /// The card is through with everything recorded so long ago.
    const GONE: Duration = Duration::from_secs(5);
    static LEFT: Mutex<Vec<(Instant, Box<dyn Any + Send>)>> = Mutex::new(Vec::new());

    /// What the card may still use stays for as long as it may.
    pub(super) fn retire<T: Send + 'static>(what: T) {
        // (What goes does so once nobody waits for the list.)
        let gone: Vec<_> = {
            let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
            left.push((Instant::now(), Box::new(what)));
            let through = left.iter().take_while(|(since, _)| since.elapsed() >= GONE).count();
            left.drain(..through).collect()
        };
        drop(gone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_folder_with_all_its_files_is_it() {
        let root = std::env::temp_dir().join(format!("suspect-intel-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (program, home, named) = (root.join("suspect-native").join("native"), root.join("home"), root.join("named"));
        let look = |files: &[&str]| first(all(Some(named.clone()), Some(&program), Some(&home)), files);
        let put = |folder: &Path, file: &str| {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join(file), b"x").unwrap();
        };
        assert!(look(&["a", "b"]).unwrap_err().contains("a and b"));
        let fetched = home.join(FETCHED);
        put(&fetched, "a");
        assert!(look(&["a", "b"]).is_err(), "half of them is none");
        put(&fetched, "b");
        assert_eq!(look(&["a", "b"]), Ok(fetched));
        // From the last to the first.
        for folder in [program.parent().unwrap().to_path_buf(), program.parent().unwrap().join("xess"), program.clone(), program.join("xess"), named.clone()] {
            put(&folder, "a");
            put(&folder, "b");
            assert_eq!(look(&["a", "b"]), Ok(folder));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
