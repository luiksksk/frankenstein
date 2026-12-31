//! What is changed in the engine itself, apart from the functions that reached for the console (those are [`crate::render`]'s, [`crate::system`]'s
//! and the sound's): mistakes of its own that a PC brings out, sizes it has for one screen only, and what the player's settings ask of it.
//!
//! All of it is of one build of the game. Every change compares the bytes it replaces first; one that does not fit stops the start, for then the
//! program is not the one these tables are of.
use std::sync::atomic::AtomicUsize;

use suspect_game::hooks::{Function, Hooks};

mod asset_stop;
pub mod budget;
pub mod crowds;
pub mod cutscene_bars;
pub mod finer;
pub mod effects;
pub mod first_person;
mod event_room;
mod image;
mod instance_list;
mod job_share;
pub(crate) mod job_room;
pub(crate) mod jobs;
mod lighting_split;
#[cfg(test)]
mod mapped;
pub(crate) mod object_room;
pub(crate) mod order;
mod phase_room;
pub(crate) mod phases;
mod queue_put;
pub mod rain;
mod rain_range;
mod ranges;
mod ray_scene;
mod record_guard;
mod record_room;
mod reflection_tiles;
mod requests;
pub mod shapes;
mod shared_shader;
mod small;
mod sooner;
mod tables;
mod textures;
pub mod threads;
mod uploads;
pub mod view_angle;
pub(crate) mod waits;
mod wakes;
mod weather;
mod weathers;

pub use small::leave_out_levels;

/// Whether one of the changes that are on by themselves is: unless its variable says otherwise.
fn enabled(name: &str) -> bool {
    std::env::var_os(name).is_none() || suspect_core::switch::on(name)
}

/// Where the engine has its functions and data.
pub fn places() -> Result<&'static Hooks, String> {
    suspect_game::hooks::hooks(crate::title::BUILD).ok_or_else(|| "the engine: no table for this build of the game".into())
}

/// What a table must have for this build.
fn known<T>(entry: Option<T>, what: &str) -> Result<T, String> {
    entry.ok_or_else(|| format!("the engine: {what} is not in the table for this build"))
}

/// Puts `ours` before a function of the engine's, which can be called through `original` from then on.
///
/// # Safety
/// `f` is of the program mapped at `base`, of which nothing runs yet, and `ours` has the function's signature.
unsafe fn before(base: usize, f: &Function, ours: usize, original: &AtomicUsize, what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { suspect_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) }.map_err(|e| format!("the engine: {what} at +{:#x}: {e}", f.rva))
}

/// Changes some bytes of the engine's code.
///
/// # Safety
/// `rva` is in the program mapped at `base`, and nobody runs that code now.
unsafe fn change(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    unsafe { suspect_loader::patch(base + rva, old, new) }.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}"))
}

/// The same for what only keeps the engine from an error of its own, and on which nothing else of ours rests. Where a mod has changed the place already
/// (some mend the same errors), its change stays, and the game starts.
///
/// # Safety
/// As [`change`].
unsafe fn mend(base: usize, rva: usize, old: &[u8], new: &[u8], what: &str) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared.
    match unsafe { suspect_loader::patch(base + rva, old, new) } {
        Err(suspect_loader::DetourError::OtherCode(_)) => {
            tracing::warn!("the engine: {what}: something, a mod perhaps, has changed the place at +{rva:#x} before us; that stays, ours is left out");
            Ok(())
        }
        done => done.map_err(|e| format!("the engine: {what} at +{rva:#x}: {e}")),
    }
}

/// The calling thread's block of the program's thread-local data (nought: it has none).
pub(crate) fn thread_block() -> usize {
    let array: usize;
    // SAFETY: the thread's own pointer to its array of blocks.
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    match suspect_loader::title_tls_index() {
        // SAFETY: the array has a place for every module with such data.
        Some(slot) if array != 0 => unsafe { ((array + slot as usize * 8) as *const usize).read() },
        _ => 0,
    }
}

/// Puts all of them in place.
///
/// # Safety
/// The program of this build ([`crate::title::BUILD`]) is mapped at `base` and nothing of it runs yet; the settings are loaded.
pub unsafe fn install(base: usize) -> Result<(), String> {
    let hooks = places()?;
    // SAFETY: by contract.
    unsafe {
        ranges::install(base, hooks)?;
        tables::install(base, hooks)?;
        textures::install(base)?;
        small::install(base, hooks)?;
        jobs::install(base)?;
        job_share::install(base)?;
        // (A frame less early at the worst: no reason not to start.)
        if let Err(why) = waits::install(base) {
            tracing::warn!("{why}; the engine waits as it did");
        }
        order::install(base, hooks)?;
        phase_room::install(base)?;
        queue_put::install(base)?;
        effects::install(base)?;
        first_person::install(base, hooks)?;
        view_angle::install(base)?;
        crowds::install(base, hooks)?;
        rain_range::install(base, hooks)?;
        reflection_tiles::install(base, hooks)?;
        weathers::install(base)?;
        // (Ends of the game players met; each place is compared first.)
        requests::install(base)?;
        uploads::install(base)?;
        object_room::install(base)?;
        job_room::install(base)?;
        event_room::install(base)?;
        shared_shader::install(base)?;
        asset_stop::install(base)?;
    }
    cutscene_bars::install(base);
    // SAFETY: by contract.
    unsafe { finer::install(base) };
    // (Ends of the game players met, kept from happening.)
    record_guard::install(crate::title::BUILD, base);
    record_room::install(crate::title::BUILD, base);
    instance_list::install(crate::title::BUILD, base);
    // SAFETY: by contract.
    unsafe { ray_scene::install(crate::title::BUILD, base) };
    // SAFETY: by contract.
    unsafe { sooner::install(base) };
    // (Only if it is asked for: `SUSPECT_NATIVE_LIGHTING_SPLIT=1`.)
    lighting_split::install(base);
    // (These two unless they are turned off: `SUSPECT_NATIVE_WEATHER_FIX=0`, `SUSPECT_NATIVE_RAIN_FIX=0`.)
    weather::install(base);
    rain::install(base, weather::installed());
    tracing::info!("the engine: every change is in place");
    Ok(())
}
