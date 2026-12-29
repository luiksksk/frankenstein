//! Intel's XeSS as far as its library is concerned (`libxess.dll`, the player's own: where it is looked for is [`super::folders`]). It runs on every card
//! with shader model 6.4. Its signature is checked before it is loaded (`SUSPECT_NATIVE_XESS_VERIFY=0`: not), and it is loaded only once somebody asks for
//! XeSS by its name. The engine's side is [`crate::render`]'s `xess.rs`. From Mandy's `crates/leonida-gpu/src/xess.rs` (GPL-3.0), which has it from
//! earlier ports.
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::core::Interface;

/// `xess_context_handle_t`.
type Handle = *mut c_void;
type LogFn = unsafe extern "C" fn(*const c_char, i32);

/// `xess_version_t`.
#[repr(C)]
#[derive(Default)]
struct Version {
    major: u16,
    minor: u16,
    patch: u16,
    reserved: u16,
}

/// `xess_d3d12_init_params_t`.
#[repr(C)]
struct InitParams {
    output: [u32; 2],
    quality: i32,
    flags: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    temp_buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    temp_texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
}

/// `xess_d3d12_execute_params_t`.
#[repr(C)]
struct ExecuteParams {
    colour: *mut c_void,
    vectors: *mut c_void,
    depth: *mut c_void,
    exposure: *mut c_void,
    responsive_mask: *mut c_void,
    output: *mut c_void,
    jitter: [f32; 2],
    exposure_scale: f32,
    reset_history: u32,
    input: [u32; 2],
    /// Where the colour, the motion vectors, the depth, the mask, a reserved
    /// one and the output begin in their textures.
    bases: [[u32; 2]; 6],
    descriptor_heap: *mut c_void,
    descriptor_heap_offset: u32,
}

const _: () = {
    assert!(size_of::<Version>() == 8);
    assert!(size_of::<InitParams>() == 64);
    assert!(std::mem::offset_of!(InitParams, temp_buffer_heap) == 24);
    assert!(size_of::<ExecuteParams>() == 136);
    assert!(std::mem::offset_of!(ExecuteParams, jitter) == 48);
    assert!(std::mem::offset_of!(ExecuteParams, input) == 64);
    assert!(std::mem::offset_of!(ExecuteParams, descriptor_heap) == 120);
};

const SUCCESS: i32 = 0;
/// A result above 0 is a warning: the call did its work.
const OLD_DRIVER: i32 = 2;

// `xess_init_flags_t`.
const HIGH_RES_MV: u32 = 1 << 0;
const INVERTED_DEPTH: u32 = 1 << 1;
const LDR_INPUT_COLOR: u32 = 1 << 6;
const JITTERED_MV: u32 = 1 << 7;
const ENABLE_AUTOEXPOSURE: u32 = 1 << 8;

/// `FFX_UPSCALE_ENABLE_HIGH_DYNAMIC_RANGE` of the title's create flags (the
/// others: [`super::fsr`]).
const FFX_HDR: u32 = 1 << 0;

/// `xess_quality_settings_t`, from the largest input to the smallest.
const QUALITIES: [(i32, &str); 7] = [
    (106, "native anti-aliasing"),
    (105, "ultra quality plus"),
    (104, "ultra quality"),
    (103, "quality"),
    (102, "balanced"),
    (101, "performance"),
    (100, "ultra performance"),
];

/// Messages of the library's kept in the log: warnings and errors.
const LOG_WARNING: i32 = 2;

/// Intel's calls.
struct Api {
    create: unsafe extern "C" fn(device: *mut c_void, out: *mut Handle) -> i32,
    destroy: unsafe extern "C" fn(Handle) -> i32,
    init: unsafe extern "C" fn(Handle, *const InitParams) -> i32,
    execute: unsafe extern "C" fn(Handle, list: *mut c_void, *const ExecuteParams) -> i32,
    /// `xessGetOptimalInputResolution`: for an output size and a quality
    /// setting, the best input size, the least and the largest.
    sizes: unsafe extern "C" fn(Handle, *const [u32; 2], i32, *mut [u32; 2], *mut [u32; 2], *mut [u32; 2]) -> i32,
    set_scale: unsafe extern "C" fn(Handle, f32, f32) -> i32,
    set_exposure: unsafe extern "C" fn(Handle, f32) -> i32,
    set_logging: unsafe extern "C" fn(Handle, i32, LogFn) -> i32,
    driver: unsafe extern "C" fn(Handle) -> i32,
}

/// The library, once loaded: never unloaded (a context may outlive its use).
static API: OnceLock<Api> = OnceLock::new();
static VERSION: OnceLock<String> = OnceLock::new();
/// Intel's card has an older driver than the library would have.
static DRIVER_IS_OLD: AtomicBool = AtomicBool::new(false);

/// How the library stands in this run.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stand {
    /// Never asked for.
    NotAsked,
    Loading,
    Ready,
    /// `libxess.dll` is in none of its places: looked for again when XeSS is
    /// asked for again.
    NoFile,
    /// It is in none of them, and the launcher fetches it now ([`fetch`]).
    Fetching,
    /// It could not be fetched: tried again when XeSS is asked for again.
    NotFetched(String),
    /// A call failed: XeSS is tried once more from then on ([`TRIES`]).
    Resting(String, Instant),
    /// Refused, or given up behind a failed call: for the rest of the run.
    Refused(String),
}

static STAND: Mutex<Stand> = Mutex::new(Stand::NotAsked);
/// [`Stand::Ready`], read at every frame.
static READY: AtomicBool = AtomicBool::new(false);

fn stand() -> MutexGuard<'static, Stand> {
    STAND.lock().unwrap_or_else(|e| e.into_inner())
}

/// XeSS can answer.
pub(crate) fn ready() -> bool {
    READY.load(Acquire) || RESTS.load(Acquire) && rested(&mut stand(), Instant::now())
}

/// [`Stand::Resting`], read at every frame.
static RESTS: AtomicBool = AtomicBool::new(false);

/// Whether what failed has rested long enough to be tried again (`stand` then says that it can answer).
fn rested(stand: &mut Stand, now: Instant) -> bool {
    if !matches!(stand, Stand::Resting(_, until) if now >= *until) {
        return *stand == Stand::Ready;
    }
    *stand = Stand::Ready;
    RESTS.store(false, Release);
    READY.store(true, Release);
    tracing::info!("upscaler: XeSS is tried again");
    true
}

/// The library's calls, one at a time whatever the context: it is not safe
/// for more, and a context goes on the thread that finds its lists run while
/// another records.
fn calling() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The library's version, once it is loaded.
pub(crate) fn version() -> Option<&'static str> {
    VERSION.get().map(String::as_str)
}

/// Why XeSS, asked for, does not answer: for the settings menu, in the
/// player's words where a file is all that lacks. None where it can answer.
pub(crate) fn status() -> Option<String> {
    said_of(&stand())
}

fn said_of(stand: &Stand) -> Option<String> {
    use suspect_core::i18n::{format, text};
    match stand {
        Stand::Ready => None,
        Stand::NotAsked | Stand::Loading => Some(text("status.xess_loading").to_owned()),
        Stand::NoFile => Some(text("status.xess_no_file").to_owned()),
        Stand::Fetching => Some(format("status.xess_fetching", &[&fetched_so_far()])),
        Stand::NotFetched(why) => Some(format("status.xess_not_fetched", &[why])),
        Stand::Resting(why, _) => Some(format("status.xess_rests", &[why])),
        Stand::Refused(why) => Some(format("status.xess_refused", &[why])),
    }
}

/// Intel advises a newer graphics driver.
pub(crate) fn driver_is_old() -> bool {
    DRIVER_IS_OLD.load(Relaxed)
}

/// XeSS is asked for, from any thread: the library is loaded on a thread of
/// its own (its signature is read whole, some 75 MB), once there is a host
/// device; the title's start readies it itself ([`prepare`]).
pub(crate) fn asked() {
    if super::host::host().is_none() || !begins(&mut stand(), || library().is_some() || launcher().is_some()) {
        return;
    }
    let started = std::thread::Builder::new().name("suspect-xess".into()).spawn(|| match load_or_fetch() {
        Ok(line) => tracing::info!("upscaler: XeSS is ready: {line}"),
        Err(why) => tracing::warn!("upscaler: XeSS is not there: {why}"),
    });
    if let Err(why) = started {
        settle(Err(Lacks::Refused(format!("no thread to load it on: {why}"))));
    }
}

/// Whether the library is to be loaded now (`stand` then says so): not yet
/// tried, or its file, missing before, is there (`file`).
fn begins(stand: &mut Stand, file: impl FnOnce() -> bool) -> bool {
    let now = match stand {
        Stand::NotAsked => true,
        Stand::NoFile | Stand::NotFetched(_) => file(),
        _ => false,
    };
    if now {
        *stand = Stand::Loading;
    }
    now
}

/// Loads the library at the title's start, where XeSS is asked for, and sees
/// that the card takes it. Ok: the line to print; Err: why it is not used.
pub(crate) fn prepare() -> Result<String, String> {
    if begins(&mut stand(), || true) {
        return load();
    }
    match &*stand() {
        Stand::Ready => Ok(format!("XeSS {}", version().unwrap_or("?"))),
        Stand::Refused(why) => Err(why.clone()),
        _ => Err("it is being loaded".to_owned()),
    }
}

/// Why the library is not there.
#[derive(Debug)]
enum Lacks {
    File,
    Fetch(String),
    Refused(String),
}

/// Takes down what a load found.
fn settle(found: Result<(), Lacks>) {
    let mut stand = stand();
    *stand = match found {
        Ok(()) => Stand::Ready,
        Err(Lacks::File) => Stand::NoFile,
        Err(Lacks::Fetch(why)) => Stand::NotFetched(why),
        Err(Lacks::Refused(why)) => Stand::Refused(why),
    };
    READY.store(*stand == Stand::Ready, Release);
}

/// How often XeSS is tried in a run, and how long it rests behind a failure: a card that is full for a moment refuses a context, and has room for
/// it a little later.
const TRIES: u64 = 4;
const REST: Duration = Duration::from_secs(20);

/// XeSS failed (`why`): another does it for a while, and behind the last of its [`TRIES`] until the next start.
pub(crate) fn give_up(why: &str) {
    static FAILED: AtomicU64 = AtomicU64::new(0);
    let mut stand = stand();
    if matches!(*stand, Stand::Refused(_) | Stand::Resting(..)) {
        return;
    }
    let failed = FAILED.fetch_add(1, Relaxed) + 1;
    READY.store(false, Release);
    if failed < TRIES {
        tracing::warn!("upscaler: XeSS failed ({failed} of {TRIES}), and is tried again in {} s: {why}", REST.as_secs());
        *stand = Stand::Resting(why.to_owned(), Instant::now() + REST);
        RESTS.store(true, Release);
    } else {
        tracing::error!("upscaler: XeSS is given up for this run: {why}");
        *stand = Stand::Refused(why.to_owned());
    }
}

/// `suspect-native.exe` as it was started: it knows how to fetch Intel's files.
fn launcher() -> Option<PathBuf> {
    std::env::var_os("SUSPECT_NATIVE_LAUNCHER").map(PathBuf::from).filter(|exe| exe.is_file())
}

/// How much of Intel's archive is there: `12 / 77 MB`.
fn fetched_so_far() -> String {
    let part = crate::render::home().map(|home| home.join(super::FETCHED).join("XeSS_SDK.zip.part"));
    let there = part.and_then(|part| std::fs::metadata(part).ok()).map_or(0, |of| of.len());
    std::format!("{} / 77 MB", there / 1_000_000)
}

/// Has the launcher fetch Intel's files from Intel's own page, without a window: whoever picks XeSS wants them, and the menu says what goes on.
fn fetch(launcher: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut run = std::process::Command::new(launcher);
    run.arg("get-xess").stdin(std::process::Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    // (Where this program looks for them.)
    if let Some(home) = crate::render::home() {
        run.env("SUSPECT_NATIVE_HOME", home);
    }
    let ran = run.output().map_err(|e| std::format!("{}: {e}", launcher.display()))?;
    let said = [ran.stdout, ran.stderr].map(|said| String::from_utf8_lossy(&said).trim().to_owned()).join("\n");
    tracing::info!("upscaler: Intel's files, fetched by the launcher ({}): {said}", ran.status);
    if ran.status.success() { Ok(()) } else { Err(why_of(&said)) }
}

/// The line of a fetch that says what went wrong: the last of the script's own, which are indented.
fn why_of(said: &str) -> String {
    let own = said.lines().filter(|line| line.starts_with("  ")).next_back();
    own.or(said.lines().next_back()).map_or("?", str::trim).chars().take(160).collect()
}

/// [`load`], and where the library is nowhere, once more behind its fetch.
fn load_or_fetch() -> Result<String, String> {
    let said = load();
    let Some(launcher) = launcher().filter(|_| *stand() == Stand::NoFile) else { return said };
    *stand() = Stand::Fetching;
    tracing::info!("upscaler: Intel's files are not here: {} fetches them", launcher.display());
    match fetch(&launcher) {
        Ok(()) => load(),
        Err(why) => {
            settle(Err(Lacks::Fetch(why.clone())));
            Err(why)
        }
    }
}

fn load() -> Result<String, String> {
    let found = open();
    let said = match &found {
        Ok(line) => Ok(line.clone()),
        Err(Lacks::File) => {
            Err(super::folder_with(&[LIBRARY]).err().unwrap_or_default())
        }
        Err(Lacks::Refused(why) | Lacks::Fetch(why)) => Err(why.clone()),
    };
    settle(found.map(|_| ()));
    said
}

const LIBRARY: &str = "libxess.dll";

/// Where the library is: the first of its places that has it.
fn library() -> Option<PathBuf> {
    super::folder_with(&[LIBRARY]).ok().map(|folder| folder.join(LIBRARY))
}

/// Loads the library, once in a run, and makes and lets go a context on the
/// host device: that says whether the card and its driver take XeSS.
fn open() -> Result<String, Lacks> {
    let file = library().ok_or(Lacks::File)?;
    let host = super::host::host().ok_or_else(|| Lacks::Refused("no host D3D12 device".to_owned()))?;
    if super::xefg::verify_wanted() {
        super::slfg::authenticode(&file).map_err(|code| {
            Lacks::Refused(format!(
                "{} is not validly signed ({code:#x}; SUSPECT_NATIVE_XESS_VERIFY=0 skips the check)",
                file.display()
            ))
        })?;
    }
    let (api, version) = calls(&file).map_err(Lacks::Refused)?;
    let api = API.get_or_init(|| api);
    let _ = VERSION.set(version.clone());
    let probe = Runtime::new(api, host.device.as_raw()).map_err(Lacks::Refused)?;
    let driver = {
        let _one = calling();
        // SAFETY: the context just made.
        unsafe { (api.driver)(probe.handle) }
    };
    if driver == OLD_DRIVER {
        DRIVER_IS_OLD.store(true, Relaxed);
        tracing::warn!("upscaler: XeSS works better with a newer graphics driver, Intel's library says");
    }
    Ok(format!("XeSS {version}, {}", file.display()))
}

/// The library's exports, and its version.
fn calls(file: &Path) -> Result<(Api, String), String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(file.as_os_str()).chain([0]).collect();
    // Its own folder and System32 only, never the current folder.
    // SAFETY: a terminated full path.
    let module = unsafe {
        LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32)
    };
    if module.is_null() {
        return Err(format!("{} did not load ({})", file.display(), std::io::Error::last_os_error()));
    }
    let find = |name: &CStr| -> Result<usize, String> {
        // SAFETY: a loaded module and a terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .map(|at| at as usize)
            .ok_or_else(|| format!("{} has no {}", file.display(), name.to_string_lossy()))
    };
    macro_rules! export {
        ($name:literal) => {
            // SAFETY: the SDK's export, of the signature of where it goes.
            unsafe { std::mem::transmute::<usize, _>(find($name)?) }
        };
    }
    let of: unsafe extern "C" fn(*mut Version) -> i32 = export!(c"xessGetVersion");
    let mut v = Version::default();
    // SAFETY: room for the answer.
    let known = unsafe { of(&mut v) } >= SUCCESS;
    let version = if known { format!("{}.{}.{}", v.major, v.minor, v.patch) } else { "?".to_owned() };
    let api = Api {
        create: export!(c"xessD3D12CreateContext"),
        destroy: export!(c"xessDestroyContext"),
        init: export!(c"xessD3D12Init"),
        execute: export!(c"xessD3D12Execute"),
        sizes: export!(c"xessGetOptimalInputResolution"),
        set_scale: export!(c"xessSetVelocityScale"),
        set_exposure: export!(c"xessSetExposureMultiplier"),
        set_logging: export!(c"xessSetLoggingCallback"),
        driver: export!(c"xessIsOptimalDriver"),
    };
    Ok((api, version))
}

/// The library's warnings and errors, the first 50; from any of its threads.
unsafe extern "C" fn message(text: *const c_char, level: i32) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    if text.is_null() || SAID.fetch_add(1, Relaxed) >= 50 {
        return;
    }
    // SAFETY: a terminated string, valid for the call.
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    tracing::warn!(level, "upscaler: Intel's XeSS says: {}", text.trim_end());
}

/// What a result of the library's means (`xess_result_t`).
fn result_text(result: i32) -> String {
    let meaning = match result {
        SUCCESS => "success",
        1 => "a folder for its dumps is not there",
        OLD_DRIVER => "an old driver",
        -1 => "this card is not supported",
        -2 => "this graphics driver is not supported",
        -3 => "the context was not initialised",
        -4 => "an argument it does not take",
        -5 => "not enough memory on the card",
        -6 => "the device refused a call",
        -7 => "not implemented",
        -8 => "not a context of its own",
        -9 => "an operation is not over",
        -10 => "not supported as it is set up",
        -11 => "a library of its own did not load",
        -12 => "calls out of order",
        _ => "an unknown failure",
    };
    format!("{result}: {meaning}")
}

fn done(what: &str, result: i32) -> Result<(), String> {
    if result >= SUCCESS { Ok(()) } else { Err(format!("{what} failed ({})", result_text(result))) }
}

/// The flags a context is initialised with, for the title's create flags.
/// The title asks its upscaler to find the exposure of its HDR colour itself,
/// and so does this one; an LDR colour has none to find.
fn init_flags(title: u32) -> u32 {
    let of = |flag: u32, ours: u32| if title & flag != 0 { ours } else { 0 };
    let exposure = if title & FFX_HDR != 0 { ENABLE_AUTOEXPOSURE } else { LDR_INPUT_COLOR };
    of(super::fsr::DISPLAY_RESOLUTION_MV, HIGH_RES_MV)
        | of(super::fsr::DEPTH_INVERTED, INVERTED_DEPTH)
        | of(super::fsr::MV_JITTERED, JITTERED_MV)
        | exposure
}

/// The least and the largest of the sizes a quality setting takes.
type Range = [[u32; 2]; 2];

fn holds(range: Range, size: [u32; 2]) -> bool {
    (0..2).all(|i| (range[0][i]..=range[1][i]).contains(&size[i]))
}

/// The quality setting to make a context with, for frames of `render`: the
/// first of [`QUALITIES`] whose sizes (`range`) hold it, and those. The native
/// one takes the output's size alone: a render size a few lines under it (the
/// title's are multiples of 16) goes to the next.
fn fitting(render: [u32; 2], mut range: impl FnMut(i32) -> Option<Range>) -> Option<(usize, Range)> {
    (0..QUALITIES.len()).find_map(|i| range(QUALITIES[i].0).filter(|&r| holds(r, render)).map(|r| (i, r)))
}

/// A context of the library's. Destroyed when the last share goes: the
/// title's context's, and each host list's that recorded with it
/// ([`super::host::HostList::hold`]), let go once it has run: the library
/// lets its textures, heaps and pipelines go at once.
struct Runtime {
    api: &'static Api,
    handle: Handle,
    /// The output size it was made for, and the input sizes it takes.
    output: [u32; 2],
    range: Range,
    state: Mutex<State>,
}

// SAFETY: the library's handle, used by one thread at a time ([`calling`]).
unsafe impl Send for Runtime {}
// SAFETY: as above.
unsafe impl Sync for Runtime {}

/// What a context was last told, and its history.
#[derive(Default)]
struct State {
    /// The motion vectors' scale and the exposure multiplier it has; none
    /// before the first.
    scale: Option<[f32; 2]>,
    exposure: Option<f32>,
    /// When the frame before this one was upscaled, if it was: its history
    /// goes on from there.
    upscaled: Option<Instant>,
}

/// A history older than this is not gone on from: the title stopped upscaling
/// meanwhile (a full-screen menu, a load), and its motion vectors span one
/// frame.
const HISTORY_GAP: Duration = Duration::from_secs(1);

impl State {
    /// A frame begins: whether its history is to start anew. There is none
    /// for the next until `upscaled` says that this one was.
    fn starts_anew(&mut self, asked: bool, now: Instant) -> bool {
        let last = self.upscaled.take();
        asked || last.is_none_or(|last| now.saturating_duration_since(last) > HISTORY_GAP)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let result = {
            let _one = calling();
            // SAFETY: a context the library made, used by nothing still to run.
            unsafe { (self.api.destroy)(self.handle) }
        };
        if result < SUCCESS {
            tracing::warn!(result = %result_text(result), "XeSS: a context could not be destroyed");
        }
        DESTROYED.fetch_add(1, Relaxed);
    }
}

impl Runtime {
    /// A context not initialised yet.
    fn new(api: &'static Api, device: *mut c_void) -> Result<Runtime, String> {
        let mut handle: Handle = null_mut();
        let result = {
            let _one = calling();
            // SAFETY: the host device and room for the answer.
            unsafe { (api.create)(device, &mut handle) }
        };
        done("making a context", result)?;
        if handle.is_null() {
            return Err("making a context gave none".to_owned());
        }
        CREATED.fetch_add(1, Relaxed);
        Ok(Runtime { api, handle, output: [0; 2], range: [[0; 2]; 2], state: Mutex::new(State::default()) })
    }

    /// A context for the title's (its create `flags`), for frames of `render`
    /// to `output`. The library builds its pipelines and sends its network to
    /// the card before it returns.
    fn make(
        api: &'static Api,
        device: *mut c_void,
        flags: u32,
        render: [u32; 2],
        output: [u32; 2],
    ) -> Result<Runtime, String> {
        let began = Instant::now();
        let mut runtime = Runtime::new(api, device)?;
        let handle = runtime.handle;
        {
            let _one = calling();
            // SAFETY: the context just made, and a callback of the program's.
            unsafe { (api.set_logging)(handle, LOG_WARNING, message) };
        }
        let sizes = |quality| {
            let (mut best, mut least, mut most) = ([0; 2], [0; 2], [0; 2]);
            let _one = calling();
            // SAFETY: the context, and sizes alive for the call.
            let result = unsafe { (api.sizes)(handle, &output, quality, &mut best, &mut least, &mut most) };
            // (The native setting has one size, and may name no range.)
            let range = if holds([least, most], best) { [least, most] } else { [best, best] };
            (result >= SUCCESS).then_some(range)
        };
        let Some((quality, range)) = fitting(render, sizes) else {
            return Err(format!("no quality setting takes {}x{} for {}x{}", render[0], render[1], output[0], output[1]));
        };
        let flags = init_flags(flags);
        let params = InitParams {
            output,
            quality: QUALITIES[quality].0,
            flags,
            creation_node_mask: 0,
            visible_node_mask: 0,
            temp_buffer_heap: null_mut(),
            buffer_heap_offset: 0,
            temp_texture_heap: null_mut(),
            texture_heap_offset: 0,
            pipeline_library: null_mut(),
        };
        let result = {
            let _one = calling();
            // SAFETY: the context, which no list has recorded with yet, and
            // parameters alive for the call.
            unsafe { (api.init)(handle, &params) }
        };
        done("initialising the context", result)?;
        (runtime.output, runtime.range) = (output, range);
        tracing::info!(
            quality = QUALITIES[quality].1,
            flags = format_args!("{flags:#x}"),
            render = format_args!("{}x{}", render[0], render[1]),
            takes = format_args!("{}x{} to {}x{}", range[0][0], range[0][1], range[1][0], range[1][1]),
            output = format_args!("{}x{}", output[0], output[1]),
            ms = began.elapsed().as_millis() as u64,
            "XeSS: a context for the title's upscaler"
        );
        Ok(runtime)
    }

    /// Whether it takes a frame of `given`'s sizes.
    fn takes(&self, given: &Given) -> bool {
        self.output == given.upscale && holds(self.range, given.render)
    }

    /// Records a frame of `given` into `list`; `textures`: the colour, the
    /// motion vectors, the depth and the output. Ok: whether its history
    /// started anew.
    fn record(&self, list: *mut c_void, textures: [*mut c_void; 4], given: &Given, now: Instant) -> Result<bool, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let reset = state.starts_anew(given.reset, now);
        let (api, handle) = (self.api, self.handle);
        let _one = calling();
        if state.scale != Some(given.vectors_scale) {
            let [x, y] = given.vectors_scale;
            // SAFETY: the context, one caller at a time.
            done("setting the motion vectors' scale", unsafe { (api.set_scale)(handle, x, y) })?;
            state.scale = Some(given.vectors_scale);
        }
        let exposure = 1.0 / given.pre_exposure;
        if state.exposure != Some(exposure) {
            // SAFETY: as above.
            done("setting the exposure", unsafe { (api.set_exposure)(handle, exposure) })?;
            state.exposure = Some(exposure);
        }
        let [colour, vectors, depth, output] = textures;
        let params = ExecuteParams {
            colour,
            vectors,
            depth,
            exposure: null_mut(),
            responsive_mask: null_mut(),
            output,
            jitter: given.jitter,
            exposure_scale: 1.0,
            reset_history: u32::from(reset),
            input: given.render,
            bases: [[0; 2]; 6],
            descriptor_heap: null_mut(),
            descriptor_heap_offset: 0,
        };
        // SAFETY: an initialised context, an open list, and live textures in
        // the states the library reads and writes them in.
        done("recording a frame", unsafe { (api.execute)(handle, list, &params) })?;
        state.upscaled = Some(now);
        Ok(reset)
    }
}

/// What a dispatch of the title's gives besides its textures, read and made
/// sound by [`crate::dlss::dispatch`].
pub(crate) struct Given {
    pub jitter: [f32; 2],
    pub vectors_scale: [f32; 2],
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    /// Finite and above 0.
    pub pre_exposure: f32,
    pub reset: bool,
}

/// Contexts of the library's made and gone since the start.
static CREATED: AtomicU64 = AtomicU64::new(0);
static DESTROYED: AtomicU64 = AtomicU64::new(0);

/// A context of the library's for pictures of one size. Whoever records with it keeps it until the card is through with that.
#[derive(Clone)]
pub struct Upscaler(Arc<Runtime>);

impl Upscaler {
    /// `flags`: what the engine says of its pictures (`ffx_upscale.h`), `render` and `output` the sizes. The library makes its programs meanwhile.
    pub fn new(flags: u32, render: [u32; 2], output: [u32; 2]) -> Result<Upscaler, String> {
        let api = API.get().filter(|_| ready()).ok_or("the library is not loaded")?;
        let host = super::host::host().ok_or("there is no card")?;
        Runtime::make(api, host.device.as_raw(), flags, render, output).map(|made| Upscaler(Arc::new(made)))
    }

    /// Whether it takes pictures of these sizes.
    pub fn takes(&self, given: &Given) -> bool {
        self.0.takes(given)
    }

    /// Records one. `textures`: the picture, how it moved, its depth, and where it goes, each as the library reads and writes them.
    pub fn record(&self, list: *mut c_void, textures: [*mut c_void; 4], given: &Given) -> Result<(), String> {
        self.0.record(list, textures, given, Instant::now()).map(|_| ())
    }
}

#[cfg(test)]
mod standing_tests {
    use super::*;

    #[test]
    fn a_missing_library_is_looked_for_and_fetched_again_when_asked_again() {
        for mut stand in [Stand::NoFile, Stand::NotFetched("no network".into())] {
            assert!(!begins(&mut stand, || false));
            assert!(begins(&mut stand, || true) && stand == Stand::Loading);
        }
        for mut stand in [Stand::Loading, Stand::Fetching, Stand::Ready, Stand::Refused(String::new()), Stand::Resting(String::new(), Instant::now())] {
            assert!(!begins(&mut stand, || true), "{stand:?}");
        }
    }

    #[test]
    fn a_failure_rests_and_is_tried_again() {
        let now = Instant::now();
        let mut stand = Stand::Resting("-5: not enough memory on the card".into(), now + REST);
        assert!(!rested(&mut stand, now) && said_of(&stand).unwrap().contains("-5"));
        assert!(rested(&mut stand, now + REST) && stand == Stand::Ready && said_of(&stand).is_none());
        READY.store(false, Release);
        assert!(!rested(&mut Stand::Refused(String::new()), now));
    }

    #[test]
    fn what_a_fetch_says_last_is_why_it_failed() {
        let said = "Intel XeSS 3.0.2, from github.com/intel/xess:\n  could not get https://github.com/x\nerror: Intel's files did not arrive (see above)";
        assert_eq!(why_of(said), "could not get https://github.com/x");
        assert_eq!((why_of("error: nothing"), why_of("")), ("error: nothing".into(), "?".into()));
    }
}
