//! The game's code and ours stays in the PC's memory (`docs/PC_SYSTEM.md`, "Memory goes back").
//!
//! When the PC runs short, Windows takes pages of programs that were not run for a while, and reads them again from the program's file when they are. The
//! thread that runs them waits for the disk meanwhile, and the frame for the thread: on a solid state disk that had gone to rest, for 0.03 to 0.3 s.
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_READONLY, VirtualLock, VirtualQuery,
};

/// What of the image mapped at `base` is code or is only read, as (place, bytes). (The rest is written by the game, and much of it is never looked at.)
fn read_only(base: usize) -> Vec<(usize, usize)> {
    const KINDS: [u32; 5] = [PAGE_READONLY, PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY];
    let (mut all, mut at, end) = (Vec::new(), base, base + crate::scripthook::image_size(base));
    // SAFETY: noughts are fine for it.
    let mut said: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a question about this process, with room for the answer.
    while at < end && unsafe { VirtualQuery(at as *const _, &mut said, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0 {
        let next = said.BaseAddress as usize + said.RegionSize;
        if said.State == MEM_COMMIT && KINDS.contains(&said.Protect) {
            all.push((at, next.min(end) - at));
        }
        at = next;
    }
    all
}

/// Holds them there. How many bytes are held, and of how many.
fn hold(images: &[usize]) -> windows::core::Result<(usize, usize)> {
    let all: Vec<_> = images.iter().flat_map(|&base| read_only(base)).collect();
    let whole = all.iter().map(|(_, bytes)| bytes).sum();
    suspect_sound::room(whole)?;
    // SAFETY: pages of images that stay mapped as long as the process; what is in them stays as it is.
    let held = all.into_iter().filter(|&(at, bytes)| unsafe { VirtualLock(at as *const _, bytes) } != 0).map(|(_, bytes)| bytes).sum();
    Ok((held, whole))
}

unsafe extern "C" {
    /// Where this library is mapped. (The linker's.)
    static __ImageBase: u8;
}

/// The game's, mapped at `game` for good, and this library's, once both are as they are to run. Aside, for it reads what is not in memory yet.
/// (`SUSPECT_NATIVE_CODE_STAYS=0`: like any other memory.)
pub(crate) fn stays(game: usize) {
    if std::env::var("SUSPECT_NATIVE_CODE_STAYS").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let held = move || {
        let began = std::time::Instant::now();
        match hold(&[game, &raw const __ImageBase as usize]) {
            Ok((held, whole)) if held < whole => tracing::warn!("system: only {} of {} MiB of code stay in memory", held >> 20, whole >> 20),
            Ok((held, _)) => tracing::info!("system: {} MiB of code stay in memory, after {} ms", held >> 20, began.elapsed().as_millis()),
            Err(e) => tracing::warn!("system: the code is not held in memory: {e}"),
        }
    };
    if let Err(e) = std::thread::Builder::new().name("pc-code".into()).spawn(held) {
        tracing::warn!("system: the code is not held in memory: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::ProcessStatus::{K32EmptyWorkingSet, K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION};
    use windows_sys::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentProcess};

    /// How many pages of these are in the process's memory, and how many there are.
    fn there(all: &[(usize, usize)]) -> (usize, usize) {
        let pages = all.iter().flat_map(|&(at, bytes)| (at..at + bytes).step_by(4096));
        let mut said: Vec<_> = pages.map(|at| PSAPI_WORKING_SET_EX_INFORMATION { VirtualAddress: at as *mut _, ..Default::default() }).collect();
        // SAFETY: a question about this process, with room for the answers.
        assert!(unsafe { K32QueryWorkingSetEx(HANDLE(GetCurrentProcess()), said.as_mut_ptr().cast(), size_of_val(&said[..]) as u32) }.as_bool());
        // SAFETY: a number throughout.
        (said.iter().filter(|page| unsafe { page.VirtualAttributes.Flags } & 1 == 1).count(), said.len())
    }

    #[test]
    fn code_that_is_held_stays_when_windows_takes_all_it_can() {
        // SAFETY: this program's own image; and its working set, which it gets back as it goes on.
        let (base, empty) = unsafe { (GetModuleHandleW(std::ptr::null()) as usize, || K32EmptyWorkingSet(HANDLE(GetCurrentProcess())).as_bool()) };
        let all = read_only(base);
        assert!(all.iter().any(|&(at, bytes)| (at..at + bytes).contains(&(read_only as *const () as usize))), "its code is among them");
        assert!(empty());
        let (before, pages) = there(&all);
        assert!(before < pages / 2, "{before} of {pages} were not taken");
        assert_eq!(hold(&[base]).unwrap(), (pages * 4096, pages * 4096));
        assert!(empty());
        assert_eq!(there(&all), (pages, pages));
    }
}
