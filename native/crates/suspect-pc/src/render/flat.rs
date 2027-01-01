//! Mesh programs on a card without mesh shaders.
//!
//! The pack made for such a card has the game's mesh programs as compute programs that write what each of their groups hands on to memory
//! (`suspect_shader::emit::flat`). A pipeline of a mesh and a pixel program is two here then: that compute program, the **front**, and one with
//! a vertex program made for the pair, which reads that memory. A draw runs the front, waits for it and draws.
//!
//! Draws that nothing keeps apart (no barrier of the engine's, no dispatch) go together in a **run**, for a wait at each draw is what costs most. A run
//! takes three lists: at the end of the one that was open the card counts the groups of all its draws and gives each its place in the memory; the second
//! has the fronts; the third goes on with the draws, and is the one that is open from then on. So there are two waits a run, however many draws it has.
//! What a front of the run reads was there before the run began, for else there would be a barrier.
//!
//! All runs write to the same memory, for they go one after the other: each begins at its front and waits for the draws of the one before. How many
//! groups a draw has is mostly known to the card alone, so a program of ours gives the memory out there (`shaders/flat_arguments.hlsl`), and lets no more
//! groups through than there is room for: nothing else would stop them from writing on.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock};

use suspect_shader::emit::flat::MEMORY;
use windows::Win32::Graphics::Direct3D12::*;

use super::bindings::Bindings;
use super::desc::Stage;
use super::passes::Pass;
use super::pipelines::Made;
use super::recorder::Open;

/// The register of the memory, which the plan of a pipeline has among the title's root views.
pub(super) const SLOT: u8 = MEMORY;

/// Whether mesh programs run as compute programs in this process.
static ON: AtomicBool = AtomicBool::new(false);
pub(super) fn is_on() -> bool {
    ON.load(Relaxed)
}
pub(super) fn turn_on() {
    ON.store(true, Relaxed);
}

/// What the vertex program reads.
pub(super) static READER_BINDINGS: LazyLock<Arc<Bindings>> = LazyLock::new(|| {
    Arc::new(Bindings {
        stage: Stage::Vertex,
        words: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: vec![SLOT],
        root_uavs: Vec::new(),
        system: false,
        cbvs: Vec::new(),
        raw_srvs: Vec::new(),
        structures: Vec::new(),
        srvs: Vec::new(),
        bundle: 0,
        uavs: Vec::new(),
        samplers: Vec::new(),
        halves: Vec::new(),
        slot_entries: Vec::new(),
    })
});

/// The front of a pipeline: its compute program, and what that writes.
pub(crate) struct Front {
    pub(super) made: Arc<Made>,
    /// The bytes of a group, and the vertices to draw of each.
    pub(super) bytes: u32,
    pub(super) vertices: u32,
}

impl Front {
    /// `sizes`: [`super::pack::Pack::front`].
    pub(super) fn new(made: Arc<Made>, [bytes, vertices]: [u32; 2]) -> Front {
        Front { made, bytes, vertices }
    }
}

/// The front of the memory: a counter for each run of a list, how much of the memory it has given out; then a slot for each draw of the list, with the
/// arguments of its dispatch, where its groups begin, and the arguments of its draw.
const COUNTERS: u32 = 4096;
const SLOT_BYTES: u32 = 32;
const BEGINS_AT: u32 = 12;
const DRAW_AT: u32 = 16;
const DATA: u32 = 256 << 10;
const RUNS: u32 = COUNTERS / 4;
const SLOTS: u32 = (DATA - COUNTERS) / SLOT_BYTES;
/// The memory in all, unless `SUSPECT_NATIVE_FLAT_MB` says otherwise.
const BYTES: u64 = 256 << 20;
/// The most groups D3D12 runs at once.
const MOST: u32 = 65_535;

/// The memory, and our program that gives it out.
pub(super) struct Room {
    memory: ID3D12Resource,
    va: u64,
    bytes: u64,
    counts: Pass,
    /// What the card counts, for the log (`SUSPECT_NATIVE_FLAT_SUMS=1`): in memory of the processor's.
    sums: Option<Sums>,
    pub(super) draws: AtomicU64,
    pub(super) counted: AtomicU64,
    pub(super) runs: AtomicU64,
    /// The most draws a run had.
    pub(super) longest: AtomicU64,
}

/// Words the card adds to and the processor reads: draws without groups, groups, their bytes / 256, the most groups of one draw, draws cut short, the
/// farthest place given out, / 256.
struct Sums {
    _memory: ID3D12Resource,
    va: u64,
    words: *const [std::sync::atomic::AtomicU32; 6],
}

impl Sums {
    fn new(device: &ID3D12Device) -> Option<Sums> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_CUSTOM, CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, MemoryPoolPreference: D3D12_MEMORY_POOL_L0, ..Default::default() };
        let desc = super::space::buffer_desc(4096, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let (mut memory, mut at) = (None::<ID3D12Resource>, std::ptr::null_mut());
        // SAFETY: a plain creation; the memory stays mapped as long as it lives.
        unsafe {
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut memory).ok()?;
            let memory = memory?;
            memory.Map(0, None, Some(&mut at)).ok()?;
            Some(Sums { va: memory.GetGPUVirtualAddress(), words: at.cast(), _memory: memory })
        }
    }

    fn line(&self) -> String {
        // SAFETY: mapped as long as this lives.
        let [none, groups, bytes, most, cut, far] = unsafe { &*self.words }.each_ref().map(|w| w.load(Relaxed));
        format!("; {none} had no groups, the others {groups} with {} MiB, the most of one {most}; the last of a run began at {} MiB at most, {cut} were cut short", bytes >> 12, far >> 12)
    }
}

// SAFETY: D3D12's objects are free-threaded, and the pass is only read.
unsafe impl Sync for Room {}
unsafe impl Send for Room {}

/// Where a list of the engine's is in the front of the memory.
#[derive(Clone, Copy, Default)]
pub(super) struct Place {
    slots: u32,
    runs: u32,
}

/// A draw of a run: what its groups are counted from, and where its arguments go.
struct Asked {
    /// The card's address of the arguments, or how many groups there are.
    groups: Result<u32, u64>,
    vertices: u32,
    bytes: u32,
    slot: u32,
}

/// Draws whose fronts go together. See the module.
pub(super) struct Run {
    /// The list that was open before, at the end of which the groups are counted.
    pub(super) before: Open,
    pub(super) fronts: Open,
    asked: Vec<Asked>,
    /// Which of the engine's list it is.
    number: u32,
    /// The barriers there had been when it began: with one more it is over.
    pub(super) barriers: u64,
}

impl Run {
    pub(super) fn new(room: &Room, before: Open, fronts: Open, place: &mut Place, barriers: u64) -> Run {
        if place.runs == RUNS || place.slots + SLOTS / 8 > SLOTS {
            *place = Place::default();
        }
        let number = place.runs;
        place.runs += 1;
        // (The fronts need the arguments and the places that are written before them.)
        // SAFETY: an open list of ours.
        unsafe {
            super::older::arguments(&fronts.list, &room.memory);
            waits(
                &fronts.list,
                &[
                    [D3D12_BARRIER_SYNC_COMPUTE_SHADING.0, D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0],
                    [D3D12_BARRIER_SYNC_COMPUTE_SHADING.0, D3D12_BARRIER_SYNC_COMPUTE_SHADING.0, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0],
                ],
            )
        };
        Run { before, fronts, asked: Vec::new(), number, barriers }
    }

    /// Whether there is a place for one draw more.
    pub(super) fn has_room(&self, place: &Place) -> bool {
        place.slots < SLOTS
    }
}

impl Room {
    /// The first thing in the list with the draws of a run: what the groups wrote is there.
    ///
    /// # Safety
    /// An open list of ours, which runs behind the fronts'.
    pub(super) unsafe fn wait_for_groups(&self, list: &ID3D12GraphicsCommandList7) {
        // SAFETY: the caller's.
        unsafe {
            // (It stays so until the next run is counted.)
            super::older::buffer(list, &self.memory, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, super::older::COUNTED);
            waits(
                list,
                &[
                    [D3D12_BARRIER_SYNC_COMPUTE_SHADING.0, D3D12_BARRIER_SYNC_VERTEX_SHADING.0, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0, D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0],
                    [D3D12_BARRIER_SYNC_COMPUTE_SHADING.0, D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0],
                ],
            );
        }
    }

    pub(super) fn new(device: &ID3D12Device) -> Result<Room, String> {
        let asked = std::env::var("SUSPECT_NATIVE_FLAT_MB").ok().and_then(|v| v.trim().parse::<u64>().ok());
        let bytes = asked.map_or(BYTES, |mb| mb.clamp(16, 1024) << 20);
        let memory = super::sheet::buffer(device, bytes, D3D12_HEAP_TYPE_DEFAULT)?;
        // SAFETY: a plain question.
        let va = unsafe { memory.GetGPUVirtualAddress() };
        let counts = Pass::with_buffers(device, include_bytes!("../../shaders/flat_arguments.dxil"), 8, 0, 0, [1, 2])?;
        let sums = std::env::var("SUSPECT_NATIVE_FLAT_SUMS").is_ok_and(|v| v.trim() == "1").then(|| Sums::new(device)).flatten();
        tracing::info!("PC renderer: mesh programs run as compute programs, with {} MiB for what they hand on", bytes >> 20);
        Ok(Room { memory, va, bytes, counts, sums, draws: AtomicU64::new(0), counted: AtomicU64::new(0), runs: AtomicU64::new(0), longest: AtomicU64::new(0) })
    }

    /// A place for the next draw of `run`: its slot, and the address its two programs get.
    pub(super) fn take(&self, place: &mut Place) -> (u32, u64) {
        let slot = COUNTERS + place.slots * SLOT_BYTES;
        place.slots += 1;
        (slot, self.va + u64::from(slot + BEGINS_AT))
    }

    /// Has the groups of a draw run, in the list of the fronts: `groups` as the draw says it, or the address of the arguments.
    pub(super) fn run_front(&self, run: &mut Run, signature: &ID3D12CommandSignature, front: &Front, slot: u32, groups: Result<u32, u64>) {
        run.asked.push(Asked { groups: groups.map(|n| n.min(MOST)), vertices: front.vertices, bytes: front.bytes, slot });
        // SAFETY: an open list of ours; arguments of this kind in memory that is there, which are written before the list runs.
        unsafe { run.fronts.list.ExecuteIndirect(signature, 1, &self.memory, u64::from(slot), None, 0) };
        self.draws.fetch_add(1, Relaxed);
        self.counted.fetch_add(u64::from(groups.is_err()), Relaxed);
    }

    /// Draws what the front of the draw at `slot` wrote.
    ///
    /// # Safety
    /// An open list of ours with all the draw wants, behind the run's fronts.
    pub(super) unsafe fn draw(&self, list: &ID3D12GraphicsCommandList7, signature: &ID3D12CommandSignature, slot: u32) {
        // SAFETY: the caller's.
        unsafe { list.ExecuteIndirect(signature, 1, &self.memory, u64::from(slot + DRAW_AT), None, 0) };
    }

    /// The run is over: its groups are counted, in the list before the fronts'. (All else that list was for is recorded.)
    pub(super) fn count(&self, run: &Run) {
        let list = &run.before.list;
        let (signature, pipeline) = self.counts.parts();
        let [compute, unordered] = [D3D12_BARRIER_SYNC_COMPUTE_SHADING.0, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0];
        let room = ((self.bytes - u64::from(DATA)) >> 8) as u32;
        let sum = u32::from(self.sums.is_some());
        self.runs.fetch_add(1, Relaxed);
        self.longest.fetch_max(run.asked.len() as u64, Relaxed);
        // SAFETY: an open list of ours; eight words, and three addresses of memory that is there.
        unsafe {
            // (The draws that read the memory before are over then: it may be written.)
            super::older::buffer(list, &self.memory, super::older::COUNTED, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            waits(
                list,
                &[
                    [D3D12_BARRIER_SYNC_VERTEX_SHADING.0, compute, D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0, unordered],
                    [D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0, compute, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0, unordered],
                ],
            );
            list.SetComputeRootSignature(signature);
            list.SetPipelineState(pipeline);
            list.SetComputeRootShaderResourceView(1, self.va);
            list.SetComputeRootUnorderedAccessView(2, self.va);
            list.SetComputeRootUnorderedAccessView(3, self.sums.as_ref().map_or(self.va, |s| s.va));
            if run.number == 0 {
                let words = [0, 0, 0, 0, COUNTERS, 0, 0, 0];
                list.SetComputeRoot32BitConstants(0, 8, words.as_ptr().cast(), 0);
                list.Dispatch(1, 1, 1);
                waits(list, &[[compute, compute, unordered, unordered]]);
            }
            for asked in &run.asked {
                let words = [asked.vertices, asked.slot, asked.bytes, room, 4 * run.number, asked.groups.unwrap_or(u32::MAX), DATA, sum];
                list.SetComputeRoot32BitConstants(0, 8, words.as_ptr().cast(), 0);
                if let Err(from) = asked.groups {
                    list.SetComputeRootShaderResourceView(1, from);
                }
                list.Dispatch(1, 1, 1);
            }
        }
    }

    pub(super) fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!(
            "mesh programs as compute programs: {} draws, of {} the card counts the groups, in {} runs, the longest of {}{}",
            n(&self.draws),
            n(&self.counted),
            n(&self.runs),
            n(&self.longest),
            self.sums.as_ref().map_or_else(String::new, Sums::line)
        )
    }
}

/// Global barriers: each the stages before and after, and what they did and will do.
///
/// # Safety
/// An open list of ours.
unsafe fn waits(list: &ID3D12GraphicsCommandList7, all: &[[i32; 4]]) {
    let all: Vec<D3D12_GLOBAL_BARRIER> = all
        .iter()
        .map(|&[before, after, was, is]| D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC(before),
            SyncAfter: D3D12_BARRIER_SYNC(after),
            AccessBefore: D3D12_BARRIER_ACCESS(was),
            AccessAfter: D3D12_BARRIER_ACCESS(is),
        })
        .collect();
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: all.len() as u32, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: all.as_ptr() } };
    // SAFETY: the caller's; the barriers live for the call.
    unsafe { super::older::barrier(list, &[group]) };
}
