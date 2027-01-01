//! The card's side of the files' textures (`docs/PC_RENDER.md`, "The files' textures"): memory for them, the textures ([`Tex`]), room in which the
//! processor lays their rows out ([`Card::lay`]), and the queue that copies those ([`Worker`]).
//!
//! Nobody writes to such a texture once it can be seen. So it lies in the layout COMMON for good: the copying queue writes it there and every
//! program reads it there, without a barrier. Its memory is a stretch of a heap, in steps of 4 KiB for small textures and of 64 KiB for all
//! others. A stretch is looked for from the first heap on, so that the last ones run empty and can go. When much of the heaps is free and none is
//! empty, the textures of the emptiest move into the others ([`Card::choose`]): a texture is the same one wherever it lies ([`Tex`], [`Made`]).

use std::collections::{BTreeMap, VecDeque};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak, OnceLock};
use std::time::{Duration, Instant};

use suspect_formats::texture::Layout;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory4};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::core::Interface;

use super::decode::{self, family, members, pc_format, typeless};
use super::files_tiles::{self as tiles, Key, Read, Rows};
use super::limit;
use super::slow::{self, On};
use super::space::buffer_desc;
use crate::d3d::err;

/// Steps in which memory is dealt out: to textures whose finest level is small, and to all others.
const STEP: [u64; 2] = [4 << 10, 64 << 10];
/// Bytes of a heap for either. (A larger texture gets one of its own size.)
const HEAP: [u64; 2] = [4 << 20, 32 << 20];
/// A heap with nothing in it stays so long.
const KEPT: Duration = Duration::from_secs(5);
/// Textures that move at a time, and their bytes; the same when the card is short of memory. (The next go as soon as the card is through with those.
/// What the engine stands still for waits behind them: 256 with 48 MiB at a time were ten milliseconds of it.)
const MOVES: [(usize, u64); 2] = [(48, 8 << 20), (96, 16 << 20)];
/// A heap that is not empty after so long is used again, and left alone for a while.
const STUBBORN: Duration = Duration::from_secs(3);
const REST: Duration = Duration::from_secs(20);
/// So many of the emptiest heaps are looked at for one that can become empty.
const TRIES: usize = 4;
/// Windows moved so much out of the card, and there is so much room for so long: the textures are laid into new heaps ([`Card::fetch_back`]). What that
/// came to is looked at so long after it.
const OUTSIDE: u64 = 192 << 20;
const ROOM: u64 = 384 << 20;
const STEADY: Duration = Duration::from_secs(10);
/// The card is short of memory when Windows lets us have less than so much more.
const SHORT: u64 = 768 << 20;
/// Textures beside the card come back when there is room for them and so much more.
const COMFORT: i64 = 512 << 20;
/// Rows are laid out in buffers of so many bytes, of which there are so many while the card is busy with some.
const CHUNK: u64 = 16 << 20;
const CHUNKS: usize = 16;
/// Buffers for rows that nobody has used for a while go, but for these.
const CHUNKS_KEPT: usize = 2;
/// Bytes of rows the card gets in one go, and textures.
const AT_ONCE: u64 = 16 << 20;
const MANY: usize = 256;
/// So many lists are on their way at most; what comes meanwhile goes into the next one together. (Some drivers are through with no more than about 200
/// lists a second, however little is in them: with one for each texture thousands wait there, and textures come many seconds late.)
const FLYING: usize = 3;
/// Where the card wants a level's rows to begin.
const PLACEMENT: u64 = D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT as u64;
const PITCH: u32 = D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;
/// How long the worker sleeps when there is nothing to do, and how often it tidies up.
const NAP: Duration = Duration::from_millis(100);
const TIDY: Duration = Duration::from_millis(250);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Free stretches this long count as room for textures to come ([`Card::room_in_heaps`]): one of 1024x1024 texels goes into the second, a small one into
/// the first. Shorter ones stay empty for want of a texture that fits.
const USABLE: [u64; 2] = [64 << 10, 3 << 19];

/// What nobody has of a heap, in stretches that do not touch.
#[derive(Clone, Default)]
struct Stretches {
    free: BTreeMap<u64, u64>,
    longest: u64,
}

impl Stretches {
    fn of(bytes: u64) -> Stretches {
        Stretches { free: BTreeMap::from([(0, bytes)]), longest: bytes }
    }

    /// The shortest one that is long enough, or its beginning.
    fn take(&mut self, bytes: u64) -> Option<u64> {
        if self.longest < bytes {
            return None;
        }
        let (&at, &len) = self.free.iter().filter(|(_, len)| **len >= bytes).min_by_key(|(at, len)| (**len, **at))?;
        self.free.remove(&at);
        if len > bytes {
            self.free.insert(at + bytes, len - bytes);
        }
        if len == self.longest {
            self.longest = self.free.values().copied().max().unwrap_or(0);
        }
        Some(at)
    }

    /// The bytes in stretches of `least` or more.
    fn in_long_ones(&self, least: u64) -> u64 {
        self.free.values().filter(|len| **len >= least).sum()
    }

    fn give(&mut self, at: u64, bytes: u64) {
        let (mut at, mut len) = (at, bytes);
        if let Some((&before, &its)) = self.free.range(..at).next_back()
            && before + its == at
        {
            self.free.remove(&before);
            (at, len) = (before, its + len);
        }
        if let Some(its) = self.free.remove(&(at + len)) {
            len += its;
        }
        self.free.insert(at, len);
        self.longest = self.longest.max(len);
    }
}

/// Whether a heap of `heap` bytes is to become empty for want of room: one on the card (`Some(false)`), or one beside it, for there is room again
/// (`Some(true)`). `left`: see [`Card::left`].
fn turns(wanted: bool, left: i64, heap: u64) -> Option<bool> {
    if left == i64::MAX {
        None
    } else if left >= COMFORT + heap as i64 {
        Some(true)
    } else {
        (wanted && left < 0).then_some(false)
    }
}

/// Whether the card has room for textures to begin to move back into it, and for those that do to go on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ForBack {
    begin: bool,
    go_on: bool,
}

impl ForBack {
    /// `beside`: a new heap lies beside the card once that is near its limit ([`limit::left`]), and a texture that moves there has gained nothing.
    fn of(used: u64, room: u64, beside: bool, stops: bool) -> ForBack {
        let on_card = !stops || !beside || limit::left([used, room]) >= HEAP[1] as i64;
        ForBack { begin: used + ROOM <= room && on_card, go_on: !stops || used + HEAP[1] <= room && on_card }
    }
}

/// What comes after `now` in [`Card::fetch_back`], and how much is left outside as it is; nothing: it stays as it is. (origin: NOTICE.md)
fn back_step(now: Back, stayed: u64, outside: u64, has: ForBack) -> Option<(Back, u64)> {
    let wanted = outside >= stayed + OUTSIDE && has.begin;
    Some(match now {
        Back::No if wanted => (Back::Wanted(Instant::now()), stayed),
        Back::No => (Back::No, stayed.min(outside)),
        Back::Wanted(_) if !wanted => (Back::No, stayed),
        Back::Wanted(since) if since.elapsed() >= STEADY => (Back::Moving(Instant::now(), outside), stayed),
        // (What is outside still is no less wanted than before.)
        Back::Moving(..) if !has.go_on => (Back::No, stayed),
        Back::Over(at, _) if at.elapsed() >= STEADY => (Back::No, outside),
        _ => return None,
    })
}

struct Heap {
    heap: ID3D12Heap,
    bytes: u64,
    used: u64,
    stretches: Stretches,
    /// What lies in it, by where it begins, and its bytes.
    of: BTreeMap<u64, (Weak<Tex>, u64)>,
    /// Nobody has anything of it since then.
    empty: Option<Instant>,
    /// It is to become empty, since then: nothing new goes into it.
    closing: Option<Instant>,
    /// That came to nothing, then.
    rests: Option<Instant>,
    /// The others had no room for what is in it then. (That holds it back only from moving together with others, not from moving away.)
    no_room: Option<Instant>,
    /// It is ordinary memory, which the card reads over the bus ([`limit`]).
    beside: bool,
    born: Instant,
    /// Its memory is there when [`Card::resident`] has come so far.
    ready: u64,
}

/// How far the textures are with new heaps for those Windows moved out ([`Card::fetch_back`]).
#[derive(Clone, Copy, Default)]
enum Back {
    /// Nothing to do, or not since when there is.
    #[default]
    No,
    Wanted(Instant),
    /// Heaps from before are to become empty. So much was outside.
    Moving(Instant, u64),
    /// All did, then.
    Over(Instant, u64),
}

impl Heap {
    /// It is to become empty from now on: what is in it, the largest first (the small ones fit into what those leave).
    fn close(&mut self) -> Vec<Weak<Tex>> {
        self.closing = Some(Instant::now());
        let mut all: Vec<_> = self.of.values().collect();
        all.sort_by_key(|&&(_, bytes)| std::cmp::Reverse(bytes));
        all.into_iter().map(|(tex, _)| tex.clone()).collect()
    }

    /// It is not to become empty any more, and is left alone for a while.
    fn reopen(&mut self) {
        (self.closing, self.rests) = (None, Some(Instant::now()));
    }

    /// New textures may go into it, and it is on the card.
    fn open(&self) -> bool {
        self.closing.is_none() && !self.beside
    }

    /// Whether it goes, if nobody has anything of it. `spare`: one of this kind may still stay for what comes next. (On a full card a heap that became
    /// empty went at once, a quarter of a second later the next texture needed one again, and Windows had to put something away for that.)
    fn goes(&mut self, short: bool, spare: &mut bool) -> bool {
        let Some(empty) = self.empty else { return false };
        if empty.elapsed() >= KEPT {
            return true;
        }
        if !short {
            return self.closing.is_some();
        }
        if self.beside || !std::mem::take(spare) {
            return true;
        }
        self.closing = None;
        false
    }
}

/// Whether the other heaps have a stretch for each texture of heap `n`, dealt out as [`Card::take`] does. That much is free in all of them together says
/// little: a texture of 5 MiB does not go into holes of one. It went into a heap made for it then, which was the emptiest from there on, and the next to
/// become empty: in the log of a PC with 8 GB four heaps a second, for as long as it was played on.
fn finds_room(heaps: &[Option<Heap>], n: usize) -> bool {
    let Some(Some(from)) = heaps.get(n) else { return false };
    let mut all: Vec<u64> = from.of.values().map(|&(_, bytes)| bytes).collect();
    all.sort_unstable_by(|a, b| b.cmp(a));
    // (Into an empty one nothing goes to make another empty. What is free is only copied where something would go.)
    let mut others: Vec<(&Stretches, Option<Stretches>)> =
        heaps.iter().enumerate().filter(|&(o, _)| o != n).filter_map(|(_, h)| h.as_ref()).filter(|h| h.open() && h.used > 0).map(|h| (&h.stretches, None)).collect();
    all.into_iter().all(|bytes| {
        others.iter_mut().any(|(is, then)| {
            if then.as_ref().unwrap_or(is).longest < bytes {
                return false;
            }
            then.get_or_insert_with(|| is.clone()).take(bytes).is_some()
        })
    })
}

/// Why a texture gets another place than it has.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Moves {
    /// So that there are fewer heaps: only into those that are there.
    Together,
    /// Its heap is in the wrong memory: into a new one where it has to be.
    Away,
}

/// A stretch of a heap: of which kind and number, where, and how long.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    kind: usize,
    heap: usize,
    at: u64,
    bytes: u64,
    /// See [`Heap::ready`].
    ready: u64,
}

/// Where a texture lies. Its memory goes back when the last who holds this lets go: whoever shows the resource, or has it in a list, does.
pub(super) struct Made {
    card: Arc<Card>,
    pub(super) resource: ID3D12Resource,
    place: Place,
}

impl Drop for Made {
    fn drop(&mut self) {
        // (Letting go of many takes a while: the worker does, the resource first.)
        lock(&self.card.graves).push((self.resource.clone(), self.place));
    }
}

enum Stand {
    New,
    There(Arc<Made>),
    /// The card would not.
    Failed,
}

/// A texture of the files' on the card, with the levels from one on.
pub(super) struct Tex {
    me: Weak<Tex>,
    card: Arc<Card>,
    desc: D3D12_RESOURCE_DESC1,
    casts: Vec<DXGI_FORMAT>,
    /// Bytes of its finest level.
    finest: u64,
    /// The file's level that is its first one, the first of the file's that is filled, and how many it has.
    pub(super) base: u32,
    pub(super) held: u32,
    pub(super) levels: u32,
    made: Mutex<Stand>,
    /// What it is to hold was sent to where it lies.
    filled: AtomicBool,
    /// Handles that have shown it. (Some do not any more.)
    pub(super) by: Mutex<Vec<u64>>,
}

impl Tex {
    /// For the levels of `key` from `first` on. The card is asked for it when somebody needs it.
    pub(super) fn new(card: &Arc<Card>, key: &Key, layout: &Layout, first: u32) -> Arc<Tex> {
        let l = &layout.desc;
        let held = first.min(l.mips - 1);
        let top = |n: u32| (n >> held).max(1);
        // (Some cards want whole blocks in the first level.)
        let broken = l.block > 1 && (!top(l.width).is_multiple_of(l.block) || !top(l.height).is_multiple_of(l.block));
        let base = if broken && !card.broken_blocks { 0 } else { held };
        let format = pc_format(key[8]);
        let casts = if typeless(format) { Vec::new() } else { members(format).filter(|&m| m != format).map(|m| DXGI_FORMAT(m as i32)).collect() };
        let depth = if tiles::volume(layout) { (l.depth >> base).max(1) } else { l.depth.max(1) };
        let desc = D3D12_RESOURCE_DESC1 {
            Dimension: D3D12_RESOURCE_DIMENSION(key[0] as i32),
            Width: u64::from((l.width >> base).max(1)),
            Height: (l.height >> base).max(1),
            DepthOrArraySize: depth as u16,
            MipLevels: (l.mips - base) as u16,
            Format: DXGI_FORMAT(format as i32),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            ..Default::default()
        };
        let finest = Rows::of(layout, base, 1).bytes();
        Arc::new_cyclic(|me| Tex {
            me: me.clone(),
            card: card.clone(),
            desc,
            casts,
            finest,
            base,
            held,
            levels: l.mips - base,
            made: Mutex::new(Stand::New),
            filled: AtomicBool::new(false),
            by: Mutex::default(),
        })
    }

    /// The number of its format.
    pub(super) fn format(&self) -> i32 {
        self.desc.Format.0
    }

    /// Where it lies now; it is made if it was not. `None`: the card would not.
    pub(super) fn there(&self) -> Option<Arc<Made>> {
        let mut made = lock(&self.made);
        if let Stand::New = *made {
            *made = self.make(None).map_or(Stand::Failed, Stand::There);
        }
        if let Stand::There(m) = &*made { Some(m.clone()) } else { None }
    }

    /// Bytes of its memory (0 while it has none).
    pub(super) fn bytes(&self) -> u64 {
        if let Stand::There(m) = &*lock(&self.made) { m.place.bytes } else { 0 }
    }

    /// `moves`: it lies somewhere already. (Where it only moves together with others there may be no room for it, which is no failure.)
    fn make(&self, moves: Option<Moves>) -> Option<Arc<Made>> {
        let began = Instant::now();
        let made = self.placed(moves).map_err(|why| self.card.failed(&format!("a texture of a file's: {why}"))).ok().flatten();
        let c = &self.card.counts;
        c.making.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Making, began.elapsed());
        if let Some(m) = &made {
            c.made.fetch_add(1, Relaxed);
            c.alive.fetch_add(1, Relaxed);
            c.alive_bytes.fetch_add(m.place.bytes, Relaxed);
        }
        made.map(Arc::new)
    }

    fn placed(&self, moves: Option<Moves>) -> Result<Option<Made>, String> {
        #[cfg(test)]
        if self.card.full.load(Relaxed) {
            return Err("the card is full".into());
        }
        let device = &self.card.device;
        let ask = |alignment: u64| {
            let desc = D3D12_RESOURCE_DESC1 { Alignment: alignment, ..self.desc };
            // SAFETY: a plain query.
            (unsafe { device.GetResourceAllocationInfo2(0, 1, &desc, None) }, desc)
        };
        let small = (self.finest <= STEP[1]).then(|| ask(STEP[0])).filter(|(i, _)| i.Alignment == STEP[0] && i.SizeInBytes < HEAP[0]);
        let kind = usize::from(small.is_none());
        let (info, desc) = small.unwrap_or_else(|| ask(0));
        if info.SizeInBytes == u64::MAX {
            return Err(format!("{:?}: no texture of a card's", self.desc));
        }
        let Some((heap, place)) = self.card.take(kind, info.SizeInBytes, &self.me, moves)? else { return Ok(None) };
        // SAFETY: a stretch of a heap of ours that nobody else has; the description and the list live for the call.
        match unsafe { super::older::placed(device, &heap, place.at, &desc, &self.casts) } {
            Ok(Some(resource)) => Ok(Some(Made { card: self.card.clone(), resource, place })),
            created => {
                self.card.give(place);
                Err(format!("{:?}: {:?}", self.desc, created.err()))
            }
        }
    }

    /// The number the card has for a level (the file's) of a slice.
    fn part(&self, level: u32, slice: u32) -> Option<u32> {
        let own = level.checked_sub(self.base).filter(|&l| l < self.levels)?;
        let slices = if self.desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(self.desc.DepthOrArraySize) };
        (slice < slices).then_some(own + slice * self.levels)
    }

    /// A view's words (`None`: of all there is) with the levels as this texture has them. `None`: the card has no such view of it.
    pub(super) fn view(&self, words: Option<&[u32; 10]>) -> Option<[u32; 10]> {
        let (dimension, depth) = (self.desc.Dimension, u32::from(self.desc.DepthOrArraySize));
        let volume = dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        let own = self.desc.Format.0 as u32;
        let mut w = words.copied().unwrap_or_else(|| {
            let mut w = [0u32; 10];
            (w[2], w[5]) = (D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, u32::MAX);
            w[1] = match dimension {
                D3D12_RESOURCE_DIMENSION_TEXTURE1D => 2,
                D3D12_RESOURCE_DIMENSION_TEXTURE3D => 8,
                _ => 4,
            };
            if depth > 1 && !volume {
                (w[1], w[7]) = (w[1] + 1, depth);
            }
            w
        });
        // (A view with other dimensions than the texture's takes the card down.)
        let clamp = match (dimension, w[1]) {
            (D3D12_RESOURCE_DIMENSION_TEXTURE1D, 2) | (D3D12_RESOURCE_DIMENSION_TEXTURE3D, 8) => 6,
            (D3D12_RESOURCE_DIMENSION_TEXTURE1D, 3) => 8,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 4) => 7,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 5) => 9,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 9) if depth >= 6 => 6,
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, 10) if depth >= 6 => 8,
            _ => return None,
        };
        let asked = match pc_format(w[0]) {
            0 => own,
            f => f,
        };
        w[0] = (!typeless(asked) && family(asked) == family(own)).then_some(asked)?;
        if !self.casts.is_empty() {
            super::older::alpha_alone(&mut w, true);
        }
        let (first, count) = (w[4], w[5]);
        let begin = first.max(self.held).saturating_sub(self.base).min(self.levels - 1);
        if count != u32::MAX {
            w[5] = first.saturating_add(count).saturating_sub(self.base).saturating_sub(begin).clamp(1, self.levels - begin);
        }
        w[4] = begin;
        w[clamp] = (f32::from_bits(w[clamp]) - self.base as f32).max(0.0).to_bits();
        decode::part(&w, false, self.levels, depth, volume)?;
        Some(w)
    }
}

/// A buffer rows are laid out in: ordinary memory the card can read.
struct Chunk {
    resource: ID3D12Resource,
    cpu: usize,
    bytes: u64,
}

#[derive(Default)]
struct Room {
    /// (Whoever has rows in one holds it: one only this list holds is free.)
    all: Vec<Arc<Chunk>>,
    /// The one rows are laid out in just now, and how much of it is taken.
    now: Option<(Arc<Chunk>, u64)>,
    used: Option<Instant>,
}

/// Rows for some levels and slices of a texture, kept until the card has copied them.
pub(super) struct Upload {
    chunk: Arc<Chunk>,
    parts: Vec<(u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)>,
    bytes: u64,
}

/// A texture to be filled, for a handle that shows it when it is.
pub(super) struct Job {
    pub(super) handle: u64,
    pub(super) into: Arc<Tex>,
    pub(super) uploads: Vec<Upload>,
    /// Levels it has in common with an older one: that, and the parts (its, ours).
    pub(super) kept: Option<(Arc<Tex>, Vec<(u32, u32)>)>,
    /// When its first bytes were there.
    pub(super) since: Instant,
}

/// Textures that are to be filled: those somebody stands still for ([`Card::first`]), and the rest, behind them.
#[derive(Default)]
struct Jobs {
    first: VecDeque<Job>,
    rest: VecDeque<Job>,
}

impl Jobs {
    fn none(&self) -> bool {
        self.first.is_empty() && self.rest.is_empty()
    }
}

struct Event(HANDLE);
// SAFETY: an event's handle, which any thread may use.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Event, String> {
        // SAFETY: a plain creation.
        unsafe { CreateEventW(None, false, false, None) }.map(Event).map_err(err("an event"))
    }
}

#[derive(Default)]
pub(super) struct Counts {
    made: AtomicU64,
    /// Microseconds.
    making: AtomicU64,
    failed: AtomicU32,
    alive: AtomicU64,
    alive_bytes: AtomicU64,
    lists: AtomicU64,
    uploaded: AtomicU64,
    parts: AtomicU64,
    parts_kept: AtomicU64,
    /// Times somebody had to wait for room to lay rows out in.
    waits: AtomicU64,
    read_back: AtomicU64,
    /// Textures that moved, their bytes, and heaps that were to become empty: did, did not.
    moved: AtomicU64,
    moved_bytes: AtomicU64,
    emptied: AtomicU64,
    stubborn: AtomicU64,
    /// Heaps that were not to become empty, because the others have no stretch for something in them.
    no_room: AtomicU64,
    /// Heaps made, and the microseconds that took: all, and the longest.
    heaps: AtomicU64,
    heaps_took: AtomicU64,
    heaps_most: AtomicU64,
}

/// See the module.
pub(super) struct Card {
    device: ID3D12Device10,
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    /// The fence's last value. (Held while a list is sent: the values go up in the lists' order.)
    sent: Mutex<u64>,
    /// Textures in blocks may begin with a level that ends within one.
    broken_blocks: bool,
    heaps: Mutex<[Vec<Option<Heap>>; 2]>,
    /// Somebody makes a heap of this kind, without holding `heaps`: who finds no room either waits for that one. (Written while `heaps` is held.)
    making: [AtomicBool; 2],
    heap_made: Condvar,
    /// How far Windows is with the memory of new heaps, and the last value it was asked for.
    resident: ID3D12Fence,
    asked: Mutex<u64>,
    graves: Mutex<Vec<(ID3D12Resource, Place)>>,
    /// Textures that are to lie elsewhere.
    moves: Mutex<VecDeque<(Weak<Tex>, Moves)>>,
    /// Windows lets us have little more than we have.
    short: AtomicBool,
    /// Wine/vkd3d-proton: keep empty texture heaps allocated for stretch reuse and skip heap compaction moves.
    keep_heaps: AtomicBool,
    /// How far the textures are with new heaps, and how much was left outside the card when that was done last ([`Card::fetch_back`]).
    back: Mutex<(Back, u64)>,
    /// What is left until textures go beside the card ([`limit::left`]), less what was made since that was looked at.
    left: AtomicI64,
    room: Mutex<Room>,
    jobs: Mutex<Jobs>,
    /// How many stand still for a texture just now.
    waited: AtomicU32,
    /// Set when there is something to do; set when the card has come so far.
    woken: [Event; 2],
    adapter: Option<IDXGIAdapter3>,
    failures: Mutex<Vec<String>>,
    /// The card is full: it makes no texture while this stands.
    #[cfg(test)]
    pub(super) full: AtomicBool,
    pub(super) counts: Counts,
}

/// Somebody makes a heap that others may find room in.
struct Making<'a>(&'a Card, usize);

impl Making<'_> {
    /// (While the heaps are held.)
    fn one(card: &Card, kind: usize) -> Making<'_> {
        card.making[kind].store(true, Relaxed);
        Making(card, kind)
    }
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        let heaps = lock(&self.0.heaps);
        self.0.making[self.1].store(false, Relaxed);
        drop(heaps);
        self.0.heap_made.notify_all();
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        let sent = *lock(&self.sent);
        if sent > 0 {
            // SAFETY: our fence; without an event the call returns when it has come so far.
            let _ = unsafe { self.fence.SetEventOnCompletion(sent, HANDLE::default()) };
        }
        let asked = *lock(&self.asked);
        if asked > 0 {
            // SAFETY: as above.
            let _ = unsafe { self.resident.SetEventOnCompletion(asked, HANDLE::default()) };
        }
    }
}

impl Card {
    pub(super) fn new(device: &ID3D12Device) -> Result<Arc<Card>, String> {
        // SAFETY: plain creations and queries.
        unsafe {
            let desc = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_COPY, ..Default::default() };
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&desc).map_err(err("the files' queue"))?;
            let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS8::default();
            let asked = device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS8, (&raw mut o).cast(), size_of_val(&o) as u32);
            let adapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|f| f.EnumAdapterByLuid(device.GetAdapterLuid())).ok();
            Ok(Arc::new(Card {
                queue,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("the files' fence"))?,
                sent: Mutex::new(0),
                broken_blocks: asked.is_ok() && o.UnalignedBlockTexturesSupported.as_bool(),
                heaps: Mutex::default(),
                making: Default::default(),
                heap_made: Condvar::new(),
                resident: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(err("the heaps' fence"))?,
                asked: Mutex::new(0),
                graves: Mutex::default(),
                moves: Mutex::default(),
                short: AtomicBool::new(false),
                keep_heaps: AtomicBool::new(crate::panels::on_wine()),
                back: Mutex::default(),
                left: AtomicI64::new(i64::MAX),
                room: Mutex::default(),
                jobs: Mutex::default(),
            waited: AtomicU32::new(0),
                woken: [Event::new()?, Event::new()?],
                adapter,
                failures: Mutex::default(),
                #[cfg(test)]
                full: AtomicBool::new(false),
                counts: Counts::default(),
                device: device.cast().map_err(err("the device is no ID3D12Device10"))?,
            }))
        }
    }

    /// Counts what the card would not do, and says the first few.
    fn failed(&self, why: &str) {
        self.counts.failed.fetch_add(1, Relaxed);
        let mut all = lock(&self.failures);
        if all.len() < 12 && !all.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a file's texture");
            all.push(why.to_owned());
        }
    }

    /// A stretch of a heap of this kind for a texture, and the heap. `moves`: it has another already. `None`: there is none for what only moves together
    /// with others.
    fn take(&self, kind: usize, bytes: u64, of: &Weak<Tex>, moves: Option<Moves>) -> Result<Option<(ID3D12Heap, Place)>, String> {
        let bytes = bytes.max(1).next_multiple_of(STEP[kind]);
        let size = HEAP[kind].max(bytes);
        // (While all textures move into new heaps none goes into one of before: it would only move again.)
        let since = self.moving();
        // (One of a texture's own size has no room for others.)
        let shared = size == HEAP[kind];
        let mut heaps = lock(&self.heaps);
        let full = loop {
            // (What is free on the card costs nothing more. What is beside it is for when no more is to be had there.)
            let full = since.is_none() && limit::beside() && self.left.load(Relaxed) < size as i64;
            for beside in [false, true].into_iter().take(1 + usize::from(full)) {
                for (n, h) in heaps[kind].iter_mut().enumerate() {
                    if let Some(h) = h
                        && h.beside == beside
                        && h.closing.is_none()
                        && (h.used > 0 || moves != Some(Moves::Together))
                        && since.is_none_or(|s| h.born >= s)
                        && let Some(at) = h.stretches.take(bytes)
                    {
                        h.empty = None;
                        h.used += bytes;
                        h.of.insert(at, (of.clone(), bytes));
                        return Ok(Some((h.heap.clone(), Place { kind, heap: n, at, bytes, ready: h.ready })));
                    }
                }
            }
            if moves == Some(Moves::Together) {
                return Ok(None);
            }
            if !shared || !self.making[kind].load(Relaxed) {
                break full;
            }
            heaps = self.heap_made.wait(heaps).unwrap_or_else(PoisonError::into_inner);
        };
        // (Nobody waits for Windows with the heaps in his hands: the others may find room in those there are.)
        let making = shared.then(|| Making::one(self, kind));
        drop(heaps);
        let (heap, beside, ready, born) = self.new_heap(size, full)?;
        let mut stretches = Stretches::of(size);
        let at = stretches.take(bytes).ok_or("a heap too short")?;
        let of = BTreeMap::from([(at, (of.clone(), bytes))]);
        let new = Some(Heap { heap: heap.clone(), bytes: size, used: bytes, stretches, of, empty: None, closing: None, rests: None, no_room: None, beside, born, ready });
        let mut heaps = lock(&self.heaps);
        let n = match heaps[kind].iter().position(Option::is_none) {
            Some(n) => {
                heaps[kind][n] = new;
                n
            }
            None => {
                heaps[kind].push(new);
                heaps[kind].len() - 1
            }
        };
        drop(heaps);
        drop(making);
        Ok(Some((heap, Place { kind, heap: n, at, bytes, ready })))
    }

    /// A new heap: whether it is beside the card, the value of [`Card::resident`] when its memory is there, and when it was begun.
    fn new_heap(&self, size: u64, full: bool) -> Result<(ID3D12Heap, bool, u64, Instant), String> {
        let born = Instant::now();
        let make = |properties: D3D12_HEAP_PROPERTIES, more: D3D12_HEAP_FLAGS| {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: size,
                Properties: properties,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED | more,
                ..Default::default()
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain creation.
            unsafe { self.device.CreateHeap(&desc, &mut heap) }.map(|()| heap)
        };
        let ordinary = (full && limit::ordinary_has(size)).then(|| make(limit::ordinary(), D3D12_HEAP_FLAG_NONE).inspect_err(|e| self.failed(&format!("no heap beside the card: {e}"))).ok().flatten()).flatten();
        let beside = ordinary.is_some();
        let (heap, ready) = match ordinary {
            Some(heap) => (heap, 0),
            None => {
                let cards = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
                // (On a full card Windows puts something away for it first, up to 90 ms. Only the lists that write into it wait for that. Where that
                // cannot be, it is made as any other.)
                let later = || {
                    let heap = make(cards, D3D12_HEAP_FLAG_CREATE_NOT_RESIDENT).ok().flatten()?;
                    self.comes(&heap).map(|ready| (heap, ready))
                };
                let made = if self.keep_heaps.load(Relaxed) { None } else { later() };
                let made = match made {
                    Some(made) => made,
                    None => (make(cards, D3D12_HEAP_FLAG_NONE).map_err(err("a heap for textures"))?.ok_or("no heap for textures")?, 0),
                };
                self.left.fetch_sub(size as i64, Relaxed);
                made
            }
        };
        let took = born.elapsed().as_micros() as u64;
        self.counts.heaps.fetch_add(1, Relaxed);
        self.counts.heaps_took.fetch_add(took, Relaxed);
        self.counts.heaps_most.fetch_max(took, Relaxed);
        Ok((heap, beside, ready, born))
    }

    /// Windows is to find memory for a heap that has none yet: the value of [`Card::resident`] when it has. `None`: it will not.
    fn comes(&self, heap: &ID3D12Heap) -> Option<u64> {
        let its = [Some(heap.cast::<ID3D12Pageable>().ok()?)];
        // (The values are signalled in the order they were asked for.)
        let mut asked = lock(&self.asked);
        // SAFETY: a live heap and our fence.
        unsafe { self.device.EnqueueMakeResident(D3D12_RESIDENCY_FLAG_NONE, &its, &self.resident, *asked + 1) }.ok()?;
        *asked += 1;
        Some(*asked)
    }

    /// How far Windows is with the heaps' memory. (A card that is gone says it is through with everything.)
    fn came(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.resident.GetCompletedValue() }
    }

    fn give(&self, p: Place) {
        let mut heaps = lock(&self.heaps);
        if let Some(Some(h)) = heaps[p.kind].get_mut(p.heap) {
            h.stretches.give(p.at, p.bytes);
            h.of.remove(&p.at);
            h.used -= p.bytes;
            if h.used == 0 {
                h.empty = Some(Instant::now());
            }
        }
    }

    /// Whether the heap a texture lies in is still to become empty.
    fn closes(&self, p: Place) -> bool {
        lock(&self.heaps)[p.kind].get(p.heap).and_then(Option::as_ref).is_some_and(|h| h.closing.is_some())
    }

    /// Something in it finds no other place (others were faster): its heap goes on as before.
    fn stays(&self, p: Place) {
        if let Some(Some(h)) = lock(&self.heaps)[p.kind].get_mut(p.heap)
            && h.closing.is_some()
        {
            h.reopen();
            self.counts.stubborn.fetch_add(1, Relaxed);
        }
    }

    /// Chooses the emptiest heap of either kind to become empty, if much of the heaps is free and the others have room for what is in it. Then all of
    /// its textures are to move.
    fn choose(&self) {
        if self.keep_heaps.load(Relaxed) {
            return;
        }
        let short = self.short.load(Relaxed);
        let since = self.moving();
        let (mut moves, mut busy) = (Vec::new(), false);
        for (kind, heaps) in lock(&self.heaps).iter_mut().enumerate() {
            let (mut all, mut free, mut closing) = (0, 0, 0);
            for h in heaps.iter_mut().flatten() {
                if h.closing.is_some_and(|c| c.elapsed() >= STUBBORN) {
                    h.reopen();
                    self.counts.stubborn.fetch_add(1, Relaxed);
                }
                closing += usize::from(h.closing.is_some());
                if !h.beside && h.used > 0 {
                    all += h.bytes;
                    free += h.bytes - h.used;
                }
            }
            let rested = |h: &Heap| h.closing.is_none() && h.used > 0 && h.rests.is_none_or(|r| r.elapsed() >= REST);
            if let Some(since) = since {
                if closing == 0
                    && let Some(h) = heaps.iter_mut().flatten().filter(|h| !h.beside && h.born < since && rested(h)).min_by_key(|h| h.born)
                {
                    closing = 1;
                    moves.extend(h.close().into_iter().map(|t| (t, Moves::Away)));
                }
                busy |= closing > 0;
                continue;
            }
            if closing == 0
                && let Some(from) = turns(limit::beside(), self.left.load(Relaxed), HEAP[kind])
                && (from || limit::ordinary_has(HEAP[kind]))
                && let Some(h) = heaps.iter_mut().flatten().filter(|h| h.beside == from && rested(h) && h.bytes == HEAP[kind]).min_by_key(|h| h.used)
            {
                moves.extend(h.close().into_iter().map(|t| (t, Moves::Away)));
                continue;
            }
            if closing >= if short { 3 } else { 1 } || free < (2 * HEAP[kind]).max(all / if short { 16 } else { 8 }) {
                continue;
            }
            // (Some is lost where the others have it in short stretches.)
            let fits = |h: &Heap| h.used <= h.bytes / 4 * 3 && h.used + h.used / 4 <= free - (h.bytes - h.used);
            // (`rested` first: what is free does not count an empty heap, which `fits` would take from it.)
            let may = |h: &&Heap| !h.beside && rested(h) && fits(h) && h.no_room.is_none_or(|r| r.elapsed() >= REST);
            let mut may: Vec<_> = heaps.iter().enumerate().filter_map(|(n, h)| h.as_ref().filter(may).map(|h| (h.used, n))).collect();
            may.sort_unstable();
            for (_, n) in may.into_iter().take(TRIES) {
                let room = finds_room(heaps, n);
                let Some(h) = &mut heaps[n] else { continue };
                if room {
                    moves.extend(h.close().into_iter().map(|t| (t, Moves::Together)));
                    break;
                }
                // (Not looked at again and again: what is free elsewhere does not change that fast.)
                h.no_room = Some(Instant::now());
                self.counts.no_room.fetch_add(1, Relaxed);
            }
        }
        lock(&self.moves).extend(moves);
        if since.is_some() && !busy {
            let mut back = lock(&self.back);
            if let (Back::Moving(_, outside), _) = *back {
                back.0 = Back::Over(Instant::now(), outside);
            }
        }
    }

    /// Since when the textures move out of all heaps there were, if they do.
    fn moving(&self) -> Option<Instant> {
        if let (Back::Moving(since, _), _) = *lock(&self.back) { Some(since) } else { None }
    }

    /// Windows has `outside` bytes of what counts as the card's in ordinary memory ([`super::strayed`]), and we have `used` of the `room` there is. It
    /// does not say which. So when there is room again all textures of the files, which go first, move into new heaps, a few at a time: new memory is the
    /// card's. What stays outside after that is something else, or does not fit: only when more comes to it is it tried again. When the room runs out
    /// meanwhile they stop, and begin again once there is some for as long as the first time. (Only where it is asked for:
    /// [`super::strayed::comes_back`]. `SUSPECT_NATIVE_FETCH_BACK=whole`: they never stop.)
    pub(super) fn fetch_back(&self, outside: u64, used: u64, room: u64) {
        /// Whether they move at all, and whether they stop for want of room.
        static ASKED: OnceLock<(bool, bool)> = OnceLock::new();
        let (moves, stops) = *ASKED.get_or_init(|| match std::env::var("SUSPECT_NATIVE_FETCH_BACK").as_deref().map(str::trim) {
            Ok("0") => (false, false),
            Ok("whole") => (true, false),
            _ => (true, true),
        });
        if self.keep_heaps.load(Relaxed) || !moves {
            return;
        }
        let mut back = lock(&self.back);
        let (now, stayed) = *back;
        let has = ForBack::of(used, room, limit::beside(), stops);
        let Some(next) = back_step(now, stayed, outside, has) else { return };
        match (now, next.0) {
            (Back::Wanted(_), Back::Moving(..)) => {
                tracing::info!("PC renderer: Windows moved {} MiB of the card's memory out, and there is room again: the files' textures move into new memory", outside >> 20);
            }
            (Back::Moving(..), Back::No) => {
                tracing::info!("PC renderer: the files' textures stop moving into new memory: the card has {} of {} MiB in use", used >> 20, room >> 20);
            }
            (Back::Over(_, before), Back::No) => tracing::info!("PC renderer: of {} MiB outside the card {} are left", before >> 20, outside >> 20),
            _ => {}
        }
        *back = next;
    }

    /// Some of the textures that are to move.
    fn next_moves(&self) -> Vec<(Arc<Tex>, Moves)> {
        let (most, mut bytes) = MOVES[usize::from(self.short.load(Relaxed))];
        let mut moves = lock(&self.moves);
        let mut some = Vec::new();
        while some.len() < most
            && bytes > 0
            && let Some((t, why)) = moves.pop_front()
        {
            if let Some(t) = t.upgrade() {
                bytes = bytes.saturating_sub(t.bytes());
                some.push((t, why));
            }
        }
        some
    }

    /// Which card it is.
    pub(super) fn luid(&self) -> windows::Win32::Foundation::LUID {
        // SAFETY: a plain question.
        unsafe { self.device.GetAdapterLuid() }
    }

    /// Of what nobody has in the heaps on the card, the bytes the next textures can go into: the card counts them as used, but they take nothing more of
    /// it. Not in heaps that are to become empty, for those take nobody in. (origin: NOTICE.md)
    pub(super) fn room_in_heaps(&self) -> u64 {
        if self.moving().is_some() {
            return 0;
        }
        let open = |h: &&Heap| !h.beside && h.closing.is_none();
        lock(&self.heaps).iter().zip(USABLE).map(|(heaps, least)| heaps.iter().flatten().filter(open).map(|h| h.stretches.in_long_ones(least)).sum::<u64>()).sum()
    }

    /// Bytes of the heaps on the card, and how many of them nobody has.
    pub(super) fn memory(&self) -> (u64, u64) {
        self.memory_of(false)
    }

    /// The same of those beside it.
    pub(super) fn memory_beside(&self) -> (u64, u64) {
        self.memory_of(true)
    }

    fn memory_of(&self, beside: bool) -> (u64, u64) {
        let heaps = lock(&self.heaps);
        heaps.iter().flatten().flatten().filter(|h| h.beside == beside).fold((0, 0), |(all, free), h| (all + h.bytes, free + h.bytes - h.used))
    }

    /// What we may have of the card's memory, and what we have.
    pub(super) fn budget(&self) -> Option<(u64, u64)> {
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: a plain query into our own structure.
        unsafe { self.adapter.as_ref()?.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
        let (room, used) = (limit::of(info.Budget), info.CurrentUsage);
        self.short.store(used + SHORT > room, Relaxed);
        // (What Windows still looks for room for need not be in its figures yet.)
        let came = self.came();
        let comes: u64 = lock(&self.heaps).iter().flatten().flatten().filter(|h| h.ready > came).map(|h| h.bytes).sum();
        self.left.store(limit::left([used + comes, room]), Relaxed);
        Some((room, used))
    }

    fn chunk(&self, bytes: u64) -> Result<Arc<Chunk>, String> {
        // (Ordinary memory in the processor's caches: rows are laid out in no order the other kinds would like.)
        let props = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        let mut cpu = std::ptr::null_mut();
        // SAFETY: a plain creation, mapped for as long as it lives.
        unsafe {
            let desc = buffer_desc(bytes, D3D12_RESOURCE_FLAG_NONE);
            self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_CREATE_NOT_ZEROED, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made).map_err(err("room for rows"))?;
            let resource = made.ok_or("no room for rows")?;
            resource.Map(0, None, Some(&mut cpu)).map_err(err("its mapping"))?;
            Ok(Arc::new(Chunk { resource, cpu: cpu as usize, bytes }))
        }
    }

    /// Room for rows: a buffer and where in it. `patient`: if there is none, it is waited for until the card has done some of its work. (Not by
    /// whoever has something the worker needs for that.)
    fn room(&self, bytes: u64, patient: bool) -> Result<(Arc<Chunk>, u64), String> {
        if bytes > CHUNK / 2 {
            return Ok((self.chunk(bytes)?, 0));
        }
        let mut waited = false;
        loop {
            {
                let mut room = lock(&self.room);
                room.used = Some(Instant::now());
                if let Some((chunk, taken)) = &mut room.now {
                    let at = taken.next_multiple_of(PLACEMENT);
                    if at + bytes <= chunk.bytes {
                        *taken = at + bytes;
                        return Ok((chunk.clone(), at));
                    }
                }
                room.now = None;
                let free = room.all.iter().find(|c| Arc::strong_count(c) == 1).cloned();
                // (Only for the card, and only while it has something to do.)
                let next = match free {
                    Some(c) => Some(c),
                    None if room.all.len() < CHUNKS || !patient || !self.busy() => {
                        let c = self.chunk(CHUNK)?;
                        room.all.push(c.clone());
                        Some(c)
                    }
                    None => None,
                };
                if let Some(c) = next {
                    room.now = Some((c.clone(), bytes));
                    return Ok((c, 0));
                }
            }
            if !waited {
                self.counts.waits.fetch_add(1, Relaxed);
                waited = true;
            }
            std::thread::sleep(Duration::from_micros(300));
        }
    }

    /// Whether the card, or the worker, has something of ours to do.
    fn busy(&self) -> bool {
        // SAFETY: a plain query.
        !lock(&self.jobs).none() || unsafe { self.fence.GetCompletedValue() } < *lock(&self.sent)
    }

    /// Lays pieces (level, slice) of a read out for `to`. Also which of them could be.
    pub(super) fn lay(&self, to: &Tex, read: &Read<'_>, pieces: &[(u32, u32)]) -> Option<(Upload, Vec<(u32, u32)>)> {
        let mut bytes = 0u64;
        let rows: Vec<(u64, Rows)> = pieces
            .iter()
            .map(|&(level, _)| {
                let r = Rows::of(read.image, level - read.shift, PITCH);
                let at = bytes.next_multiple_of(PLACEMENT);
                bytes = at + r.bytes();
                (at, r)
            })
            .collect();
        let (chunk, at) = self.room(bytes, true).map_err(|why| self.failed(&why)).ok()?;
        // SAFETY: a stretch of a mapped buffer that is this call's alone.
        let memory = unsafe { std::slice::from_raw_parts_mut((chunk.cpu + at as usize) as *mut u8, bytes as usize) };
        let laid = read.lay(pieces, &rows, memory);
        let (mut parts, mut done) = (Vec::with_capacity(pieces.len()), Vec::with_capacity(pieces.len()));
        for ((&(level, slice), (from, r)), ok) in pieces.iter().zip(&rows).zip(laid) {
            if ok && let Some(part) = to.part(level, slice) {
                parts.push((part, r.footprint(super::older::of_rows(to.desc.Format), at + from)));
                done.push((level, slice));
            }
        }
        Some((Upload { chunk, parts, bytes }, done))
    }

    /// Rows of nothing, for pieces whose bytes never came.
    pub(super) fn blank(&self, to: &Tex, layout: &Layout, pieces: &[(u32, u32)]) -> Option<Upload> {
        let most = pieces.iter().map(|&(level, _)| Rows::of(layout, level, PITCH).bytes()).max()?;
        let (chunk, at) = self.room(most, false).map_err(|why| self.failed(&why)).ok()?;
        // SAFETY: as in `lay`.
        unsafe { std::ptr::write_bytes((chunk.cpu + at as usize) as *mut u8, 0, most as usize) };
        let part = |&(level, slice): &(u32, u32)| Some((to.part(level, slice)?, Rows::of(layout, level, PITCH).footprint(super::older::of_rows(to.desc.Format), at)));
        Some(Upload { chunk, parts: pieces.iter().filter_map(part).collect(), bytes: most })
    }

    /// The parts of two textures of one file that hold the same level of the same slice.
    pub(super) fn common(old: &Tex, new: &Tex, level: u32, slice: u32) -> Option<(u32, u32)> {
        (level >= old.held).then(|| Some((old.part(level, slice)?, new.part(level, slice)?))).flatten()
    }

    /// Asks for a texture to be filled. Those of one handle are done in the order they were asked for.
    pub(super) fn send(&self, job: Job) {
        lock(&self.jobs).rest.push_back(job);
        self.wake();
    }

    pub(super) fn wake(&self) {
        // SAFETY: our event.
        let _ = unsafe { SetEvent(self.woken[0].0) };
    }

    /// Somebody stands still for a texture of one of the handles that `wanted` says: it goes before the rest, with what it builds on (whatever comes
    /// before it for the same handle, and whatever fills a texture it takes levels from, or is). Whether there is such a one that is not on its way yet.
    pub(super) fn first(&self, mut wanted: impl FnMut(u64) -> bool) -> bool {
        let found = {
            let mut jobs = lock(&self.jobs);
            let mut goes = vec![false; jobs.rest.len()];
            let (mut handles, mut textures) = (Vec::new(), Vec::new());
            for (job, goes) in jobs.rest.iter().zip(&mut goes).rev() {
                *goes = handles.contains(&job.handle) || textures.contains(&Arc::as_ptr(&job.into)) || wanted(job.handle);
                if *goes {
                    handles.push(job.handle);
                    textures.push(Arc::as_ptr(&job.into));
                    textures.extend(job.kept.as_ref().map(|(old, _)| Arc::as_ptr(old)));
                }
            }
            if !handles.is_empty() {
                let all = std::mem::take(&mut jobs.rest);
                for (job, goes) in all.into_iter().zip(goes) {
                    if goes { &mut jobs.first } else { &mut jobs.rest }.push_back(job);
                }
            }
            !handles.is_empty() || jobs.first.iter().any(|j| wanted(j.handle))
        };
        if found {
            self.wake();
        }
        found
    }

    /// Somebody begins to stand still for a texture, until what this returns is gone.
    pub(super) fn waits(&self) -> impl Drop + '_ {
        struct Waits<'a>(&'a AtomicU32);
        impl Drop for Waits<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Relaxed);
            }
        }
        self.waited.fetch_add(1, Relaxed);
        Waits(&self.waited)
    }

    /// Jobs for one list. (Those somebody stands still for have one of their own: it is short.)
    fn next(&self) -> Vec<Job> {
        let mut jobs = lock(&self.jobs);
        let Jobs { first, rest } = &mut *jobs;
        let jobs = if first.is_empty() { rest } else { first };
        let (mut n, mut bytes) = (0, 0);
        while n < jobs.len().min(MANY) && bytes < AT_ONCE {
            bytes += jobs[n].uploads.iter().map(|u| u.bytes).sum::<u64>();
            n += 1;
        }
        jobs.drain(..n).collect()
    }

    /// Sends a closed list, and says which value the fence has when it is done. `ready`: what it names has its memory when [`Card::resident`] has come so
    /// far, and the queue waits for that.
    fn execute(&self, list: &ID3D12GraphicsCommandList7, ready: u64) -> Result<u64, String> {
        let list: ID3D12CommandList = list.cast().map_err(err("a list"))?;
        let mut sent = lock(&self.sent);
        if ready > self.came() {
            // SAFETY: our queue and fence, whose value Windows signals.
            unsafe { self.queue.Wait(&self.resident, ready) }.map_err(err("the wait for a heap's memory"))?;
        }
        // SAFETY: a closed list of our own; whoever sends it keeps what it names until the fence has come so far.
        unsafe {
            self.queue.ExecuteCommandLists(&[Some(list)]);
            self.queue.Signal(&self.fence, *sent + 1).map_err(err("the files' signal"))?;
        }
        *sent += 1;
        self.counts.lists.fetch_add(1, Relaxed);
        Ok(*sent)
    }

    fn list(&self) -> Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7), String> {
        // SAFETY: plain creations.
        unsafe {
            let a: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY).map_err(err("the files' allocator"))?;
            let l: ID3D12GraphicsCommandList7 = self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &a, None).map_err(err("the files' list"))?;
            Ok((a, l))
        }
    }

    /// The rows of a level (the file's) as the card has them, slice after slice without gaps. Waits for the card.
    pub(super) fn read(&self, from: &Tex, layout: &Layout, level: u32) -> Option<Vec<u8>> {
        let read = || -> Result<Vec<u8>, String> {
            let made = from.there().ok_or("no texture")?;
            let texture = &made.resource;
            let r = Rows::of(layout, level, PITCH);
            let step = r.bytes().next_multiple_of(PLACEMENT);
            let slices = tiles::slices(layout);
            let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            let desc = buffer_desc(step * u64::from(slices), D3D12_RESOURCE_FLAG_NONE);
            let mut to: Option<ID3D12Resource> = None;
            // SAFETY: a buffer with room for every slice's rows, read when the list that fills it has run.
            unsafe {
                self.device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut to).map_err(err("a buffer to read"))?;
                let to = to.ok_or("no buffer to read")?;
                let (_allocator, list) = self.list()?;
                for slice in 0..slices {
                    let part = from.part(level, slice).ok_or("a level it does not have")?;
                    let rows = r.footprint(super::older::of_rows(from.desc.Format), step * u64::from(slice));
                    list.CopyTextureRegion(&of_rows(&to, rows), 0, 0, 0, &of_part(texture, part), None);
                }
                list.Close().map_err(err("a list that reads"))?;
                let value = self.execute(&list, made.place.ready)?;
                self.fence.SetEventOnCompletion(value, HANDLE::default()).map_err(err("the wait for a read"))?;
                let mut p = std::ptr::null_mut();
                to.Map(0, None, Some(&mut p)).map_err(err("the mapping of a read"))?;
                let mut all = Vec::with_capacity((u64::from(r.row) * u64::from(r.rows * r.depth * slices)) as usize);
                for slice in 0..slices as usize {
                    for row in 0..(r.rows * r.depth) as usize {
                        all.extend_from_slice(std::slice::from_raw_parts(p.cast::<u8>().add(slice * step as usize + row * r.pitch as usize), r.row as usize));
                    }
                }
                self.counts.read_back.fetch_add(1, Relaxed);
                Ok(all)
            }
        };
        read().map_err(|why| self.failed(&format!("read back: {why}"))).ok()
    }

    pub(super) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let (all, free) = self.memory();
        let (beside, _) = self.memory_beside();
        let (heaps, small) = {
            let h = lock(&self.heaps);
            (h[1].iter().flatten().count(), h[0].iter().flatten().count())
        };
        let room = lock(&self.room).all.len();
        format!(
            "{} textures there with {} MiB in {heaps} heaps and {small} small ones ({} MiB, {} free; {} were made, {:.1} ms at most, {:.0} in all); {} made in {:.0} ms ({} failed); {} lists copied {} MiB in {} parts and {} \
             from older textures; {room} buffers for rows, {} waits for room; {} read back; {} moved with {} MiB, {} heaps emptied so, {} not, {} left as they are for want of room elsewhere; {} MiB of heaps beside the card (it {}; {})",
            n(&c.alive),
            n(&c.alive_bytes) >> 20,
            all >> 20,
            free >> 20,
            n(&c.heaps),
            n(&c.heaps_most) as f64 / 1000.0,
            n(&c.heaps_took) as f64 / 1000.0,
            n(&c.made),
            n(&c.making) as f64 / 1000.0,
            c.failed.load(Relaxed),
            n(&c.lists),
            n(&c.uploaded) >> 20,
            n(&c.parts),
            n(&c.parts_kept),
            n(&c.waits),
            n(&c.read_back),
            n(&c.moved),
            n(&c.moved_bytes) >> 20,
            n(&c.emptied),
            n(&c.stubborn),
            n(&c.no_room),
            beside >> 20,
            match self.left.load(Relaxed) {
                i64::MAX => "says nothing of its room".to_owned(),
                left => format!("has {} MiB left", left >> 20),
            },
            if !limit::beside() { "none are to go there" } else if limit::ordinary_has(HEAP[1]) { "they may go there" } else { "the PC has no memory to spare" },
        )
    }
}

fn of_part(texture: &ID3D12Resource, part: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    location(texture, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: part })
}
fn of_rows(buffer: &ID3D12Resource, rows: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> D3D12_TEXTURE_COPY_LOCATION {
    location(buffer, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: rows })
}
fn location(resource: &ID3D12Resource, kind: D3D12_TEXTURE_COPY_TYPE, what: D3D12_TEXTURE_COPY_LOCATION_0) -> D3D12_TEXTURE_COPY_LOCATION {
    // SAFETY: the interface's own pointer, borrowed for a call during which the caller's lives.
    let borrowed = unsafe { std::mem::transmute::<usize, ManuallyDrop<Option<ID3D12Resource>>>(resource.as_raw() as usize) };
    D3D12_TEXTURE_COPY_LOCATION { pResource: borrowed, Type: kind, Anonymous: what }
}

/// What the card is through with.
pub(super) enum Done {
    Filled(Job),
    /// The texture lies elsewhere now: whoever shows it shows that.
    Moved(Arc<Tex>),
}

/// A list on its way: the fence's value when it is done, what it does, what it was recorded with, and all it names.
struct Flight {
    value: u64,
    jobs: Vec<Job>,
    moves: Vec<Move>,
    recorded: Recorded,
    _held: Vec<Arc<Made>>,
}

/// A texture on its way to another place. `copied`: with what is in it; else it has been there since the list was made.
struct Move {
    tex: Arc<Tex>,
    to: Arc<Made>,
    copied: bool,
}

type Recorded = (ID3D12CommandAllocator, ID3D12GraphicsCommandList7);

/// When all of these have their memory ([`Card::resident`]).
fn last_ready<'a>(all: impl IntoIterator<Item = &'a Arc<Made>>) -> u64 {
    all.into_iter().map(|m| m.place.ready).max().unwrap_or(0)
}

/// Records the copies of some jobs; `held`: what lists that name it need to live.
fn fill(card: &Card, list: &ID3D12GraphicsCommandList7, jobs: &[Job], held: &mut Vec<Arc<Made>>) {
    let c = &card.counts;
    for job in jobs {
        let Some(into) = job.into.there() else { continue };
        let mut written = Vec::new();
        // SAFETY: the list names textures and buffers the jobs and `held` hold, which are kept until it has run.
        unsafe {
            if let Some((old, parts)) = &job.kept
                && let Some(old) = old.there()
            {
                // (The older one may have been filled a moment ago, in this list.)
                let b = [D3D12_GLOBAL_BARRIER {
                    SyncBefore: D3D12_BARRIER_SYNC_COPY,
                    SyncAfter: D3D12_BARRIER_SYNC_COPY,
                    AccessBefore: D3D12_BARRIER_ACCESS_COPY_DEST,
                    AccessAfter: D3D12_BARRIER_ACCESS_COPY_SOURCE,
                }];
                if !super::older::on() {
                    list.Barrier(&[D3D12_BARRIER_GROUP {
                        Type: D3D12_BARRIER_TYPE_GLOBAL,
                        NumBarriers: 1,
                        Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: b.as_ptr() },
                    }]);
                }
                written.extend(parts.iter().map(|&(_, to)| to));
                for &(from, to) in parts {
                    list.CopyTextureRegion(&of_part(&into.resource, to), 0, 0, 0, &of_part(&old.resource, from), None);
                }
                c.parts_kept.fetch_add(parts.len() as u64, Relaxed);
                held.push(old);
            }
            for u in &job.uploads {
                written.extend(u.parts.iter().map(|&(part, _)| part));
                for (part, rows) in &u.parts {
                    list.CopyTextureRegion(&of_part(&into.resource, *part), 0, 0, 0, &of_rows(&u.chunk.resource, *rows), None);
                }
                c.parts.fetch_add(u.parts.len() as u64, Relaxed);
                c.uploaded.fetch_add(u.bytes, Relaxed);
            }
            if super::older::on() {
                written.sort_unstable();
                written.dedup();
                super::older::copied(list, &into.resource, &written);
            }
            job.into.filled.store(true, Relaxed);
        }
        held.push(into);
    }
}

/// The thread that sends textures to the card and says when they are there.
#[derive(Default)]
pub(super) struct Worker {
    flights: VecDeque<Flight>,
    idle: Vec<Recorded>,
    tidied: Option<Instant>,
}

impl Worker {
    /// Sends what is to be sent, and gives `done` every job the card is through with, in their order. Whether it tidied up.
    pub(super) fn turn(&mut self, card: &Card, done: &mut dyn FnMut(Done)) -> bool {
        // (What the card is through with makes room for more. A card that is gone says it is through with everything.)
        // SAFETY: a plain query.
        self.land(card, unsafe { card.fence.GetCompletedValue() }, done);
        while self.flights.len() < FLYING + usize::from(!lock(&card.jobs).first.is_empty()) {
            let jobs = card.next();
            if jobs.is_empty() {
                break;
            }
            // (What cannot be sent is over as well: its handle must not wait for it.)
            let mut held = Vec::new();
            match self.record(card, |list| {
                fill(card, list, &jobs, &mut held);
                last_ready(&held)
            }) {
                Ok((value, recorded)) => self.flights.push_back(Flight { value, jobs, moves: Vec::new(), recorded, _held: held }),
                Err(why) => {
                    card.failed(&why);
                    self.land(card, u64::MAX, done);
                    jobs.into_iter().for_each(|j| done(Done::Filled(j)));
                }
            }
        }
        // (What only tidies up does not get in the way of who stands still.)
        if self.flights.len() < 2 && card.waited.load(Relaxed) == 0 {
            self.moves(card);
        }
        // SAFETY: a plain query. (A card that is gone says it is through with everything.)
        let reached = unsafe { card.fence.GetCompletedValue() };
        self.land(card, reached, done);
        let graves = std::mem::take(&mut *lock(&card.graves));
        for (resource, place) in graves {
            drop(resource);
            card.give(place);
            card.counts.alive.fetch_sub(1, Relaxed);
            card.counts.alive_bytes.fetch_sub(place.bytes, Relaxed);
        }
        let tidy = self.tidied.is_none_or(|t| t.elapsed() >= TIDY);
        if tidy {
            self.tidied = Some(Instant::now());
            Self::tidy(card);
        }
        tidy
    }

    /// Whether the card has nothing to do for us.
    #[cfg(test)]
    pub(super) fn idle(&self, card: &Card) -> bool {
        self.flights.is_empty() && lock(&card.jobs).none() && lock(&card.moves).is_empty()
    }

    /// Sends some textures to other places.
    fn moves(&mut self, card: &Card) {
        let some = card.next_moves();
        if some.is_empty() {
            return;
        }
        // (Copies of whole textures nobody writes. What was in their places before is of no interest.)
        let (mut moves, mut held) = (Vec::with_capacity(some.len()), Vec::with_capacity(some.len()));
        for (t, why) in some {
            let Some(old) = t.there() else { continue };
            // (Its heap was given up meanwhile: then there is no reason to move.)
            if why == Moves::Together && !card.closes(old.place) {
                continue;
            }
            let Some(new) = t.make(Some(why)) else {
                if why == Moves::Together {
                    card.stays(old.place);
                }
                continue;
            };
            let copied = t.filled.load(Relaxed);
            if !copied {
                // There is nothing to copy yet. What fills it may come before the card is through with this, and behind the copy it would be lost in
                // the old place, the texture black for good: so it goes to the new one from now on. (pyrodonkey's, by way of Mandy: NOTICE.md.)
                *lock(&t.made) = Stand::There(new.clone());
            }
            held.push(old);
            moves.push(Move { tex: t, to: new, copied });
        }
        if moves.is_empty() {
            return;
        }
        // SAFETY: two textures of one description each; both are held until the list has run.
        let copies = |list: &ID3D12GraphicsCommandList7| {
            // (What has nothing to copy yet waits for no memory: what fills it does.)
            let copied = || held.iter().zip(&moves).filter(|(_, m)| m.copied);
            copied().for_each(|(old, m)| unsafe { list.CopyResource(&m.to.resource, &old.resource) });
            last_ready(copied().flat_map(|(old, m)| [old, &m.to]))
        };
        match self.record(card, copies) {
            Ok((value, recorded)) => self.flights.push_back(Flight { value, jobs: Vec::new(), moves, recorded, _held: held }),
            Err(why) => {
                // (Nobody hears of the new places.)
                moves.iter().zip(&held).filter(|(m, _)| !m.copied).for_each(|(m, old)| *lock(&m.tex.made) = Stand::There(old.clone()));
                card.failed(&why);
            }
        }
    }

    /// Everything until the fence's value `reached` is done.
    fn land(&mut self, card: &Card, reached: u64, done: &mut dyn FnMut(Done)) {
        while let Some(f) = self.flights.front() {
            if f.value > reached {
                break;
            }
            if reached == u64::MAX {
                // SAFETY: our fence; without an event the call returns when it has come so far.
                let _ = unsafe { card.fence.SetEventOnCompletion(f.value, HANDLE::default()) };
            }
            let f = self.flights.pop_front().expect("just seen");
            f.jobs.into_iter().for_each(|j| done(Done::Filled(j)));
            for Move { tex, to, copied } in f.moves {
                card.counts.moved.fetch_add(1, Relaxed);
                card.counts.moved_bytes.fetch_add(to.place.bytes, Relaxed);
                if copied {
                    *lock(&tex.made) = Stand::There(to);
                }
                done(Done::Moved(tex));
            }
            self.idle.push(f.recorded);
        }
    }

    /// `what` records, and says for which value of [`Card::resident`] the list has to wait.
    fn record(&mut self, card: &Card, what: impl FnOnce(&ID3D12GraphicsCommandList7) -> u64) -> Result<(u64, Recorded), String> {
        // SAFETY: a list of our own whose last run is over.
        unsafe {
            let (allocator, list) = match self.idle.pop() {
                Some((a, l)) => {
                    a.Reset().map_err(err("the files' allocator again"))?;
                    l.Reset(&a, None).map_err(err("the files' list again"))?;
                    (a, l)
                }
                None => card.list()?,
            };
            let ready = what(&list);
            list.Close().map_err(err("the files' list"))?;
            Ok((card.execute(&list, ready)?, (allocator, list)))
        }
    }

    /// Gives back what nobody has used for a while.
    fn tidy(card: &Card) {
        let mut gone = Vec::new();
        if !card.keep_heaps.load(Relaxed) {
            let (short, came) = (card.short.load(Relaxed), card.came());
            // (While the textures move into new heaps none of the old ones stays.)
            let moving = card.moving().is_some();
            for (kind, heaps) in lock(&card.heaps).iter_mut().enumerate() {
                let mut spare = !moving;
                for h in heaps {
                    let Some(is) = h else { continue };
                    let closed = is.closing.is_some();
                    let mut one = spare && is.bytes == HEAP[kind];
                    let had = one;
                    // (One whose memory is still on its way stays until that is there.)
                    if is.ready > came || is.empty.is_none() {
                        continue;
                    }
                    card.counts.emptied.fetch_add(u64::from(closed), Relaxed);
                    if is.goes(short, &mut one) {
                        gone.extend(h.take());
                    } else if had && !one {
                        spare = false;
                    }
                }
            }
            card.choose();
        }
        let chunks = {
            let mut room = lock(&card.room);
            if room.used.is_some_and(|u| u.elapsed() >= KEPT) && room.all.len() > CHUNKS_KEPT {
                room.now = None;
                let (free, held): (Vec<_>, Vec<_>) = room.all.drain(..).partition(|c| Arc::strong_count(c) == 1);
                let mut free = free.into_iter();
                room.all = held;
                room.all.extend(free.by_ref().take(CHUNKS_KEPT));
                free.collect()
            } else {
                Vec::new()
            }
        };
        // (Outside the locks: it takes a while.)
        drop((gone, chunks));
    }

    /// Sleeps until there is something to do.
    pub(super) fn wait(&self, card: &Card) {
        if let Some(f) = self.flights.front() {
            // SAFETY: our fence and event.
            let _ = unsafe { card.fence.SetEventOnCompletion(f.value, card.woken[1].0) };
        }
        // SAFETY: our events.
        unsafe { WaitForMultipleObjects(&[card.woken[0].0, card.woken[1].0], false, NAP.as_millis() as u32) };
    }
}

#[cfg(test)]
mod tests {
    use super::super::files_tiles::tests::{described, painted};
    use super::super::testgpu::Gpu;
    use super::*;

    #[test]
    fn stretches_are_dealt_out_the_shortest_first_and_join_again() {
        let mut s = Stretches::of(100);
        assert_eq!((s.take(30), s.take(10), s.take(40), s.take(30)), (Some(0), Some(30), Some(40), None));
        s.give(0, 30);
        s.give(40, 40);
        // 0..30, 40..100: the shortest that is long enough.
        assert_eq!((s.longest, s.take(25), s.take(5)), (60, Some(0), Some(25)));
        s.give(30, 10);
        assert_eq!((s.longest, s.free.clone()), (70, BTreeMap::from([(30, 70)])));
        s.give(25, 5);
        s.give(0, 25);
        assert_eq!((s.longest, s.free.clone()), (100, BTreeMap::from([(0, 100)])));
        assert_eq!(s.take(100), Some(0));
        assert_eq!((s.longest, s.take(1)), (0, None));
    }

    fn settle(card: &Card, worker: &mut Worker) -> Vec<u64> {
        let mut done = Vec::new();
        loop {
            worker.turn(card, &mut |d| {
                if let Done::Filled(j) = d {
                    done.push(j.handle);
                }
            });
            if worker.idle(card) {
                return done;
            }
            worker.wait(card);
        }
    }

    /// Textures of the kinds there are in the files: filled by the copying queue in the layout they stay in, with levels of an older one, read back
    /// byte for byte, and their memory dealt out again; and the debug layer has nothing to say.
    #[test]
    fn textures_are_filled_and_read_back_as_they_were_painted() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        for (n, k) in [
            described(3, 512, 256, 1, 10, 98),
            described(3, 256, 256, 3, 9, 71),
            described(3, 60, 36, 1, 1, 28),
            described(3, 128, 128, 6, 8, 95),
            described(4, 64, 64, 32, 7, 28),
            described(3, 2048, 2048, 1, 12, 98),
        ]
        .into_iter()
        .enumerate()
        {
            let l = tiles::layout(&k).expect("a layout");
            let (tiled, painted) = painted(&l, 77 + n as u32);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            // The levels from 2 on by themselves (of what has as many), then all, for which those are taken over.
            let first = if l.desc.mips > 4 && !tiles::volume(&l) { 2 } else { 0 };
            let old = Tex::new(&card, &k, &l, first);
            let (upload, done) = card.lay(&old, &read, &read.pieces((first, l.desc.mips)).0).expect("room");
            assert_eq!(done.len() as u32, (l.desc.mips - first) * tiles::slices(&l));
            let now = Instant::now();
            card.send(Job { handle: 1, into: old.clone(), uploads: vec![upload], kept: None, since: now });
            let new = Tex::new(&card, &k, &l, 0);
            let kept: Vec<(u32, u32)> = (first..l.desc.mips).flat_map(|m| (0..tiles::slices(&l)).map(move |s| (m, s))).filter_map(|(m, s)| Card::common(&old, &new, m, s)).collect();
            let uploads = if first > 0 { vec![card.lay(&new, &read, &read.pieces((0, first)).0).expect("room").0] } else { Vec::new() };
            card.send(Job { handle: 2, into: new.clone(), uploads, kept: Some((old.clone(), kept)), since: now });
            assert_eq!(settle(&card, &mut worker), [1, 2]);
            for level in 0..l.desc.mips {
                let want: Vec<u8> = (0..tiles::slices(&l)).flat_map(|s| painted[&(level, s)].clone()).collect();
                assert_eq!(card.read(&new, &l, level).expect("read"), want, "level {level} of {k:?}");
                assert_eq!(card.read(&old, &l, level), (level >= first).then_some(want), "level {level} of the older one");
            }
            // Views, with the file's levels.
            let mut view = [0u32; 10];
            (view[1], view[2], view[4], view[5]) = (if tiles::volume(&l) { 8 } else { 4 }, 0x1688, 1, l.desc.mips - 1);
            if l.desc.mips > 1 {
                let w = old.view(Some(&view)).expect("a view");
                assert_eq!((w[0], w[4], w[5]), (k[8], 1u32.max(first) - first, l.desc.mips - first.max(1)));
            }
            assert!(new.view(None).is_some());
            view[1] = if tiles::volume(&l) { 4 } else { 8 };
            assert!(new.view(Some(&view)).is_none(), "other dimensions");
            view[1] = 9;
            assert_eq!(new.view(Some(&view)).is_some(), l.slices == 6 && !tiles::volume(&l), "a cube");
        }
        println!("{}", card.line());
        let (all, _) = card.memory();
        settle(&card, &mut worker);
        assert_eq!(card.memory(), (all, all), "all of it is free again");
        // (Four of the older ones were asked for the two levels they do not have.)
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 4 * 2), "{:?}", lock(&card.failures));
        println!("{:?}", card.budget());
    }

    /// Every format takes the rows of a file and those of an older texture. (A8 without a kind is of another family to the card than its own rows: the whole
    /// list was refused, with all that was in it.)
    #[test]
    fn textures_of_every_format_are_filled() {
        let Some(gpu) = Gpu::get() else { return };
        for format in [2, 10, 11, 16, 24, 26, 28, 29, 34, 35, 41, 49, 54, 56, 61, 62, 65, 67, 71, 72, 74, 77, 80, 81, 83, 84, 87, 95, 96, 98, 99] {
            let card = Card::new(&gpu.device).expect("a card");
            let mut worker = Worker::default();
            let k = described(3, 128, 128, 1, 6, format);
            let Some(l) = tiles::layout(&k) else { continue };
            let (tiled, painted) = painted(&l, format);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            let (old, new) = (Tex::new(&card, &k, &l, 2), Tex::new(&card, &k, &l, 0));
            let upload = card.lay(&old, &read, &read.pieces((2, 6)).0).expect("room").0;
            card.send(Job { handle: 1, into: old.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            let kept: Vec<(u32, u32)> = (2..6).filter_map(|m| Card::common(&old, &new, m, 0)).collect();
            let upload = card.lay(&new, &read, &read.pieces((0, 2)).0).expect("room").0;
            card.send(Job { handle: 2, into: new.clone(), uploads: vec![upload], kept: Some((old, kept)), since: Instant::now() });
            settle(&card, &mut worker);
            assert!(lock(&card.failures).is_empty(), "{format}: {:?}", lock(&card.failures));
            for level in 0..6 {
                assert_eq!(card.read(&new, &l, level).as_ref(), Some(&painted[&(level, 0)]), "level {level} of format {format}");
            }
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// While the card is behind, what comes waits for the next list and goes in it together; the order stays, and nothing is lost.
    #[test]
    fn a_card_that_is_behind_gets_few_lists_with_much_in_them() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        // SAFETY: a plain creation.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: our queue and fence.
        unsafe { card.queue.Wait(&gate, 1) }.expect("a wait");
        let k = described(3, 60, 36, 1, 1, 28);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 9);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut textures = Vec::new();
        let mut order = Vec::new();
        let mut take = |d: Done| {
            if let Done::Filled(j) = d {
                order.push(j.handle);
            }
        };
        for n in 0..200 {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            worker.turn(&card, &mut take);
            textures.push(t);
        }
        assert_eq!((worker.flights.len(), lock(&card.jobs).rest.len()), (FLYING, 200 - FLYING));
        // SAFETY: our fence.
        unsafe { gate.Signal(1) }.expect("a signal");
        while !worker.idle(&card) {
            worker.wait(&card);
            worker.turn(&card, &mut take);
        }
        assert_eq!(order, (0..200).collect::<Vec<u64>>());
        assert_eq!(card.counts.lists.load(Relaxed), FLYING as u64 + 1, "the rest goes in one");
        assert!(textures.iter().all(|t| card.read(t, &l, 0).as_ref() == Some(&painted[&(0, 0)])));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// A texture has its place before the card fills it, and may have to leave that in between: what it is filled with then goes to where it lies next.
    #[test]
    fn one_that_moves_before_it_is_filled_is_filled_where_it_lies_then() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, pieces) = painted(&l, 11);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let same = |t: &Tex| (0..l.desc.mips).all(|level| card.read(t, &l, level).expect("read") == pieces[&(level, 0)]);
        for filled_before in [false, true] {
            // (As the thread that lays its rows out leaves it.)
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            let was = t.there().expect("a texture").place;
            let mut job = Some(Job { handle: 1, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            if filled_before {
                card.send(job.take().expect("a job"));
                settle(&card, &mut worker);
            }
            // Its heap is to become empty, and the worker sends what lies there elsewhere; only then the rows come.
            lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = Some(Instant::now()));
            lock(&card.moves).push_back((Arc::downgrade(&t), Moves::Away));
            worker.moves(&card);
            job.into_iter().for_each(|j| card.send(j));
            settle(&card, &mut worker);
            assert!(t.there().expect("a texture").place != was, "it lies elsewhere");
            assert!(same(&t), "filled before it moved: {filled_before}");
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// What fills it is sent while the card is still at the move, as on a card that is short of memory and behind with its copies: it is not lost.
    #[test]
    fn one_that_is_filled_while_it_moves_has_what_it_was_filled_with() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, pieces) = painted(&l, 17);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let t = Tex::new(&card, &k, &l, 0);
        let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
        lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = Some(Instant::now()));
        lock(&card.moves).push_back((Arc::downgrade(&t), Moves::Away));
        worker.moves(&card);
        assert_eq!(worker.flights.len(), 1, "it is on its way");
        // (As `turn` does where the fence has not come so far: nobody has heard of the move.)
        let jobs = vec![Job { handle: 1, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() }];
        let mut held = Vec::new();
        let (value, recorded) = worker.record(&card, |list| { fill(&card, list, &jobs, &mut held); last_ready(&held) }).expect("a list");
        worker.flights.push_back(Flight { value, jobs, moves: Vec::new(), recorded, _held: held });
        settle(&card, &mut worker);
        assert!((0..l.desc.mips).all(|level| card.read(&t, &l, level).expect("read") == pieces[&(level, 0)]), "what it was filled with is gone");
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// ... and may have to leave the next place as well, before the card is through with the first move: only the last place counts.
    #[test]
    fn one_that_moves_twice_before_it_is_filled_is_filled_where_it_stays() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, pieces) = painted(&l, 13);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let t = Tex::new(&card, &k, &l, 0);
        let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
        let place = || t.there().expect("a texture").place;
        let mut places = vec![place()];
        for _ in 0..2 {
            lock(&card.heaps).iter_mut().flatten().flatten().for_each(|h| h.closing = Some(Instant::now()));
            lock(&card.moves).push_back((Arc::downgrade(&t), Moves::Away));
            worker.moves(&card);
            places.push(place());
        }
        assert!(places[0] != places[1] && places[1] != places[2] && worker.flights.len() == 2, "{places:?}");
        // The card is through with the first move, and what fills the texture comes before the worker hears of the second.
        let first = worker.flights[0].value;
        // SAFETY: our fence; without an event the call returns when it has come so far.
        unsafe { card.fence.SetEventOnCompletion(first, HANDLE::default()) }.expect("the first move");
        worker.land(&card, first, &mut |_| ());
        assert_eq!(place(), places[2], "it stays where it was sent last");
        card.send(Job { handle: 1, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
        settle(&card, &mut worker);
        assert_eq!(place(), places[2]);
        assert!((0..l.desc.mips).all(|level| card.read(&t, &l, level).expect("read") == pieces[&(level, 0)]));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// One somebody stands still for goes before the rest, behind what it builds on; everything else keeps its order, and shows what it should.
    #[test]
    fn who_is_waited_for_goes_first_with_what_he_builds_on() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        let mut worker = Worker::default();
        // SAFETY: a plain creation.
        let gate: ID3D12Fence = unsafe { gpu.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.expect("a fence");
        // SAFETY: our queue and fence.
        unsafe { card.queue.Wait(&gate, 1) }.expect("a wait");
        let k = described(3, 256, 256, 1, 9, 71);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 21);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut order = Vec::new();
        let mut take = |d: Done| {
            if let Done::Filled(j) = d {
                order.push(j.handle);
            }
        };
        let send = |handle: u64, first: u32, old: Option<&Arc<Tex>>| {
            let t = Tex::new(&card, &k, &l, first);
            let end = old.map_or(l.desc.mips, |o| o.held);
            let upload = card.lay(&t, &read, &read.pieces((first, end)).0).expect("room").0;
            let kept = old.map(|o| (o.clone(), (end..l.desc.mips).filter_map(|m| Card::common(o, &t, m, 0)).collect()));
            card.send(Job { handle, into: t.clone(), uploads: vec![upload], kept, since: Instant::now() });
            t
        };
        // So many are on their way already.
        for n in 0..FLYING as u64 {
            send(100 + n, 0, None);
            worker.turn(&card, &mut take);
        }
        assert!(!card.first(|h| h == 100), "it is on its way: nothing is to be done");
        let coarse = send(1, 3, None);
        send(2, 0, None);
        // Another handle shows the same texture, and finer ones are made of it for two.
        card.send(Job { handle: 3, into: coarse.clone(), uploads: Vec::new(), kept: None, since: Instant::now() });
        send(4, 0, None);
        let finer = send(3, 1, Some(&coarse));
        send(5, 0, None);
        let finest = send(3, 0, Some(&finer));
        send(6, 0, None);
        assert!(!card.first(|h| h == 77), "nobody asked for that");
        assert!(card.first(|h| h == 3) && card.first(|h| h == 3), "found again while it waits");
        // One more list than usual, and that is theirs.
        worker.turn(&card, &mut take);
        assert_eq!((worker.flights.len(), worker.flights.back().map(|f| f.jobs.len()), lock(&card.jobs).rest.len()), (FLYING + 1, Some(4), 4));
        // SAFETY: our fence.
        unsafe { gate.Signal(1) }.expect("a signal");
        while !worker.idle(&card) {
            worker.wait(&card);
            worker.turn(&card, &mut take);
        }
        let mut want: Vec<u64> = (100..100 + FLYING as u64).collect();
        want.extend([1, 3, 3, 3, 2, 4, 5, 6]);
        assert_eq!(order, want);
        for (t, from) in [(&coarse, 3), (&finer, 1), (&finest, 0)] {
            assert!((from..l.desc.mips).all(|m| card.read(t, &l, m).as_ref() == Some(&painted[&(m, 0)])), "from level {from}");
        }
        // Nothing moves while somebody waits.
        let waits = card.waits();
        lock(&card.moves).push_back((Arc::downgrade(&finest), Moves::Away));
        worker.turn(&card, &mut |_| {});
        assert_eq!(lock(&card.moves).len(), 1);
        drop(waits);
        settle(&card, &mut worker);
        assert_eq!((card.counts.moved.load(Relaxed), card.read(&finest, &l, 0).as_ref()), (1, Some(&painted[&(0, 0)])));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// How long somebody stands still for the last texture of a burst, while others move together. (A measurement: `--ignored --nocapture`.)
    #[test]
    #[ignore = "a measurement"]
    fn how_long_one_is_waited_for_in_a_burst() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 512, 512, 1, 10, 98), described(3, 128, 128, 1, 8, 28)];
        let laid: Vec<_> = kinds.iter().map(|k| tiles::layout(k).expect("a layout")).collect();
        let bytes: Vec<_> = laid.iter().map(|l| painted(l, 5).0).collect();
        let kind = |n: u64| if n % 8 == 0 { 0 } else if n % 2 == 0 { 1 } else { 2 };
        let make = |n: u64, handle: u64| {
            let (k, l) = (&kinds[kind(n)], &laid[kind(n)]);
            let t = Tex::new(&card, k, l, 0);
            let read = Read { bytes: &bytes[kind(n)], offset: 0, image: l, shift: 0 };
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            (t.clone(), Job { handle, into: t, uploads: vec![upload], kept: None, since: Instant::now() })
        };
        for moving in [false, true] {
            let (mut most, mut all, mut whole) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
            const ROUNDS: u32 = 12;
            for _ in 0..ROUNDS {
                let mut old: Vec<Arc<Tex>> = Vec::new();
                for n in 0..if moving { 1200 } else { 0 } {
                    let (t, job) = make(n, n);
                    card.send(job);
                    old.push(t);
                    if n % 200 == 199 {
                        settle(&card, &mut worker);
                    }
                }
                let burst: Vec<_> = (0..430).map(|n| make(n, 10_000 + n).1).collect();
                let mut n = 0;
                old.retain(|_| {
                    n += 1;
                    n % 4 == 0
                });
                card.short.store(moving, Relaxed);
                lock(&card.moves).extend(old.iter().map(|t| (Arc::downgrade(t), Moves::Away)));
                let began = Instant::now();
                burst.into_iter().for_each(|j| card.send(j));
                let waits = card.waits();
                assert!(card.first(|h| h == 10_429));
                let mut came = None;
                while came.is_none() {
                    worker.turn(&card, &mut |d| {
                        if matches!(&d, Done::Filled(j) if j.handle == 10_429) {
                            came = Some(began.elapsed());
                        }
                    });
                    if came.is_none() {
                        worker.wait(&card);
                    }
                }
                drop(waits);
                let came = came.expect("just seen");
                (most, all) = (most.max(came), all + came);
                settle(&card, &mut worker);
                whole += began.elapsed();
            }
            let ms = |t: Duration| t.as_secs_f64() * 1000.0;
            println!("while others move: {moving}: {:.1} ms on the whole, {:.1} at the most; all of it done after {:.1}; {}", ms(all / ROUNDS), ms(most), ms(whole / ROUNDS), card.line());
        }
    }

    /// With no room left on the card textures go beside it, and come back when there is room; they are the same everywhere.
    #[test]
    fn what_the_card_has_no_room_for_lies_beside_it() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 5);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let mut textures = Vec::new();
        let mut fill = |worker: &mut Worker, n: u64| {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            settle(&card, worker);
            textures.push(t);
        };
        limit::set_beside(true);
        card.left.store(i64::MAX, Relaxed);
        fill(&mut worker, 0);
        assert_eq!((card.memory().0, card.memory_beside().0), (HEAP[1], 0));
        // (What is free of a heap on the card is taken first.)
        card.left.store(0, Relaxed);
        (1..40).for_each(|n| fill(&mut worker, n));
        assert_eq!(card.memory().0, HEAP[1]);
        assert!(card.memory_beside().0 >= HEAP[1], "{}", card.line());
        // More than the card is to have: what is left there goes as well.
        card.left.store(-1, Relaxed);
        let mut until = |so: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !so() && began.elapsed() < Duration::from_secs(5) {
                worker.turn(&card, &mut |_| ());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(so(), "{}", card.line());
        };
        until(&|| card.memory().0 == 0);
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        // Room again.
        card.left.store(1 << 40, Relaxed);
        until(&|| card.memory_beside().0 == 0);
        limit::set_beside(false);
        for t in &textures {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// Many textures, most of which go again: those that are left move together, are the same as before, and the memory goes back.
    #[test]
    fn what_is_left_in_many_heaps_moves_into_few() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 128, 128, 1, 8, 28)];
        let mut all = Vec::new();
        for n in 0..960u32 {
            let k = kinds[usize::from(n >= 160)];
            let l = tiles::layout(&k).expect("a layout");
            let t = Tex::new(&card, &k, &l, 0);
            // (A few are looked into later.)
            let shown = n % 40 == 7;
            let mut painted_ = BTreeMap::new();
            let mut uploads = Vec::new();
            if shown {
                let (tiled, pieces) = painted(&l, n);
                let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
                uploads.push(card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0);
                painted_ = pieces;
            }
            card.send(Job { handle: u64::from(n), into: t.clone(), uploads, kept: None, since: Instant::now() });
            all.push((t, l, painted_));
        }
        settle(&card, &mut worker);
        let (before, _) = card.memory();
        let was: Vec<Arc<Made>> = all.iter().filter(|(.., p)| !p.is_empty()).filter_map(|(t, ..)| t.there()).collect();
        // One of eight stays, among them those that are looked into.
        let mut n = 0;
        all.retain(|(.., p)| {
            n += 1;
            n % 8 == 0 || !p.is_empty()
        });
        let began = Instant::now();
        let mut moved = 0;
        while began.elapsed() < Duration::from_secs(8) {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
            // (What was shown is held for some frames in the game.)
            let (all, free) = card.memory();
            if was.is_empty() && all < before / 3 && free < all / 2 {
                break;
            }
            if began.elapsed() > Duration::from_secs(1) && !was.is_empty() {
                break;
            }
        }
        drop(was);
        while began.elapsed() < Duration::from_secs(8) && card.memory().0 >= before / 3 {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
        }
        println!("{} -> {} MiB, {moved} moved: {}", before >> 20, card.memory().0 >> 20, card.line());
        assert!(moved > 20 && card.memory().0 < before / 3, "{}", card.line());
        settle(&card, &mut worker);
        for (t, l, pieces) in all.iter().filter(|(.., p)| !p.is_empty()) {
            for level in 0..l.desc.mips {
                assert!(card.read(t, l, level).expect("read") == pieces[&(level, 0)], "level {level}");
            }
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// Of an sRGB texture and one without a kind of numbers, views of every kind its bits are read as.
    #[test]
    fn a_texture_shows_as_any_of_its_family() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        for (format, views, not) in [(99, vec![98, 99, 0], 71), (70, vec![71, 72], 0), (29, vec![28, 29, 30], 24)] {
            let k = described(3, 64, 64, 1, 7, format);
            let t = Tex::new(&card, &k, &tiles::layout(&k).expect("a layout"), 1);
            let made = t.there().expect("a texture");
            let heap: ID3D12DescriptorHeap = {
                let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, ..Default::default() };
                // SAFETY: a plain creation.
                unsafe { gpu.device.CreateDescriptorHeap(&desc) }.expect("a heap")
            };
            let view = |f: u32| t.view(Some(&[f, 4, 0x1688, 0, 0, 7, 0, 0, 0, 0]));
            for f in views {
                let w = view(f).unwrap_or_else(|| panic!("{format} as {f}"));
                assert_eq!((w[4], w[5]), (0, 6));
                let desc = super::super::textures::as_desc::<D3D12_SHADER_RESOURCE_VIEW_DESC, 10>(&w);
                // SAFETY: a view of a live texture in a heap of ours.
                unsafe { gpu.device.CreateShaderResourceView(&made.resource, Some(&desc), heap.GetCPUDescriptorHandleForHeapStart()) };
            }
            assert!(view(not).is_none(), "{format} as {not}");
        }
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// Windows moved something out: when there is room all textures move into heaps of their own time, and are the same as before. Only when more is outside
    /// than was left the last time do they move again.
    #[test]
    fn what_windows_moved_out_comes_back_in_new_heaps() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 128, 128, 1, 8, 28)];
        let mut all = Vec::new();
        for n in 0..120u32 {
            let k = kinds[usize::from(n >= 60)];
            let l = tiles::layout(&k).expect("a layout");
            let t = Tex::new(&card, &k, &l, 0);
            let (tiled, pieces) = painted(&l, n);
            let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
            let uploads = vec![card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0];
            card.send(Job { handle: u64::from(n), into: t.clone(), uploads, kept: None, since: Instant::now() });
            all.push((t, l, pieces));
            settle(&card, &mut worker);
        }
        let (before, _) = card.memory();
        let (much, room) = (900 << 20, 8 << 30);
        let state = |card: &Card| lock(&card.back).0;
        // No room; then too little outside; then room, but not for long yet.
        card.fetch_back(much, room, room);
        card.fetch_back(OUTSIDE - 1, 0, room);
        assert!(matches!(state(&card), Back::No));
        card.fetch_back(much, 0, room);
        card.fetch_back(much, 0, room);
        assert!(matches!(state(&card), Back::Wanted(_)));
        let long_ago = Instant::now() - STEADY;
        lock(&card.back).0 = Back::Wanted(long_ago);
        card.fetch_back(much, 0, room);
        let since = card.moving().expect("they move");
        let (began, mut moved) = (Instant::now(), 0);
        while card.moving().is_some() && began.elapsed() < Duration::from_secs(20) {
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
        }
        settle(&card, &mut worker);
        assert!(matches!(state(&card), Back::Over(..)), "{}", card.line());
        assert_eq!(moved, all.len(), "{}", card.line());
        assert!(lock(&card.heaps).iter().flatten().flatten().all(|h| h.born >= since), "{}", card.line());
        assert!(card.memory().0 <= before + 2 * HEAP[1], "{} -> {}", before >> 20, card.memory().0 >> 20);
        for (t, l, pieces) in &all {
            assert!((0..l.desc.mips).all(|level| card.read(t, l, level).expect("read") == pieces[&(level, 0)]));
        }
        // Something else stays outside: that is no reason to do it again, more than that is.
        lock(&card.back).0 = Back::Over(long_ago, much);
        card.fetch_back(500 << 20, 0, room);
        card.fetch_back(500 << 20, 0, room);
        assert!(matches!(state(&card), Back::No));
        card.fetch_back(much, 0, room);
        assert!(matches!(state(&card), Back::Wanted(_)));
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    #[test]
    fn textures_on_their_way_back_stop_when_the_room_runs_out() {
        const MIB: u64 = 1 << 20;
        let (room, much) = (8 << 30, OUTSIDE + 16 * MIB);
        let with = |free: u64, beside: bool| ForBack::of(room - free, room, beside, true);
        let moving = Back::Moving(Instant::now(), much);
        // 512 MiB are enough, but not where new heaps would lie beside the card by then.
        assert_eq!((with(512 * MIB, false), with(512 * MIB, true)), (ForBack { begin: true, go_on: true }, ForBack { begin: false, go_on: false }));
        assert!(matches!(back_step(Back::No, 0, much, with(512 * MIB, false)), Some((Back::Wanted(_), 0))));
        assert!(matches!(back_step(Back::No, 0, much, with(512 * MIB, true)), Some((Back::No, 0))));
        // Those under way go on with less than it takes to begin, and stop when there is none for a heap.
        assert!(back_step(moving, 0, much, with(100 * MIB, false)).is_none());
        let stopped = back_step(moving, 0, much, with(HEAP[1] - 1, false));
        assert!(matches!(stopped, Some((Back::No, 0))));
        // They are wanted again as soon as there is room.
        assert!(matches!(back_step(Back::No, 0, much, with(2048 * MIB, true)), Some((Back::Wanted(_), 0))));
        assert!(back_step(moving, 0, much, ForBack::of(room, room, true, false)).is_none(), "asked never to stop");
    }

    #[test]
    fn only_long_stretches_in_open_heaps_are_room_for_more() {
        let mut s = Stretches::of(100);
        let taken = [s.take(10), s.take(20), s.take(30), s.take(15)];
        assert_eq!(taken, [Some(0), Some(10), Some(30), Some(60)]);
        s.give(10, 20);
        // 10..30 and 75..100.
        assert_eq!([1, 20, 21, 25, 26].map(|least| s.in_long_ones(least)), [45, 45, 25, 25, 0]);

        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        assert_eq!(card.room_in_heaps(), 0);
        let k = described(3, 1024, 1024, 1, 11, 98);
        let l = tiles::layout(&k).expect("a layout");
        let all: Vec<_> = (0..2).map(|_| Tex::new(&card, &k, &l, 0)).collect();
        let used: u64 = all.iter().map(|t| t.there().expect("a texture").place.bytes).sum();
        assert_eq!(card.room_in_heaps(), HEAP[1] - used);
        // What is to become empty, or lies beside the card, is no room on it.
        let heap = |what: &dyn Fn(&mut Heap)| lock(&card.heaps).iter_mut().flatten().flatten().for_each(what);
        heap(&|h| h.closing = Some(Instant::now()));
        assert_eq!(card.room_in_heaps(), 0);
        heap(&|h| (h.closing, h.beside) = (None, true));
        assert_eq!(card.room_in_heaps(), 0);
        heap(&|h| h.beside = false);
        lock(&card.back).0 = Back::Moving(Instant::now(), 0);
        assert_eq!(card.room_in_heaps(), 0, "all of them are to become empty");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// With `keep_heaps` enabled (Wine/vkd3d-proton), `tidy` neither queues compaction moves nor drops empty heaps,
    /// while freed texture stretches are still reclaimed and reused in-place.
    #[test]
    fn keep_heaps_skips_compaction_and_retains_empty_heaps_for_reuse() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(true, Relaxed);
        card.short.store(true, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 128, 128, 1, 8, 28);
        let l = tiles::layout(&k).expect("a layout");
        let mut all: Vec<Arc<Tex>> = (0..120).map(|_| Tex::new(&card, &k, &l, 0)).collect();
        for t in &all {
            assert!(t.there().is_some());
        }
        let (before_all, _) = card.memory();
        assert!(before_all >= 2 * HEAP[0], "expected multiple small heaps, got {}", card.line());
        // Drop most textures so at least one heap becomes empty or eligible for compaction.
        all.truncate(10);
        let mut moved = 0;
        for _ in 0..4 {
            worker.tidied = None;
            worker.turn(&card, &mut |d| moved += usize::from(matches!(d, Done::Moved(_))));
            worker.wait(&card);
        }
        let (after_all, after_free) = card.memory();
        assert_eq!(moved, 0, "keep_heaps must not compact/move textures: {}", card.line());
        assert_eq!(card.counts.emptied.load(Relaxed), 0, "keep_heaps must not empty heaps: {}", card.line());
        assert_eq!(after_all, before_all, "keep_heaps must retain allocated heaps: {}", card.line());
        assert!(after_free > 0, "freed stretches must return to heap free lists: {}", card.line());
        // Re-allocating textures reuses existing heap stretches without growing total heap bytes.
        let reused: Vec<Arc<Tex>> = (0..60).map(|_| Tex::new(&card, &k, &l, 0)).collect();
        for t in &reused {
            assert!(t.there().is_some());
        }
        assert_eq!(card.memory().0, before_all, "reused allocations should fit in retained heaps: {}", card.line());
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    /// Eight threads that need room at once make as many heaps as that takes and no more, and get different places.
    #[test]
    fn who_finds_no_room_waits_for_the_heap_that_is_being_made() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let bytes = 2 << 20;
        let mut places: Vec<Place> = std::thread::scope(|s| {
            let one = || (0..16).map(|_| card.take(1, bytes, &Weak::new(), None).expect("a heap").expect("a place").1).collect::<Vec<_>>();
            let all: Vec<_> = (0..8).map(|_| s.spawn(one)).collect();
            all.into_iter().flat_map(|t| t.join().expect("a thread")).collect()
        });
        assert_eq!(lock(&card.heaps)[1].iter().flatten().count() as u64, (8 * 16 * bytes).div_ceil(HEAP[1]), "{}", card.line());
        places.sort_by_key(|p| (p.heap, p.at));
        assert!(places.windows(2).all(|p| (p[0].heap, p[0].at) != (p[1].heap, p[1].at)));
        assert!(!card.making[1].load(Relaxed) && *lock(&card.asked) > 0, "none had its memory later");
        places.into_iter().for_each(|p| card.give(p));
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    /// A heap whose memory is not there yet: what is to be written into it waits, and it does not go back before; then the texture is as painted.
    #[test]
    fn a_list_waits_for_the_memory_it_writes_to() {
        // (In a process of its own: Windows held a process's threads up for good when one ended a queue while another of its queues waited for a value
        // that only the processor signals. The heaps' values come from Windows itself.)
        const CHILD: &str = "SUSPECT_NATIVE_TEST_HEAP_COMES";
        if std::env::var_os(CHILD).is_none() {
            let me = std::env::current_exe().expect("this program");
            let output = std::process::Command::new(me)
                .args(["--exact", std::thread::current().name().expect("a name"), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .expect("the test by itself");
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success() && text.contains("1 passed;"), "{text}{}", String::from_utf8_lossy(&output.stderr));
            return;
        }
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let mut worker = Worker::default();
        let k = described(3, 256, 256, 1, 9, 98);
        let l = tiles::layout(&k).expect("a layout");
        let (tiled, painted) = painted(&l, 7);
        let read = Read { bytes: &tiled, offset: 0, image: &l, shift: 0 };
        let send = |n: u64| {
            let t = Tex::new(&card, &k, &l, 0);
            let upload = card.lay(&t, &read, &read.pieces((0, l.desc.mips)).0).expect("room").0;
            card.send(Job { handle: n, into: t.clone(), uploads: vec![upload], kept: None, since: Instant::now() });
            t
        };
        let first = send(1);
        settle(&card, &mut worker);
        let place = first.there().expect("a place").place;
        // As if Windows were still looking for room. (A test that fails must not leave the card waiting for good.)
        struct Comes(ID3D12Fence, u64);
        impl Drop for Comes {
            fn drop(&mut self) {
                // SAFETY: a fence that lives as long as this does.
                let _ = unsafe { self.0.Signal(self.1) };
            }
        }
        let late = {
            let mut asked = lock(&card.asked);
            *asked += 1;
            lock(&card.heaps)[place.kind][place.heap].as_mut().expect("its heap").ready = *asked;
            Comes(card.resident.clone(), *asked)
        };
        let second = send(2);
        let mut filled = Vec::new();
        for _ in 0..20 {
            worker.turn(&card, &mut |d| filled.extend(if let Done::Filled(j) = d { Some(j.handle) } else { None }));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(second.there().expect("a place").place.heap, place.heap);
        assert!(filled.is_empty(), "it was written before its memory was there");
        // Nor does it go back, though it says that nobody has anything of it.
        let goes = |empty| lock(&card.heaps)[place.kind][place.heap].as_mut().expect("its heap").empty = empty;
        goes(Instant::now().checked_sub(2 * KEPT));
        Worker::tidy(&card);
        assert!(lock(&card.heaps)[place.kind][place.heap].is_some(), "it went back too early");
        goes(None);
        drop(late);
        assert_eq!(settle(&card, &mut worker), [2]);
        for t in [&first, &second] {
            assert_eq!(card.read(t, &l, 0).expect("read"), painted[&(0, 0)]);
        }
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0), "{:?}", lock(&card.failures));
    }

    /// Much is free, but only in holes that are too short for the one texture of the emptiest heap: it stays where it is. (It went into a new heap, four
    /// times a second.) What does fit still moves together.
    #[test]
    fn a_heap_stays_when_the_others_have_no_stretch_for_what_is_in_it() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        card.short.store(true, Relaxed);
        let mut worker = Worker::default();
        let kinds = [described(3, 1024, 1024, 1, 11, 98), described(3, 2048, 2048, 1, 12, 98)];
        let of = |n: usize| Tex::new(&card, &kinds[n], &tiles::layout(&kinds[n]).expect("a layout"), 0);
        // (Full heaps, whatever such a texture takes on this card.)
        let in_one = HEAP[1] / of(0).there().expect("a texture").place.bytes;
        let mut small: Vec<Arc<Tex>> = (0..12 * in_one).map(|_| of(0)).collect();
        assert!(small.iter().all(|t| t.there().is_some()));
        let full = |h: &&Heap| h.used > h.bytes / 4 * 3;
        // Every fifth goes: the heaps stay fuller than what is emptied, and no hole is longer than one of these.
        let mut n = 0;
        small.retain(|_| {
            n += 1;
            n % 5 != 0
        });
        worker.tidied = Some(Instant::now());
        worker.turn(&card, &mut |_| {});
        let large = of(1);
        let lies = large.there().expect("a texture").place;
        let (_, free) = card.memory();
        assert!(free >= 3 * HEAP[1], "{}", card.line());
        assert!(lock(&card.heaps)[1].iter().flatten().filter(full).count() >= 9, "{}", card.line());
        let made = card.counts.heaps.load(Relaxed);
        let turns = |worker: &mut Worker, times: u32| {
            for _ in 0..times {
                worker.tidied = None;
                worker.turn(&card, &mut |_| {});
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        turns(&mut worker, 60);
        assert_eq!((card.counts.heaps.load(Relaxed) - made, card.counts.emptied.load(Relaxed)), (0, 0), "{}", card.line());
        assert_eq!(large.there().expect("a texture").place, lies);
        assert!(card.counts.no_room.load(Relaxed) >= 1);
        // (Only from this: when all move away into new memory, it has its turn like the others.)
        let held_back = lock(&card.heaps)[1][lies.heap].as_ref().map(|h| (h.rests.is_some(), h.no_room.is_some()));
        assert_eq!(held_back, Some((false, true)));
        // It was thought to fit, and somebody was faster: the heap is given up at once, and is there for new textures again.
        let moves = {
            let mut heaps = lock(&card.heaps);
            heaps[1][lies.heap].as_mut().expect("its heap").close()
        };
        assert!(card.closes(lies));
        lock(&card.moves).extend(moves.into_iter().map(|t| (t, Moves::Together)));
        turns(&mut worker, 1);
        assert_eq!((card.closes(lies), card.counts.stubborn.load(Relaxed), card.counts.heaps.load(Relaxed) - made), (false, 1, 0), "{}", card.line());
        // With a hole that is long enough it moves, and its heap goes.
        let neighbours = small[..5].iter().map(|t| t.there().expect("a texture").place).collect::<Vec<_>>();
        assert!(neighbours.iter().all(|p| p.heap == neighbours[0].heap));
        small.drain(..5);
        // (Given back, and nothing chosen yet.)
        worker.tidied = Some(Instant::now());
        worker.turn(&card, &mut |_| {});
        if let Some(h) = &mut lock(&card.heaps)[1][lies.heap] {
            (h.rests, h.no_room) = (None, None);
        }
        let began = Instant::now();
        while card.counts.emptied.load(Relaxed) == 0 && began.elapsed() < Duration::from_secs(5) {
            turns(&mut worker, 1);
        }
        assert_eq!((card.counts.emptied.load(Relaxed), card.counts.heaps.load(Relaxed) - made), (1, 0), "{}", card.line());
        assert_ne!(large.there().expect("a texture").place, lies);
        assert_eq!((gpu.complaints(), card.counts.failed.load(Relaxed)), (Vec::new(), 0));
    }

    #[test]
    fn a_full_card_keeps_one_empty_heap_for_a_moment() {
        let Some(gpu) = Gpu::get() else { return };
        let card = Card::new(&gpu.device).expect("a card");
        card.keep_heaps.store(false, Relaxed);
        let heap = |empty: Option<Instant>, closing: bool| {
            let (heap, beside, ready, born) = card.new_heap(HEAP[1], false).expect("a heap");
            let closing = closing.then(Instant::now);
            let (bytes, stretches, of) = (HEAP[1], Stretches::of(HEAP[1]), BTreeMap::new());
            Some(Heap { heap, bytes, used: 0, stretches, of, empty, closing, rests: None, no_room: None, beside, born, ready })
        };
        let there = || lock(&card.heaps)[1].iter().map(|h| h.as_ref().map(|h| h.closing.is_some())).collect::<Vec<_>>();
        let now = Some(Instant::now());
        lock(&card.heaps)[1] = vec![heap(now, true), heap(now, true)];
        let until = Instant::now() + Duration::from_secs(5);
        while card.came() < 2 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        card.short.store(true, Relaxed);
        Worker::tidy(&card);
        assert_eq!(there(), [Some(false), None], "one stays and may be used again, the other goes");
        Worker::tidy(&card);
        assert_eq!(there(), [Some(false), None]);
        // What only moves together does not go into it, what is new does.
        assert!(card.take(1, 1 << 20, &Weak::new(), Some(Moves::Together)).expect("asked").is_none());
        let place = card.take(1, 1 << 20, &Weak::new(), None).expect("asked").expect("a place").1;
        assert_eq!(place.heap, 0);
        card.give(place);
        // Nobody wanted it for long: it goes as well.
        lock(&card.heaps)[1][0].as_mut().expect("the heap").empty = Instant::now().checked_sub(2 * KEPT);
        Worker::tidy(&card);
        assert_eq!(there(), [None, None]);
        // A card with room lets go what was chosen for it, and keeps the rest for a while.
        card.short.store(false, Relaxed);
        lock(&card.heaps)[1] = vec![heap(now, true), heap(now, false)];
        std::thread::sleep(Duration::from_millis(300));
        Worker::tidy(&card);
        assert_eq!(there(), [None, Some(false)]);
    }
}
