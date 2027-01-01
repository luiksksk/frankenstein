//! Cards whose driver has no enhanced barriers (`docs/PC_RENDER.md`, "Older cards"): the RX 400 and 500, the Vega and those of their time inside a
//! processor. AMD's driver never got them there (`EnhancedBarriersSupported` is 0 on a Radeon RX Vega of a 5600GT, driver 31.0.12027), and without
//! this such a card was refused before the game began.
//!
//! What the renderer says stays as it is, and is put into the older words here, one for one:
//!
//! * **Textures.** A texture of ours is only ever in one of a few layouts, says each time which one it leaves, and is at home (`COMMON`) at both ends of
//!   a list ([`super::layouts`]). Each of these layouts is one of the older states ([`state`]), so the state it leaves is always the one it has.
//!   Home may be read by shaders and copied from and into without a word, in the old model as in the new (it is promoted by itself).
//! * **Memory.** "Whatever was written is seen by whatever comes" is two barriers that name no resource: one for what shaders wrote, and one that says
//!   any memory may from here on be used as another thing, for which a driver empties all its caches and waits. (Windows of the engine's memory are
//!   read and written by everything in one list, which no state of a buffer's could say.) This costs more than the new kind, and is never too little.
//!
//! Textures that show as formats of another kind are made without a kind there (`RelaxedFormatCastingSupported` is 0, too).
//!
//! `SUSPECT_NATIVE_OLDER_BARRIERS=1` takes this way on any card, to try it; `0` never does.
use std::mem::ManuallyDrop;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::{Interface, Result};

/// The card that draws has the new barriers not.
static ITS_CARD: AtomicBool = AtomicBool::new(false);

/// What the player says of it.
fn said() -> Option<bool> {
    static SAID: OnceLock<Option<bool>> = OnceLock::new();
    *SAID.get_or_init(|| match std::env::var("SUSPECT_NATIVE_OLDER_BARRIERS").ok()?.trim() {
        "0" | "off" => Some(false),
        "1" | "on" => Some(true),
        _ => None,
    })
}

/// The renderer draws with a card that has enhanced barriers or not.
pub(super) fn drawn_with(enhanced: bool) {
    ITS_CARD.store(!enhanced, Relaxed);
}

/// The same, asked of the device itself (tests).
#[cfg(test)]
pub(super) fn look(device: &ID3D12Device) {
    let mut said = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
    // SAFETY: a plain query with the structure it is for.
    let known = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS12, (&raw mut said).cast(), size_of_val(&said) as u32) }.is_ok();
    drawn_with(known && said.EnhancedBarriersSupported.as_bool());
}

/// The older words are used.
pub(super) fn on() -> bool {
    said().unwrap_or_else(|| ITS_CARD.load(Relaxed))
}

/// The older state that is a layout of ours.
fn state(layout: D3D12_BARRIER_LAYOUT) -> D3D12_RESOURCE_STATES {
    const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE;
    match layout {
        D3D12_BARRIER_LAYOUT_RENDER_TARGET => D3D12_RESOURCE_STATE_RENDER_TARGET,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS | D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_UNORDERED_ACCESS | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_UNORDERED_ACCESS => {
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS
        }
        D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE => D3D12_RESOURCE_STATE_DEPTH_WRITE,
        // (For a depth that is tested while shaders read it: [`super::layouts::Layout::DepthRead`]. Nothing else of ours is in it.)
        D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_READ | D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ => D3D12_RESOURCE_STATE_DEPTH_READ | READ,
        D3D12_BARRIER_LAYOUT_SHADER_RESOURCE | D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_SHADER_RESOURCE => READ,
        D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_SHADER_RESOURCE => D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
        D3D12_BARRIER_LAYOUT_GENERIC_READ | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_GENERIC_READ => READ | D3D12_RESOURCE_STATE_COPY_SOURCE,
        D3D12_BARRIER_LAYOUT_COPY_SOURCE | D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_SOURCE | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_SOURCE => {
            D3D12_RESOURCE_STATE_COPY_SOURCE
        }
        D3D12_BARRIER_LAYOUT_COPY_DEST | D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_DEST | D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_DEST => D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_BARRIER_LAYOUT_RESOLVE_SOURCE => D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
        D3D12_BARRIER_LAYOUT_RESOLVE_DEST => D3D12_RESOURCE_STATE_RESOLVE_DEST,
        // (Home; what is shown on the screen is the same state. One without a layout was made at home.)
        _ => D3D12_RESOURCE_STATE_COMMON,
    }
}

/// `resource`: nought for all there are.
fn written(resource: usize) -> D3D12_RESOURCE_BARRIER {
    // SAFETY: a pointer that is only lent, as the types of these barriers hold it.
    let resource = unsafe { std::mem::transmute::<usize, ManuallyDrop<Option<ID3D12Resource>>>(resource) };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 { UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER { pResource: resource }) },
    }
}

/// Any memory may be used as another thing from here on.
fn anything() -> D3D12_RESOURCE_BARRIER {
    let none = || ManuallyDrop::new(None);
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Aliasing: ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER { pResourceBefore: none(), pResourceAfter: none() }),
        },
    }
}

fn change(resource: usize, part: u32, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
    // SAFETY: as in [`written`].
    let resource = unsafe { std::mem::transmute::<usize, ManuallyDrop<Option<ID3D12Resource>>>(resource) };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER { pResource: resource, Subresource: part, StateBefore: before, StateAfter: after }),
        },
    }
}

/// The numbers of the subresources of a range, in a texture of `mips` levels and `slices` slices.
fn numbers(r: &D3D12_BARRIER_SUBRESOURCE_RANGE, [mips, slices]: [u32; 2]) -> impl Iterator<Item = u32> {
    let run = |first: u32, count: u32| first..first + count.max(1);
    let (levels, rows) = (run(r.IndexOrFirstMipLevel, r.NumMipLevels), run(r.FirstArraySlice, r.NumArraySlices));
    run(r.FirstPlane, r.NumPlanes).flat_map(move |p| {
        let levels = levels.clone();
        rows.clone().flat_map(move |s| levels.clone().map(move |m| m + mips * (s + slices * p)))
    })
}

/// Puts one texture's barrier into the older words. `shape`: its levels and slices, asked only where a part is meant.
fn turned(b: &D3D12_TEXTURE_BARRIER, shape: impl FnOnce() -> [u32; 2], to: &mut Vec<D3D12_RESOURCE_BARRIER>) {
    // SAFETY: a pointer that is only lent.
    let resource = unsafe { std::mem::transmute_copy::<_, usize>(&b.pResource) };
    let (before, after) = (state(b.LayoutBefore), state(b.LayoutAfter));
    if before == after {
        // (Written by shaders before and after; or it stays where nothing writes.)
        if before == D3D12_RESOURCE_STATE_UNORDERED_ACCESS {
            to.push(written(resource));
        }
        return;
    }
    let r = &b.Subresources;
    if r.NumMipLevels == 0 {
        // (Its number, or `u32::MAX` for all of them: the same in both.)
        to.push(change(resource, r.IndexOrFirstMipLevel, before, after));
    } else {
        to.extend(numbers(r, shape()).map(|part| change(resource, part, before, after)));
    }
}

/// Whether shaders' writes wait for shaders' writes and nothing else does. The older words have one that says just that (`UAV`); whatever is read in
/// another way than it was written, or is none of a shader's, takes the one that empties every cache as well.
fn between_writers(waits: &[D3D12_GLOBAL_BARRIER]) -> bool {
    waits.iter().all(|w| [w.AccessBefore, w.AccessAfter] == [D3D12_BARRIER_ACCESS_UNORDERED_ACCESS; 2])
}

/// `ID3D12GraphicsCommandList7::Barrier`, on any card.
///
/// # Safety
/// As that: an open list, groups whose barriers live for the call, resources that live until the list has run.
pub(super) unsafe fn barrier(list: &ID3D12GraphicsCommandList7, groups: &[D3D12_BARRIER_GROUP]) {
    if !on() {
        // SAFETY: the caller's.
        return unsafe { list.Barrier(groups) };
    }
    let mut all = Vec::with_capacity(8);
    let mut memory: &[D3D12_GLOBAL_BARRIER] = &[];
    for g in groups {
        if g.Type != D3D12_BARRIER_TYPE_TEXTURE {
            // SAFETY: the caller's: so many of them stand there (all that are not of textures are for all memory: `layouts.rs`).
            memory = unsafe { std::slice::from_raw_parts(g.Anonymous.pGlobalBarriers, g.NumBarriers as usize) };
            continue;
        }
        // SAFETY: the caller's: so many of them stand there.
        let these = unsafe { std::slice::from_raw_parts(g.Anonymous.pTextureBarriers, g.NumBarriers as usize) };
        for b in these {
            let shape = || {
                // SAFETY: a texture that is there, asked what it is.
                let d = unsafe { b.pResource.as_ref().map(|r| r.GetDesc()) }.unwrap_or_default();
                [u32::from(d.MipLevels).max(1), if d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D { 1 } else { u32::from(d.DepthOrArraySize).max(1) }]
            };
            turned(b, shape, &mut all);
        }
    }
    if !memory.is_empty() {
        // (In front: what comes may already use what a change of a texture's makes ready.)
        all.splice(0..0, std::iter::once(written(0)).chain((!(super::waits::exact() && between_writers(memory))).then(anything)));
    }
    if !all.is_empty() {
        // SAFETY: the caller's.
        unsafe { list.ResourceBarrier(&all) };
    }
}

/// What a buffer is while the card takes the arguments of draws and dispatches from it, and shaders read it.
pub(super) const COUNTED: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT.0 | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0);

/// With the older words: a buffer goes from one use to another, by its name. ([`barrier`]'s wait for all memory names none, and is between shaders.)
///
/// # Safety
/// As [`barrier`].
pub(super) unsafe fn buffer(list: &ID3D12GraphicsCommandList7, buffer: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) {
    if on() {
        // SAFETY: a pointer that is only lent; the caller's.
        unsafe { list.ResourceBarrier(&[change(std::mem::transmute_copy::<_, usize>(buffer), D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, before, after)]) };
    }
}

/// With the older words: the arguments that shaders wrote into this buffer are there for `ExecuteIndirect`, and shaders may go on writing beside them.
///
/// The cards these words are for take them from memory itself and not by way of the cache shaders write to (AMD's of the RX 400 and 500; Mesa's
/// `si_state_draw.cpp` says the same of them). Without this they drew with the numbers that lay there before: triangles across the whole picture on a
/// player's RX 570, and none on cards whose arguments come by way of that cache.
///
/// # Safety
/// As [`barrier`].
pub(super) unsafe fn arguments(list: &ID3D12GraphicsCommandList7, of: &ID3D12Resource) {
    // SAFETY: the caller's.
    unsafe {
        buffer(list, of, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, COUNTED);
        buffer(list, of, COUNTED, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    }
}

/// A texture with memory of its own, at home, that shows as `casts` besides its own format.
///
/// # Safety
/// The descriptions are what `ID3D12Device10::CreateCommittedResource3` takes.
pub(super) unsafe fn committed(device: &ID3D12Device10, heap: &D3D12_HEAP_PROPERTIES, desc: &D3D12_RESOURCE_DESC1, casts: &[DXGI_FORMAT]) -> Result<Option<ID3D12Resource>> {
    // SAFETY: the caller's.
    unsafe { committed_in(device, heap, desc, casts, D3D12_BARRIER_LAYOUT_COMMON) }
}

/// The same in a layout of the newer barriers (the older ones know `COMMON` alone).
///
/// # Safety
/// See [`committed`].
pub(super) unsafe fn committed_in(
    device: &ID3D12Device10,
    heap: &D3D12_HEAP_PROPERTIES,
    desc: &D3D12_RESOURCE_DESC1,
    casts: &[DXGI_FORMAT],
    layout: D3D12_BARRIER_LAYOUT,
) -> Result<Option<ID3D12Resource>> {
    let mut made = None;
    // SAFETY: the caller's.
    unsafe {
        if !on() {
            let casts = (!casts.is_empty()).then_some(casts);
            device.CreateCommittedResource3(heap, D3D12_HEAP_FLAG_NONE, desc, layout, None, None, casts, &mut made)?;
        } else {
            let desc = without_a_kind(desc, casts);
            device.cast::<ID3D12Device8>()?.CreateCommittedResource2(heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, None, &mut made)?;
        }
    }
    Ok(made)
}

/// The same in a heap that is there.
///
/// # Safety
/// The place is free and large enough.
pub(super) unsafe fn placed(device: &ID3D12Device10, heap: &ID3D12Heap, at: u64, desc: &D3D12_RESOURCE_DESC1, casts: &[DXGI_FORMAT]) -> Result<Option<ID3D12Resource>> {
    let mut made = None;
    // SAFETY: the caller's.
    unsafe {
        if !on() {
            let casts = (!casts.is_empty()).then_some(casts);
            device.CreatePlacedResource2(heap, at, desc, D3D12_BARRIER_LAYOUT_COMMON, None, casts, &mut made)?;
        } else {
            let desc = without_a_kind(desc, casts);
            device.cast::<ID3D12Device8>()?.CreatePlacedResource1(heap, at, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)?;
        }
    }
    Ok(made)
}

/// What shows as other formats is made without a kind: it shows as all of its family then.
pub(super) fn without_a_kind(desc: &D3D12_RESOURCE_DESC1, casts: &[DXGI_FORMAT]) -> D3D12_RESOURCE_DESC1 {
    let format = if casts.is_empty() { desc.Format } else { DXGI_FORMAT(super::decode::family(desc.Format.0 as u32) as i32) };
    D3D12_RESOURCE_DESC1 { Format: format, ..*desc }
}

/// The format of rows that are copied into or out of a texture of format `format`. (Alpha alone is a family of its own to copies too: with a texture without
/// a kind the whole list is refused.)
pub(super) fn of_rows(format: DXGI_FORMAT) -> DXGI_FORMAT {
    if on() && format == DXGI_FORMAT(65) { DXGI_FORMAT(61) } else { format }
}

/// In a list of a queue that only copies: these parts of a texture, which copies wrote, are at home again, so that the next copy may read or write them.
/// (Such a queue takes no other barrier of the older kind but changes between copies' own states.)
///
/// # Safety
/// As [`barrier`]; each part was written in this list and stands there once.
pub(super) unsafe fn copied(list: &ID3D12GraphicsCommandList7, texture: &ID3D12Resource, parts: &[u32]) {
    // SAFETY: a pointer that is only lent.
    let resource = unsafe { std::mem::transmute_copy::<_, usize>(texture) };
    let all: Vec<_> = parts.iter().map(|&p| change(resource, p, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON)).collect();
    if !all.is_empty() {
        // SAFETY: the caller's.
        unsafe { list.ResourceBarrier(&all) };
    }
}

/// Alpha alone (`A8_UNORM`) is no format of the family to a texture without a kind: a view as it takes the device down. The same bits show as red there, and
/// a view's words for shaders to read put them where alpha is. `reads`: the words are such ones.
pub(super) fn alpha_alone(w: &mut [u32], reads: bool) {
    const ALPHA: u32 = 65;
    const RED: u32 = 61;
    if !on() || w[0] != ALPHA {
        return;
    }
    w[0] = RED;
    if reads {
        // (Of red, green, blue and alpha: nought, nought, nought and red. Nought and one stay.)
        let of = |n: u32| [4, 4, 4, 0, 4, 5, 6, 7][(w[2] >> (3 * n) & 7) as usize] << (3 * n);
        w[2] = w[2] & !0xfff | of(0) | of(1) | of(2) | of(3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(before: D3D12_BARRIER_LAYOUT, after: D3D12_BARRIER_LAYOUT, r: D3D12_BARRIER_SUBRESOURCE_RANGE) -> Vec<[u32; 4]> {
        let b = D3D12_TEXTURE_BARRIER { LayoutBefore: before, LayoutAfter: after, Subresources: r, ..Default::default() };
        let mut all = Vec::new();
        turned(&b, || [4, 3], &mut all);
        all.iter()
            .map(|b| match b.Type {
                // SAFETY: the kind says which it is.
                D3D12_RESOURCE_BARRIER_TYPE_TRANSITION => {
                    let t = unsafe { &b.Anonymous.Transition };
                    [0, t.Subresource, t.StateBefore.0 as u32, t.StateAfter.0 as u32]
                }
                kind => [kind.0 as u32, 0, 0, 0],
            })
            .collect()
    }

    #[test]
    fn a_layout_is_one_state_and_the_way_back_leaves_the_state_it_came_to() {
        const WHOLE: D3D12_BARRIER_SUBRESOURCE_RANGE =
            D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, NumMipLevels: 0, FirstArraySlice: 0, NumArraySlices: 0, FirstPlane: 0, NumPlanes: 0 };
        let home = D3D12_BARRIER_LAYOUT_COMMON;
        let others = [
            (D3D12_BARRIER_LAYOUT_RENDER_TARGET, 0x4),
            (D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS, 0x8),
            (D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE, 0x10),
            (D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ, 0x20 | 0x40 | 0x80),
        ];
        for (layout, bits) in others {
            assert_eq!(one(home, layout, WHOLE), [[0, u32::MAX, 0, bits]]);
            assert_eq!(one(layout, home, WHOLE), [[0, u32::MAX, bits, 0]]);
        }
        // Written and written again is a wait; read and read again is nothing; the screen's is home.
        let uav = D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS;
        assert_eq!(one(uav, uav, WHOLE), [[D3D12_RESOURCE_BARRIER_TYPE_UAV.0 as u32, 0, 0, 0]]);
        assert!(one(home, home, WHOLE).is_empty() && one(home, D3D12_BARRIER_LAYOUT_PRESENT, WHOLE).is_empty());
    }

    #[test]
    fn only_writes_that_wait_for_writes_leave_the_caches_alone() {
        const UAV: D3D12_BARRIER_ACCESS = D3D12_BARRIER_ACCESS_UNORDERED_ACCESS;
        const READ: D3D12_BARRIER_ACCESS = D3D12_BARRIER_ACCESS(D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0 | D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0);
        let wait = |before, after| D3D12_GLOBAL_BARRIER { AccessBefore: before, AccessAfter: after, ..Default::default() };
        assert!(between_writers(&[wait(UAV, UAV)]));
        assert!(!between_writers(&[wait(UAV, READ)]) && !between_writers(&[wait(READ, UAV)]));
        assert!(!between_writers(&[wait(UAV, UAV), wait(UAV, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT)]));
        assert!(!between_writers(&super::super::waits::EVERYTHING));
    }

    #[test]
    fn a_part_is_told_subresource_by_subresource() {
        let part = |mip, mips, slice, slices, plane, planes| D3D12_BARRIER_SUBRESOURCE_RANGE {
            IndexOrFirstMipLevel: mip,
            NumMipLevels: mips,
            FirstArraySlice: slice,
            NumArraySlices: slices,
            FirstPlane: plane,
            NumPlanes: planes,
        };
        let of = |r| one(D3D12_BARRIER_LAYOUT_COMMON, D3D12_BARRIER_LAYOUT_RENDER_TARGET, r).iter().map(|b| b[1]).collect::<Vec<_>>();
        assert_eq!(of(part(1, 2, 1, 2, 0, 1)), [5, 6, 9, 10]);
        assert_eq!(of(part(3, 1, 2, 1, 1, 1)), [3 + 4 * (2 + 3)]);
        assert_eq!(of(part(0, 1, 0, 1, 0, 2)), [0, 12]);
        assert_eq!(of(part(7, 0, 0, 0, 0, 0)), [7]);
    }
}
