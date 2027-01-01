//! The card's time of our lists, by what they do (`SUSPECT_NATIVE_PC_RENDER_TIMES`: 1 by programs of dispatches and by targets of draws, 2 by programs of
//! draws too; without it there is no clock, and nothing of it is done). `SUSPECT_NATIVE_PC_RENDER_TIMES_NAMED=<n>`: so many kinds are named.
//! 3 ([`APART`]) is as 1, but a dispatch of another program waits for all before it: each has its own time, and the frame takes longer.
//!
//! A list takes a timestamp of the card's wherever the kind of its work changes, and one at its end. When the card is through with it
//! ([`super::submit`] knows), the time between two of them is added to what the work was. Nothing waits for a timestamp. Work of two kinds that
//! overlaps on the card counts for the later one, and a queue's time holds whatever the other queue's work took from it.
//!
//! Between two lists the graphics queue may stand still. Each list's moment of being handed over is kept, in the card's own time: a pause until then had
//! nothing to do (the processor was late), what is left of it is work that was there and had to wait, for copies, for memory or for the window
//! ([`Clock::pauses`]). What others give the queue between our lists, a generator of pictures for one, looks like a pause too.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

use super::recorder::Open;
use crate::d3d::err;

/// Timestamps of a list at most: what comes behind the last but one counts for the kind before. (With 64, long lists of dispatches gave their second half
/// to one program, and the structures for rays had no line. With 512, 190 of a street's 1,750 dispatches still counted for whichever came last: such a
/// list changes its work more than 700 times.) A report says how many lists had no room.
const MARKS: usize = 2048;
/// Lists that have some, by their number.
const LISTS: usize = 2048;
/// Kinds a report names, on the graphics queue and on the compute queue.
const NAMED: [usize; 2] = [36, 14];

/// The way in which programs of dispatches do not run beside each other, so that the time of each is its own. The frame is slower for it.
pub(crate) const APART: u32 = 3;

/// The end of a list: what goes back to its layout between lists.
pub(crate) const HOME: u64 = 1;
pub(crate) const COPIES: u64 = 2;
pub(crate) const CLEARS: u64 = 3;
pub(crate) const ASIDE: u64 = 4;
pub(crate) const STRUCTURES: u64 = 5;

pub(crate) struct Clock {
    heap: ID3D12QueryHeap,
    answers: ID3D12Resource,
    /// The answers, for the processor.
    seen: usize,
    /// Ticks of a millisecond.
    rate: f64,
    /// A queue to ask how the card's time goes with the processor's, and what it said last.
    queue: ID3D12CommandQueue,
    both: Mutex<Both>,
    /// When each list was handed over, by the processor's count (0: nobody said).
    handed: Vec<AtomicU64>,
    sums: Mutex<Sums>,
    names: Mutex<HashMap<u64, String>>,
}

/// The same moment by the card's count and by the processor's, and ticks of the card's to one of the processor's.
#[derive(Clone, Copy, Default)]
struct Both {
    card: u64,
    processor: u64,
    ticks: f64,
}

impl Both {
    fn on_the_card(&self, processor: u64) -> u64 {
        (self.card as f64 + (processor as f64 - self.processor as f64) * self.ticks).max(0.0) as u64
    }
}

fn processor_now() -> u64 {
    let mut now = 0;
    // SAFETY: a plain question with room for the answer.
    unsafe { QueryPerformanceCounter(&mut now) };
    now as u64
}

/// Of a pause from `last` to `from`, before a list that was handed over at `handed`: how long there was nothing to do, and how long there was.
fn split(last: u64, from: u64, handed: u64) -> (u64, u64) {
    let pause = from.saturating_sub(last);
    let empty = handed.saturating_sub(last).min(pause);
    (empty, pause - empty)
}

/// Pauses of the graphics queue.
#[derive(Default)]
struct Pauses {
    count: u64,
    /// Nothing was there to do; something was, and had to wait.
    empty: u64,
    held: u64,
    /// Both, by the first kind of work after it.
    before: HashMap<u64, (u64, u64)>,
}

/// Since the last report.
#[derive(Default)]
struct Sums {
    pauses: Pauses,
    frames: u64,
    queues: [Queue; 2],
    /// Ticks and stretches of a kind, by queue.
    kinds: HashMap<(usize, u64), (u64, u64)>,
    /// Lists beyond [`LISTS`].
    without: u64,
    /// Lists with more changes of work than [`MARKS`] has room for.
    full: u64,
}

#[derive(Default, Clone, Copy)]
struct Queue {
    first: u64,
    last: u64,
    busy: u64,
    lists: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Clock {
    pub(crate) fn new(device: &ID3D12Device) -> Result<Clock, String> {
        let count = (MARKS * LISTS) as u32;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let desc = super::space::buffer_desc(u64::from(count) * 8, D3D12_RESOURCE_FLAG_NONE);
        // SAFETY: plain creations; the descriptions live for the calls. The buffer stays mapped as long as it lives.
        unsafe {
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).map_err(err("a queue to ask"))?;
            let rate = queue.GetTimestampFrequency().map_err(err("the card's clock"))? as f64 / 1000.0;
            let mut marks: Option<ID3D12QueryHeap> = None;
            let of = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: count, NodeMask: 0 };
            device.CreateQueryHeap(&of, &mut marks).map_err(err("timestamps"))?;
            let mut answers: Option<ID3D12Resource> = None;
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut answers)
                .map_err(err("room for timestamps"))?;
            let (heap, answers) = (marks.ok_or("no timestamps")?, answers.ok_or("no room for timestamps")?);
            let mut seen = std::ptr::null_mut();
            answers.Map(0, None, Some(&mut seen)).map_err(err("timestamps for the processor"))?;
            let handed = std::iter::repeat_with(AtomicU64::default).take(LISTS).collect();
            let clock = Clock { heap, answers, seen: seen as usize, rate, queue, both: Mutex::default(), handed, sums: Mutex::default(), names: Mutex::default() };
            clock.compare();
            Ok(clock)
        }
    }

    /// Asks anew how the two counts go together: they drift apart.
    fn compare(&self) {
        let (mut card, mut processor, mut a_second) = (0, 0, 0);
        // SAFETY: plain questions with room for the answers.
        let known = unsafe { QueryPerformanceFrequency(&mut a_second) != 0 && self.queue.GetClockCalibration(&mut card, &mut processor).is_ok() };
        if known && a_second > 0 {
            *lock(&self.both) = Both { card, processor, ticks: self.rate * 1000.0 / a_second as f64 };
        }
    }

    /// List `number` goes to the card now.
    pub(crate) fn handed(&self, number: usize) {
        if let Some(at) = self.handed.get(number) {
            at.store(processor_now(), Relaxed);
        }
    }

    /// What is recorded from here on is work of this kind; `name` says what that is, the first time.
    pub(crate) fn mark(&self, open: &mut Open, kind: u64, name: impl FnOnce() -> String) {
        if open.number >= LISTS || open.marks.len() >= MARKS - 1 || open.marks.last() == Some(&kind) {
            return;
        }
        // SAFETY: a list that is open; a place of its own in the heap.
        unsafe { open.list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, (open.number * MARKS + open.marks.len()) as u32) };
        open.marks.push(kind);
        lock(&self.names).entry(kind).or_insert_with(name);
    }

    /// The list is closed next.
    pub(crate) fn close(&self, open: &mut Open) {
        if open.marks.is_empty() {
            return;
        }
        let first = (open.number * MARKS) as u32;
        let count = open.marks.len() as u32;
        // SAFETY: as above; the answers have a place for each.
        unsafe {
            open.list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first + count);
            open.list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first, count + 1, &self.answers, u64::from(first) * 8);
        }
    }

    /// The card is through with list `number`, which ran on `queue` behind those that were told of before.
    pub(crate) fn landed(&self, queue: usize, number: usize, marks: &[u64]) {
        let mut s = lock(&self.sums);
        if number >= LISTS || marks.is_empty() {
            s.without += 1;
            return;
        }
        // SAFETY: the answers of this list, which the card has written: its list is through, and is not used again before this call is.
        let at = unsafe { std::slice::from_raw_parts((self.seen as *const u64).add(number * MARKS), marks.len() + 1) };
        s.full += u64::from(marks.len() >= MARKS - 1);
        for (i, &kind) in marks.iter().enumerate() {
            let k = s.kinds.entry((queue, kind)).or_default();
            k.0 += at[i + 1].saturating_sub(at[i]);
            k.1 += 1;
        }
        let (from, to) = (at[0], at[marks.len()]);
        let (lists, last) = (s.queues[queue].lists, s.queues[queue].last);
        let handed = self.handed[number].swap(0, Relaxed);
        if queue == 0 && lists > 0 && from > last && handed > 0 {
            let (empty, held) = split(last, from, lock(&self.both).on_the_card(handed));
            let p = &mut s.pauses;
            (p.count, p.empty, p.held) = (p.count + 1, p.empty + empty, p.held + held);
            let b = p.before.entry(marks[0]).or_default();
            *b = (b.0 + empty, b.1 + held);
        }
        let q = &mut s.queues[queue];
        if q.lists == 0 {
            (q.first, q.last) = (from, from);
        }
        q.lists += 1;
        q.busy += to.saturating_sub(from.max(q.last));
        q.last = q.last.max(to);
    }

    pub(crate) fn frame(&self) {
        lock(&self.sums).frames += 1;
    }

    /// The pauses of the graphics queue, per frame.
    fn pauses(&self, p: &Pauses, frames: f64, names: &HashMap<u64, String>) -> String {
        let ms = |ticks: u64| ticks as f64 / self.rate / frames;
        let mut text = format!(
            "the graphics queue stood still {:.2} ms a frame in {:.1} pauses: {:.2} ms with nothing to do, {:.2} ms with lists there that had to wait; before",
            ms(p.empty + p.held),
            p.count as f64 / frames,
            ms(p.empty),
            ms(p.held)
        );
        let mut before: Vec<_> = p.before.iter().collect();
        before.sort_by_key(|(_, (empty, held))| std::cmp::Reverse(empty + held));
        for (kind, &(empty, held)) in before.into_iter().take(8) {
            text.push_str(&format!(" | {:.2} + {:.2} ms {}", ms(empty), ms(held), names.get(kind).map_or("?", |n| n.as_str())));
        }
        text
    }

    /// The time since the last report, per frame.
    pub(crate) fn line(&self) -> [String; 2] {
        let s = std::mem::take(&mut *lock(&self.sums));
        self.compare();
        let names = lock(&self.names);
        let frames = s.frames.max(1) as f64;
        let ms = |ticks: u64| ticks as f64 / self.rate / frames;
        let mut text = format!("the card's time per frame over {} frames ({} lists had no clock, {} no room for all their work):", s.frames, s.without, s.full);
        for (n, q) in s.queues.iter().enumerate() {
            let mut kinds: Vec<(u64, u64, u64)> = s.kinds.iter().filter(|((of, _), _)| *of == n).map(|((_, k), (t, c))| (*t, *c, *k)).collect();
            kinds.sort_by_key(|k| std::cmp::Reverse(k.0));
            let shown = kinds.len().min(named(n));
            text.push_str(&format!(
                " the {} queue worked {:.2} ms of {:.2} in {:.0} lists, {:.2} ms of it in {} kinds more than these:",
                ["graphics", "compute"][n],
                ms(q.busy),
                ms(q.last - q.first),
                q.lists as f64 / frames,
                ms(kinds[shown..].iter().map(|k| k.0).sum()),
                kinds.len() - shown,
            ));
            for (ticks, count, kind) in &kinds[..shown] {
                let name = names.get(kind).map_or("?", |n| n.as_str());
                text.push_str(&format!(" | {:.3} ms ({:.1}x) {name}", ms(*ticks), *count as f64 / frames));
            }
            text.push(';');
        }
        [text, self.pauses(&s.pauses, frames, &names)]
    }
}

// SAFETY: D3D12 objects are free-threaded; a list's place among the answers is its own.
unsafe impl Send for Clock {}
// SAFETY: as above.
unsafe impl Sync for Clock {}

static CLOCK: OnceLock<Option<Clock>> = OnceLock::new();

/// 0: no clock is wanted.
pub(crate) fn wanted() -> u32 {
    static WANTED: OnceLock<u32> = OnceLock::new();
    *WANTED.get_or_init(|| std::env::var("SUSPECT_NATIVE_PC_RENDER_TIMES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// Kinds a report names of a queue.
fn named(queue: usize) -> usize {
    static ALL: OnceLock<Option<usize>> = OnceLock::new();
    ALL.get_or_init(|| std::env::var("SUSPECT_NATIVE_PC_RENDER_TIMES_NAMED").ok()?.trim().parse().ok()).unwrap_or(NAMED[queue])
}

/// Starts the clock, if one is wanted.
pub(crate) fn start(device: &ID3D12Device) {
    CLOCK.get_or_init(|| {
        if wanted() == 0 {
            return None;
        }
        Clock::new(device).inspect_err(|why| tracing::warn!(why, "PC renderer: no clock of the card's")).ok()
    });
}

/// The clock, if it runs.
#[inline]
pub(crate) fn running() -> Option<&'static Clock> {
    CLOCK.get()?.as_ref()
}

#[cfg(test)]
mod tests {
    use super::super::testgpu::Gpu;
    use super::*;
    use windows::core::Interface;

    #[test]
    fn a_pause_is_the_processors_until_the_list_is_handed_over() {
        // Handed over while the one before still ran: it waited for something else.
        assert_eq!(split(100, 150, 40), (0, 50));
        // In the middle of the pause, and as it ended (the two clocks are not quite the same, and it may look later than that).
        assert_eq!([split(100, 150, 130), split(100, 150, 150), split(100, 150, 170)], [(30, 20), (50, 0), (50, 0)]);
        assert_eq!(split(100, 90, 95), (0, 0));
        let both = Both { card: 5000, processor: 200, ticks: 10.0 };
        assert_eq!([both.on_the_card(200), both.on_the_card(203), both.on_the_card(190)], [5000, 5030, 4900]);
    }

    /// Two lists, and the second is handed over long after the card was through with the first.
    #[test]
    fn a_card_that_waits_for_the_processor_has_nothing_to_do() {
        let Some(gpu) = Gpu::get() else { return };
        let clock = Clock::new(&gpu.device).expect("a clock");
        for number in [2usize, 5] {
            let mut marks = Vec::new();
            gpu.run(|list| {
                let mut open = Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new() };
                clock.mark(&mut open, 11, || "nothing much".into());
                clock.close(&mut open);
                marks = open.marks;
                std::thread::sleep(std::time::Duration::from_millis(40));
                clock.handed(number);
            });
            clock.landed(0, number, &marks);
        }
        clock.frame();
        {
            let s = lock(&clock.sums);
            let (empty, held) = (s.pauses.empty as f64 / clock.rate, s.pauses.held as f64 / clock.rate);
            assert_eq!(s.pauses.count, 1);
            assert!(empty > 30.0 && held < empty / 2.0, "{empty} ms with nothing to do, {held} ms held");
        }
        let [_, pauses] = clock.line();
        assert!(pauses.contains("in 1.0 pauses") && pauses.contains("ms nothing much"), "{pauses}");
    }

    /// Lists with work of two kinds: each has its time, the queue's is no more than from the first list's beginning to the last one's end, and a report
    /// begins anew.
    #[test]
    fn a_list_says_how_long_the_card_took_for_each_kind_of_work() {
        let Some(gpu) = Gpu::get() else { return };
        let clock = Clock::new(&gpu.device).expect("a clock");
        let bytes = 32 << 20;
        let made = |n: u8| super::super::testgpu::committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, [D3D12_RESOURCE_FLAG_NONE; 2][usize::from(n)]);
        let (from, to) = (made(0), made(1));
        for number in [3usize, 7] {
            let mut marks = Vec::new();
            gpu.run(|list| {
                let mut open = Open { list: list.cast().unwrap(), number, name: 0, marks: Vec::new(), crumbs: Vec::new() };
                clock.mark(&mut open, 11, || "a large copy".into());
                // SAFETY: buffers of this size; nobody else uses them.
                unsafe { open.list.CopyBufferRegion(&to, 0, &from, 0, bytes) };
                clock.mark(&mut open, 11, || unreachable!("it is the same kind"));
                clock.mark(&mut open, 12, || "a small one".into());
                // SAFETY: as above.
                unsafe { open.list.CopyBufferRegion(&to, 0, &from, 0, 256) };
                clock.close(&mut open);
                marks = open.marks;
            });
            assert_eq!(marks, [11, 12]);
            clock.landed(0, number, &marks);
        }
        clock.landed(1, LISTS, &[11]);
        assert_eq!(lock(&clock.sums).full, 0);
        clock.landed(1, 9, &[13; MARKS - 1]);
        assert_eq!(std::mem::take(&mut lock(&clock.sums).full), 1);
        (0..2).for_each(|_| clock.frame());
        {
            let s = lock(&clock.sums);
            let (large, small, q) = (s.kinds[&(0, 11)], s.kinds[&(0, 12)], s.queues[0]);
            assert_eq!((large.1, small.1, q.lists, s.without), (2, 2, 2, 1));
            assert!(large.0 > small.0, "{large:?} {small:?}");
            assert!(q.busy >= large.0 && q.busy <= q.last - q.first, "{} of {}", q.busy, q.last - q.first);
        }
        let [line, _] = clock.line();
        assert!(line.contains("over 2 frames") && line.contains("a large copy") && line.contains("a small one"), "{line}");
        assert!(clock.line()[0].contains("over 0 frames") && lock(&clock.sums).kinds.is_empty());
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}
