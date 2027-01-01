//! NVIDIA's low latency mode, "Reflex" (`docs/PC_RENDER.md`, "Reflex").
//!
//! The driver holds the engine's thread at the start of a tick of the game until the card can take the frame that tick makes, so what the player
//! does is read as late as it can be. For that it is called there, and it is told where a frame's simulation, its lists and its present begin and end,
//! each time with the frame's number. While we make pictures between the engine's, the driver takes each present for a frame and never holds a tick: how long
//! one waits is our own reckoning then ([`lead`]). The number is given at the tick and goes along with the frame:
//!
//! * the tick's thread turns the frame heaps once the frame is built ([`frame_built`]);
//! * the engine's thread that draws takes it from there as it begins ([`posting`]), and puts it into a queue;
//! * the thread that feeds the card takes the oldest as its frame begins ([`submit_begin`]), and the present after that carries it.
//!
//! A frame no tick built (the loading screen) gets a number of its own. The driver is not loaded before the mode is on, and on a card that is not
//! NVIDIA's nothing happens but one line in the log. From Darner's `reflex.rs` (GPL-3.0-or-later).
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use suspect_game::hooks::Hooks;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4};
use windows::core::Interface;

use super::driver_profile::{Driver, NVIDIA};
use super::lead;
use super::streamline;
use crate::intel::xefg::Latency;

const SET_SLEEP_MODE: u32 = 0xac1c_a9e0;
const SLEEP: u32 = 0x852c_d1d2;
const SET_LATENCY_MARKER: u32 = 0xd998_4c05;

/// `NV_SET_SLEEP_MODE_PARAMS_V1`.
#[repr(C)]
struct SleepMode {
    version: u32,
    low_latency: u8,
    boost: u8,
    /// The shortest frame it allows; 0: no limit.
    least_us: u32,
    markers: u8,
    least_queue_time: u8,
    rest: [u8; 30],
}

/// `NV_LATENCY_MARKER_PARAMS_V1`.
#[repr(C)]
struct Marker {
    version: u32,
    frame: u64,
    kind: u32,
    rest: [u64; 8],
}

const _: () = assert!(size_of::<SleepMode>() == 44 && size_of::<Marker>() == 88);

const fn version<T>() -> u32 {
    size_of::<T>() as u32 | 1 << 16
}

/// `NV_LATENCY_MARKER_TYPE`.
#[derive(Clone, Copy)]
#[repr(u32)]
enum Kind {
    SimulationStart = 0,
    SimulationEnd = 1,
    SubmitStart = 2,
    SubmitEnd = 3,
    PresentStart = 4,
    PresentEnd = 5,
}

struct Api {
    /// (It lives as long as the process.)
    device: usize,
    set_sleep_mode: unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32,
    sleep: unsafe extern "C" fn(*mut c_void) -> i32,
    marker: unsafe extern "C" fn(*mut c_void, *mut Marker) -> i32,
}

const OFF: u8 = 0;
const ON: u8 = 1;
const BOOST: u8 = 2;
/// With one of them: a tick waits by our own reckoning, and the driver's low latency mode is off.
const OURS: u8 = 4;
/// The driver has not been told anything yet.
const NOTHING: u8 = u8::MAX;

/// Looked for when the mode is first to be on.
static API: OnceLock<Result<Api, String>> = OnceLock::new();
/// Who holds the threads and is told of the frames: the driver itself, or Streamline in front of it.
enum Way {
    Driver(&'static Api),
    Streamline,
    /// Intel's library, while XeSS makes the pictures between the engine's.
    Intel(Arc<Latency>),
    /// Nobody waits; the frames have numbers for [`MEASURES`] alone.
    Nobody,
}

/// The mode was given by way of Streamline.
static BY_STREAMLINE: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicU8 = AtomicU8::new(ON);
static GIVEN: AtomicU8 = AtomicU8::new(NOTHING);
/// We make pictures between the engine's.
static GENERATES: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Intel's frame generation comes with its own low latency ([`crate::intel::xefg`]) and needs it on: that is told of the frames then, and holds the ticks.
/// Two that hold frames back would wait for each other, so the driver's mode is off meanwhile, whatever the setting says. (Darner's `f23b2692`,
/// GPL-3.0-or-later.)
static INTELS: Mutex<Option<Arc<Latency>>> = Mutex::new(None);
/// There is one.
static RESTS: AtomicBool = AtomicBool::new(false);

/// `SUSPECT_NATIVE_LATENCY_STATS=1`: frames are followed from the reading of the pads to the present whoever holds them back, for the log's lines.
static MEASURES: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| suspect_core::switch::on("SUSPECT_NATIVE_LATENCY_STATS"));

/// `SUSPECT_NATIVE_REFLEX_WITH_XEFG=1`: the driver's low latency stays on beside Intel's.
pub(crate) fn both() -> bool {
    static BOTH: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("SUSPECT_NATIVE_REFLEX_WITH_XEFG").is_ok_and(|v| v.trim() == "1"));
    *BOTH
}

/// Intel's low latency, as long as XeSS has the window's buffers.
pub(crate) fn by_intel(latency: Option<&Arc<Latency>>) {
    *INTELS.lock().unwrap_or_else(PoisonError::into_inner) = latency.cloned();
    forget();
    let on = latency.is_some();
    if RESTS.swap(on, Relaxed) != on {
        tracing::info!("Reflex: {}", if on { "rests while XeSS makes pictures, whose own low latency holds the frames back" } else { "goes on as the setting says" });
    }
}

/// Numbers of before are not to come up when frames are told of anew.
fn forget() {
    BUILT.store(0, Relaxed);
    FRAME.store(0, Relaxed);
    *submitting() = Submitting::new();
}

/// Whether anybody is told of the frames.
fn counts() -> bool {
    ACTIVE.load(Relaxed) || RESTS.load(Relaxed) || *MEASURES
}

/// What the setting says: 0 off, 1 on, 2 on with the card at its highest clock; none: on. Any thread, any time: the engine's next thread that comes by
/// tells the driver.
pub(crate) fn set(value: Option<f64>) {
    WANTED.store(mode(value), Relaxed);
}

/// The mode the driver is in, by the same numbers.
pub(super) fn now() -> u8 {
    if ACTIVE.load(Relaxed) { GIVEN.load(Relaxed) & !OURS } else { OFF }
}

/// Whether we make pictures between the engine's from here on.
pub(super) fn generates(ours: bool) {
    GENERATES.store(ours, Relaxed);
}

/// Whether ticks wait by our own reckoning.
pub(super) fn ours() -> bool {
    ACTIVE.load(Relaxed) && !BY_STREAMLINE.load(Relaxed) && GIVEN.load(Relaxed) & OURS != 0
}

fn mode(value: Option<f64>) -> u8 {
    match value {
        None => ON,
        Some(v) if v >= 1.5 => BOOST,
        Some(v) if v >= 0.5 => ON,
        Some(_) => OFF,
    }
}

/// Streamline is left alone: the driver is told the mode by us from here on.
pub(super) fn anew() {
    GIVEN.store(NOTHING, Release);
}

/// What Streamline generates needs the mode on, whatever the setting says; the setting counts again once nothing is wanted of it.
fn meant(wanted: u8, needed: bool) -> u8 {
    if needed { wanted.max(ON) } else { wanted }
}

/// A mode that is on, and who sees to the wait.
fn waited(mode: u8, generates: bool) -> u8 {
    if mode != OFF && generates { mode | OURS } else { mode }
}

fn api() -> Option<Way> {
    // (Intel's buffers bring a latency mode of their own, and two that make threads sleep are at each other's throats. `SUSPECT_NATIVE_REFLEX_WITH_XEFG=1`: both.)
    let asked = if crate::intel::xefg::presents() && !both() { OFF } else { WANTED.load(Relaxed) };
    let wanted = waited(meant(asked, streamline::needs_reflex()), GENERATES.load(Relaxed));
    if GIVEN.load(Acquire) != wanted {
        give(wanted);
    }
    if RESTS.load(Relaxed) {
        return INTELS.lock().unwrap_or_else(PoisonError::into_inner).clone().map(Way::Intel);
    }
    if !ACTIVE.load(Relaxed) {
        return MEASURES.then_some(Way::Nobody);
    }
    if BY_STREAMLINE.load(Relaxed) { Some(Way::Streamline) } else { Some(Way::Driver(API.get()?.as_ref().ok()?)) }
}

/// `SUSPECT_NATIVE_REFLEX_WITHIN=0`: the driver's sleep weighs the frames alone, as before. By itself also what overlaps within one: the engine sends a
/// frame in some ten submissions while it still records it, and a sleep that knows the frames alone lets the tick begin so late that the card runs
/// dry between two of them. (Origin: NOTICE.md.)
static WITHIN: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| super::stays_on("SUSPECT_NATIVE_REFLEX_WITHIN"));

/// `NvAPI_D3D_SetSleepMode`.
type SetSleepMode = unsafe extern "C" fn(*mut c_void, *mut SleepMode) -> i32;

/// The mode for the driver, and again without [`WITHIN`] if it refuses it with that.
fn set_mode(set: SetSleepMode, device: usize, mode: &mut SleepMode) -> i32 {
    mode.least_queue_time = (mode.low_latency != 0 && *WITHIN).into();
    // SAFETY: the renderer's device, and a structure of the version it names.
    let answer = unsafe { set(device as *mut c_void, mode) };
    if answer == 0 || mode.least_queue_time == 0 {
        return answer;
    }
    mode.least_queue_time = 0;
    // SAFETY: as above.
    unsafe { set(device as *mut c_void, mode) }
}

/// Streamline has no word for [`WITHIN`]: the mode it just gave the driver is given once more, with it. If the driver refuses, Streamline's stays.
fn within_behind_streamline(boost: bool) {
    let Some(card) = super::card::get().filter(|_| *WITHIN) else { return };
    let Ok(driver) = Driver::load() else { return };
    // SAFETY: the driver's function of this number, with its signature from `nvapi.h`.
    let Ok(set) = (unsafe { driver.get::<SetSleepMode>(SET_SLEEP_MODE) }) else { return };
    // (The marks as Streamline is told.)
    let mut mode =
        SleepMode { version: version::<SleepMode>(), low_latency: 1, boost: boost.into(), least_us: 0, markers: 0, least_queue_time: 0, rest: [0; 30] };
    let answer = set_mode(set, card.device.as_raw() as usize, &mut mode);
    tracing::info!("Reflex: Streamline's mode is given again, weighing what overlaps within a frame ({}): answer {answer} (SUSPECT_NATIVE_REFLEX_WITHIN)", mode.least_queue_time);
}

#[cold]
fn give(wanted: u8) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    if GIVEN.load(Relaxed) == wanted {
        return;
    }
    let given = wanted;
    let (wanted, ours) = (given & !OURS, given & OURS != 0);
    let on = wanted != OFF;
    let through = streamline::has_reflex();
    let api = match through {
        true => None,
        false if on => Some(API.get_or_init(load)),
        false => API.get(),
    };
    let active = match api {
        None if through => {
            let answer = streamline::reflex_set(wanted.into());
            if on && answer == 0 {
                within_behind_streamline(wanted == BOOST);
            }
            let raised = if wanted > WANTED.load(Relaxed) { " (its generated pictures need it, so it is on although the setting says off)" } else { "" };
            tracing::info!("Reflex by Streamline: low latency mode {}{raised}, answer {answer}", ["off", "on", "on, with boost"][usize::from(wanted.min(BOOST))]);
            on && answer == 0
        }
        None => false,
        Some(Err(why)) => {
            if on {
                tracing::info!("Reflex: not there: {why}");
            }
            false
        }
        Some(Ok(api)) => {
            let boost = wanted == BOOST;
            let mut mode = SleepMode {
                version: version::<SleepMode>(),
                // (Its own way to wait would only come on top of ours.)
                low_latency: (on && !ours).into(),
                boost: boost.into(),
                least_us: 0,
                markers: 1,
                least_queue_time: 0,
                rest: [0; 30],
            };
            let answer = set_mode(api.set_sleep_mode, api.device, &mut mode);
            if answer != 0 {
                tracing::warn!("Reflex: the driver refuses the low latency mode: {answer}");
            } else {
                tracing::info!("Reflex: low latency mode {}{}", if boost { "on, with boost" } else if on { "on" } else { "off" }, if ours { ", and the wait is ours" } else { "" });
            }
            on && answer == 0
        }
    };
    if !active {
        forget();
    }
    BY_STREAMLINE.store(through, Relaxed);
    lead::anew();
    ACTIVE.store(active, Relaxed);
    GIVEN.store(given, Release);
}

fn load() -> Result<Api, String> {
    let device = &super::card::get().ok_or("there is no device")?.device;
    // SAFETY: plain queries about the card the device is of.
    let vendor = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(|e| format!("which card it is: {e}"))?;
        let card: IDXGIAdapter1 = factory.EnumAdapterByLuid(device.GetAdapterLuid()).map_err(|e| format!("which card it is: {e}"))?;
        card.GetDesc1().map_err(|e| format!("which card it is: {e}"))?.VendorId
    };
    if vendor != NVIDIA {
        return Err("the card is not NVIDIA's".into());
    }
    let driver = Driver::load().map_err(|why| why.0)?;
    // SAFETY: the driver's functions of these numbers, with their signatures from `nvapi.h`.
    unsafe {
        Ok(Api {
            device: device.as_raw() as usize,
            set_sleep_mode: driver.get(SET_SLEEP_MODE).map_err(|why| why.0)?,
            sleep: driver.get(SLEEP).map_err(|why| why.0)?,
            marker: driver.get(SET_LATENCY_MARKER).map_err(|why| why.0)?,
        })
    }
}

// ---- The frames' numbers ------------------------------------------------------------------------------------------------------------------

/// The last number given; the first is 1.
static LAST: AtomicU64 = AtomicU64::new(0);

fn number() -> u64 {
    LAST.fetch_add(1, Relaxed) + 1
}

/// The tick that runs, the last one that turned the heaps, and the frame that is built and that nobody draws yet (0: none).
static TICK: AtomicU64 = AtomicU64::new(0);
static TURNED: AtomicU64 = AtomicU64::new(0);
static BUILT: AtomicU64 = AtomicU64::new(0);
/// See [`frame`].
static FRAME: AtomicU64 = AtomicU64::new(0);

/// The number of the frame the card is being fed with now, which is the one in the markers of its present; it stays until the next frame begins.
/// 0: the mode is off, or not there.
#[allow(dead_code)]
pub(crate) fn frame() -> u64 {
    if counts() { FRAME.load(Relaxed) } else { 0 }
}

/// So many frames wait at the most; more are of items that never came.
const POSTED: usize = 4;

/// Numbers, and whether a tick gave them.
struct Submitting {
    posted: VecDeque<(u64, bool)>,
    current: Option<(u64, bool)>,
}

impl Submitting {
    const fn new() -> Submitting {
        Submitting { posted: VecDeque::new(), current: None }
    }

    /// The frame with number `built` is drawn from here on (0: nobody built it).
    fn post(&mut self, built: u64) {
        self.posted.push_back(if built != 0 { (built, true) } else { (number(), false) });
        while self.posted.len() > POSTED {
            self.posted.pop_front();
        }
    }

    fn begin(&mut self) -> u64 {
        let next = self.posted.pop_front().unwrap_or_else(|| (number(), false));
        self.current = Some(next);
        next.0
    }

    /// The number of the present that comes, and whether its frame has begun before.
    fn next(&mut self) -> (u64, bool) {
        let begun = self.current.is_some();
        (self.current.get_or_insert_with(|| (number(), false)).0, begun)
    }

    fn present(&mut self) -> (u64, bool) {
        self.current.take().unwrap_or_else(|| (number(), false))
    }
}

static SUBMITTING: Mutex<Submitting> = Mutex::new(Submitting::new());

fn submitting() -> MutexGuard<'static, Submitting> {
    SUBMITTING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Since the last line: sleeps, their microseconds, the longest; presents with a tick's number, and with one of their own; calls refused.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// How long frames take from the moment a tick may read the pads until they are given to the window. (What a generator holds a picture back for on its
/// way to the screen comes on top.)
struct Trips {
    begun: VecDeque<(u64, Instant)>,
    /// Since the last line: frames, their milliseconds, the longest.
    figures: (u32, f64, f64),
}

impl Trips {
    const fn new() -> Trips {
        Trips { begun: VecDeque::new(), figures: (0, 0.0, 0.0) }
    }

    fn begins(&mut self, frame: u64, at: Instant) {
        self.begun.push_back((frame, at));
        while self.begun.len() > 2 * POSTED {
            self.begun.pop_front();
        }
    }

    /// `frame` is given to the window. Those of before that never were are forgotten.
    fn ends(&mut self, frame: u64, at: Instant) {
        while self.begun.front().is_some_and(|(n, _)| *n < frame) {
            self.begun.pop_front();
        }
        if let Some((_, began)) = self.begun.pop_front_if(|(n, _)| *n == frame) {
            let ms = at.saturating_duration_since(began).as_secs_f64() * 1000.0;
            self.figures = (self.figures.0 + 1, self.figures.1 + ms, self.figures.2.max(ms));
        }
    }
}

static TRIPS: Mutex<Trips> = Mutex::new(Trips::new());

fn trips() -> MutexGuard<'static, Trips> {
    TRIPS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long a tick was held back lately, in microseconds: each new one counts for a sixteenth.
static LATELY: AtomicU64 = AtomicU64::new(0);

fn lately(before: u64, slept: u64) -> u64 {
    (before * 15 + slept) / 16
}

/// So many milliseconds each frame waits lately before it begins, while the mode is on. That is where the processor waits for the card then: a
/// frame that has begun finds the card free. (With a limit of frames a second it waits for that too.)
pub(crate) fn holds() -> Option<f32> {
    ACTIVE.load(Relaxed).then(|| LATELY.load(Relaxed) as f32 / 1000.0)
}

fn mark(way: &Way, frame: u64, kind: Kind) {
    let answer = match way {
        Way::Streamline => streamline::mark(frame, kind as u32),
        Way::Intel(latency) => latency.mark(frame, kind as u32),
        Way::Nobody => 0,
        Way::Driver(api) => {
            let mut marker = Marker { version: version::<Marker>(), frame, kind: kind as u32, rest: [0; 8] };
            // SAFETY: the renderer's device, and a structure of the version it names.
            unsafe { (api.marker)(api.device as *mut c_void, &mut marker) }
        }
    };
    COUNTS[5].fetch_add((answer != 0).into(), Relaxed);
}

fn tick_begins() {
    let Some(way) = api() else { return };
    let began = Instant::now();
    let (answer, frame) = match &way {
        Way::Intel(latency) => {
            let frame = number();
            (latency.sleep(frame), frame)
        }
        Way::Nobody => (0, number()),
        // (Its sleep is told which frame it is for.)
        Way::Streamline => {
            let frame = number();
            (streamline::reflex_sleep(frame), frame)
        }
        Way::Driver(_) if ours() => {
            let frame = number();
            lead::waits(frame);
            (0, frame)
        }
        // SAFETY: the renderer's device.
        Way::Driver(api) => (unsafe { (api.sleep)(api.device as *mut c_void) }, number()),
    };
    let slept = began.elapsed().as_micros() as u64;
    COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add(slept, Relaxed);
    COUNTS[2].fetch_max(slept, Relaxed);
    LATELY.store(lately(LATELY.load(Relaxed), slept), Relaxed);
    COUNTS[5].fetch_add((answer != 0).into(), Relaxed);
    TICK.store(frame, Relaxed);
    if *MEASURES {
        trips().begins(frame, Instant::now());
    }
    lead::begins(frame);
    mark(&way, frame, Kind::SimulationStart);
}

fn tick_ends() {
    let frame = TICK.swap(0, Relaxed);
    if let Some(api) = api().filter(|_| frame != 0) {
        mark(&api, frame, Kind::SimulationEnd);
    }
}

/// Intel's library wants every part of each frame, also of one that no tick made.
fn untold(way: &Way, frame: u64) {
    if let Way::Intel(latency) = way {
        latency.sleep(frame);
        mark(way, frame, Kind::SimulationStart);
        mark(way, frame, Kind::SimulationEnd);
    }
}

/// The frame heaps turn: the tick has built its frame. (Outside of a tick, and at its second turn, nothing.)
pub(super) fn frame_built() {
    let frame = TICK.load(Relaxed);
    if frame != 0 && TURNED.swap(frame, Relaxed) != frame {
        lead::built(frame);
        BUILT.store(frame, Relaxed);
    }
}

/// The thread that feeds the card begins a frame.
pub(super) fn submit_begin() {
    let Some(api) = api() else { return };
    let (frame, ticked) = {
        let mut s = submitting();
        (s.begin(), s.current.is_some_and(|(_, ticked)| ticked))
    };
    FRAME.store(frame, Relaxed);
    if !ticked {
        untold(&api, frame);
    }
    mark(&api, frame, Kind::SubmitStart);
}

/// The number the next present will have, for who is told of its frame before it (0: nobody is told of any).
pub(crate) fn next_present() -> u64 {
    let Some(way) = api() else { return 0 };
    let (frame, begun) = submitting().next();
    if !begun {
        untold(&way, frame);
        mark(&way, frame, Kind::SubmitStart);
    }
    frame
}

/// Right before the window's present: the frame's number for [`present_end`] (0: the mode is off).
pub(super) fn present_begin() -> u64 {
    let Some(api) = api() else { return 0 };
    let (frame, ticked) = submitting().present();
    FRAME.store(frame, Relaxed);
    COUNTS[if ticked { 3 } else { 4 }].fetch_add(1, Relaxed);
    if *MEASURES && ticked {
        trips().ends(frame, Instant::now());
    }
    mark(&api, frame, Kind::SubmitEnd);
    mark(&api, frame, Kind::PresentStart);
    frame
}

pub(super) fn present_end(frame: u64) {
    if let Some(api) = api().filter(|_| frame != 0) {
        mark(&api, frame, Kind::PresentEnd);
    }
}

/// What was counted since the last line; none while the mode is off.
pub(super) fn line() -> Option<String> {
    let [sleeps, slept, longest, ticked, own, refused] = COUNTS.each_ref().map(|c| c.swap(0, Relaxed));
    counts().then(|| {
        let who = if RESTS.load(Relaxed) { "XeLL" } else if ACTIVE.load(Relaxed) { "Reflex" } else { "no low latency" };
        let (frames, ms, most) = std::mem::take(&mut trips().figures);
        let trip = if *MEASURES { format!("; from the pads to the present {:.1} ms each over {frames} frames, the longest {most:.1} ms", ms / f64::from(frames.max(1))) } else { String::new() };
        let each = slept as f64 / 1000.0 / sleeps.max(1) as f64;
        format!(
            "{who}: {sleeps} sleeps before a tick, {each:.1} ms each, the longest {:.1} ms; {ticked} presents with a tick's number, {own} with one of their own; {refused} calls refused{trip}",
            longest as f64 / 1000.0
        )
    })
}

// ---- What the engine calls ----------------------------------------------------------------------------------------------------------------

static TICKING: AtomicUsize = AtomicUsize::new(0);
static POSTING: AtomicUsize = AtomicUsize::new(0);

/// In place of the engine's tick of the game in play, which reads the pads, moves the world and builds the frame.
extern "system" fn ticking(state: usize) -> usize {
    // SAFETY: what the detour left there: the engine's function, with this signature.
    let original: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(TICKING.load(Acquire)) };
    tick_begins();
    let done = super::tick::timed(|| original(state));
    tick_ends();
    done
}

/// In place of the engine's function by which the thread that draws begins a frame. `token`: 0 for a new one; one that is shown again has its own, and no
/// beginning on the thread that feeds the card. (The upscaler asks for its resets here: a function's place can be taken once.)
extern "system" fn posting(token: u64) -> u64 {
    // SAFETY: as above.
    let original: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(POSTING.load(Acquire)) };
    super::upscaler::frame_begins();
    let built = BUILT.swap(0, Relaxed);
    if token == 0 && counts() {
        lead::drawn(built);
        submitting().post(built);
    }
    original(token)
}

/// Without the first there is no sleep, without the second frames have numbers of their own: the game runs either way.
///
/// # Safety
/// `base` is where the program of `hooks` is mapped; nothing of it runs yet.
pub unsafe fn install(base: usize, hooks: &'static Hooks) {
    for (f, ours, original, what) in [
        (&hooks.ingame_tick, ticking as *const () as usize, &TICKING, "the tick of the game"),
        (&hooks.post_frame_token, posting as *const () as usize, &POSTING, "the beginning of a frame that is drawn"),
    ] {
        let Some(f) = f else {
            tracing::warn!("Reflex: {what} is not in the table for this build");
            continue;
        };
        // SAFETY: by contract; the bytes are compared.
        if let Err(e) = unsafe { suspect_loader::detour(base + f.rva, f.entry, f.rip_relative, ours, original) } {
            tracing::warn!("Reflex: {what} at +{:#x}: {e}", f.rva);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_has_three_values_and_is_on_by_itself() {
        assert_eq!([None, Some(0.0), Some(1.0), Some(2.0)].map(mode), [ON, OFF, ON, BOOST]);
    }

    #[test]
    fn generated_pictures_of_streamlines_need_the_mode_and_leave_boost() {
        assert_eq!([OFF, ON, BOOST].map(|m| meant(m, true)), [ON, ON, BOOST]);
        assert_eq!([OFF, ON, BOOST].map(|m| meant(m, false)), [OFF, ON, BOOST]);
    }

    #[test]
    fn the_wait_is_ours_while_we_make_pictures_and_the_mode_is_on() {
        assert_eq!([OFF, ON, BOOST].map(|m| waited(m, false)), [OFF, ON, BOOST]);
        assert_eq!([OFF, ON, BOOST].map(|m| waited(m, true)), [OFF, ON | OURS, BOOST | OURS]);
    }

    #[test]
    fn structures_say_their_size_and_lie_as_the_driver_has_them() {
        assert_eq!((version::<SleepMode>(), version::<Marker>()), (0x1_002c, 0x1_0058));
        assert_eq!((std::mem::offset_of!(SleepMode, least_us), std::mem::offset_of!(SleepMode, markers)), (8, 12));
        assert_eq!((std::mem::offset_of!(Marker, frame), std::mem::offset_of!(Marker, kind)), (8, 16));
    }

    #[test]
    fn a_ticks_number_arrives_at_its_present() {
        let mut s = Submitting::new();
        // Two frames on their way: the older one is first.
        s.post(1001);
        s.post(1002);
        assert_eq!((s.begin(), s.present()), (1001, (1001, true)));
        assert_eq!((s.begin(), s.present()), (1002, (1002, true)));
        // Nobody built it, or it never began: a number of its own, each time another.
        s.post(0);
        let own = s.begin();
        assert_eq!(s.present(), (own, false));
        assert!(s.present().0 > own);
        // Who asks for the number before the present gets the one the present has.
        let (next, begun) = s.next();
        assert_eq!((begun, s.next(), s.present()), (false, (next, true), (next, false)));
        // Items that never came are dropped, the oldest first.
        (1..=6).for_each(|n| s.post(2000 + n));
        assert_eq!((s.posted.len(), s.begin()), (POSTED, 2003));
    }

    #[test]
    fn a_frame_is_followed_from_the_pads_to_its_present() {
        let (mut t, began) = (Trips::new(), Instant::now());
        let at = |ms| began + std::time::Duration::from_millis(ms);
        t.begins(7, at(0));
        t.begins(8, at(10));
        t.begins(9, at(20));
        t.ends(7, at(50));
        // The eighth is never shown, the ninth is; one nobody saw begin counts for nothing.
        t.ends(9, at(90));
        t.ends(11, at(95));
        assert_eq!((t.figures, t.begun.len()), ((2, 120.0, 70.0), 0));
        (0..100).for_each(|n| t.begins(n, at(0)));
        assert_eq!(t.begun.len(), 2 * POSTED);
    }

    #[test]
    fn how_long_a_tick_waits_is_known_after_a_while() {
        let after = |frames: usize| (0..frames).fold(0, |before, _| lately(before, 37_000));
        assert!((2_000..3_000).contains(&after(1)) && after(100) > 35_000 && after(1000) <= 37_000);
    }

    #[test]
    fn heaps_that_turn_outside_of_a_tick_build_nothing() {
        frame_built();
        assert_eq!(BUILT.load(Relaxed), 0);
        TICK.store(7, Relaxed);
        frame_built();
        assert_eq!(BUILT.swap(0, Relaxed), 7);
        frame_built();
        assert_eq!(BUILT.load(Relaxed), 0, "its second turn");
        TICK.store(0, Relaxed);
        assert_eq!(frame(), 0, "the mode is off");
    }
}
