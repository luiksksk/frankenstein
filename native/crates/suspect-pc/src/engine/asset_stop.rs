//! An asset that is taken apart does not end the game.
//!
//! The engine stops itself (`int3`) first thing when the last user of one kind of asset lets go of it, though all that has to be put away then is written
//! right behind the stop. A player's game ended there. It goes on now.
//!
//! From Mandy (its `in_place.rs`, 5e5273216, GPL-3.0-or-later; NOTICE.md).

const AT: usize = 0x03ED_2610;
const STOPS: [u8; 6] = [0x56, 0x48, 0x83, 0xEC, 0x20, 0xCC]; // push rsi; sub rsp, 20h; int3
const GOES_ON: [u8; 6] = [0x56, 0x48, 0x83, 0xEC, 0x20, 0x90];

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    // SAFETY: by contract; the bytes are compared, and one whole instruction of one byte becomes another.
    unsafe { super::mend(base, AT, &STOPS, &GOES_ON, "an asset that is taken apart") }
}
