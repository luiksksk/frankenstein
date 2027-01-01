//! Mesh programs for cards without mesh shaders.
//!
//! Such a program is made a compute program with the same groups: what each group hands on it writes to memory of the renderer's, at its own place
//! there ([`Layout`]), and a vertex program made here ([`reader`]) reads it for the pixel program: three vertices for each primitive a group may
//! have, one instance for each group. The compute program says in a part of its container what lies where. The address both programs get is that of a
//! word which says how many bytes behind it the groups begin.
//!
//! The idea is that of VODKA Legacy (GPL-3.0-or-later), whose vertex program finds a pixel program's values as this one does.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::bitcode::{Attr, Bin, Cast, Term, V, flat::CULLED, pred};
use super::container::SigElement;
use super::shader::{Mesh, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC, u32_at};

/// The register of the groups' memory in space 1: `u127` for the compute program, `t127` for the vertex program. (The title's root parameters are
/// far below it, what is taken out of its tables above.)
pub const MEMORY: u8 = 127;
/// The part of the container the layout stands in: the one that is anybody's own.
const PART: [u8; 4] = *b"PRIV";
const TAG: &[u8; 8] = b"FLATMSH2";
/// The bits of a word that name one corner's vertex.
const CORNER: u32 = 0x3ff;

static ON: AtomicBool = AtomicBool::new(false);

/// Whether mesh programs are made for cards without mesh shaders, in the whole process.
pub fn set_flat_meshes(on: bool) {
    ON.store(on, Relaxed);
}

pub fn flat_meshes() -> bool {
    ON.load(Relaxed)
}

static CORNERS: AtomicBool = AtomicBool::new(false);

/// Whether pixel programs take the barycentrics and what the corners have from [`reader`]'s program, for cards that have no barycentrics either.
/// It draws every triangle with three vertices of its own, so it can hand on a one at one corner and noughts at the others: what the card makes of
/// that in between are the weights.
pub fn set_corners_handed_on(on: bool) {
    CORNERS.store(on, Relaxed);
}

pub(super) fn corners_handed_on() -> bool {
    CORNERS.load(Relaxed)
}

/// What a pixel program calls the weights of the three corners.
pub(super) const WEIGHTS: &str = "CORNER_WEIGHTS";

/// What it calls the value `name` of the second or third corner.
pub(super) fn at_corner(name: &str, corner: u8) -> String {
    format!("CORNER{corner}_{name}")
}

/// What a pixel program takes by `e`: none, the weights of the corners; else the value, and of which corner if it is not its own.
pub(super) fn taken_of(e: &SigElement) -> Option<(SigElement, Option<u32>)> {
    if e.kind != 0 || e.name.eq_ignore_ascii_case(WEIGHTS) {
        return (e.kind != 0).then(|| (e.clone(), None));
    }
    let corner = (1..3).find(|&k| e.name.get(..8).is_some_and(|n| n.eq_ignore_ascii_case(&at_corner("", k))));
    Some(corner.map_or_else(|| (e.clone(), None), |k| (SigElement { name: e.name[8..].into(), ..e.clone() }, Some(k.into()))))
}

/// A value a group hands on for each vertex or primitive.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Handed {
    name: String,
    index: u32,
    kind: u8,
    comp: u8,
    cols: u8,
    /// The components the program writes. (Of the others the memory still holds what another draw had there: the vertex program says 0.)
    usage: u8,
    /// Its first word in the record.
    word: u32,
}

/// What a group of a mesh program writes: a word for each primitive (its three vertices, or [`CULLED`]), a record for each vertex, a record for each
/// primitive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub max_vertices: u32,
    pub max_primitives: u32,
    vertex_words: u32,
    prim_words: u32,
    /// A primitive with a corner that is no number is left out by the vertex program: some of AMD's cards never come back from one.
    wary: bool,
    vertex: Vec<Handed>,
    prims: Vec<Handed>,
}

impl Layout {
    pub(super) fn new(mesh: Mesh, outputs: &[SigElement], prims: &[SigElement]) -> Self {
        let place = |all: &[SigElement]| {
            let mut word = 0;
            let of = |e: &SigElement| {
                let at = word;
                word += u32::from(e.cols);
                Handed { name: e.name.clone(), index: e.index, kind: e.kind, comp: e.comp, cols: e.cols, usage: e.usage, word: at }
            };
            let all: Vec<_> = all.iter().map(of).collect();
            (all, word)
        };
        let ((vertex, vertex_words), (prims, prim_words)) = (place(outputs), place(prims));
        Self { max_vertices: mesh.max_vertices, max_primitives: mesh.max_primitives, vertex_words, prim_words, wary: super::host_amd(), vertex, prims }
    }

    pub(super) fn vertices_at(&self) -> u32 {
        4 * self.max_primitives
    }

    pub(super) fn prims_at(&self) -> u32 {
        self.vertices_at() + self.max_vertices * self.vertex_bytes()
    }

    pub(super) fn vertex_bytes(&self) -> u32 {
        4 * self.vertex_words
    }

    pub(super) fn prim_bytes(&self) -> u32 {
        4 * self.prim_words
    }

    /// The bytes one group takes.
    pub fn group_bytes(&self) -> u32 {
        self.prims_at() + self.max_primitives * self.prim_bytes()
    }

    /// The vertices the vertex program is run for, for each group.
    pub fn vertices_drawn(&self) -> u32 {
        3 * self.max_primitives
    }

    pub(super) fn places(&self) -> [Vec<u32>; 2] {
        [&self.vertex, &self.prims].map(|all| all.iter().map(|h| h.word).collect())
    }

    pub(super) fn part(&self) -> (&'static [u8; 4], Vec<u8>) {
        let mut out = TAG.to_vec();
        let mut word = |w: u32| out.extend(w.to_le_bytes());
        [self.max_vertices, self.max_primitives, self.vertex_words, self.prim_words, u32::from(self.wary)].into_iter().for_each(&mut word);
        for all in [&self.vertex, &self.prims] {
            word(all.len() as u32);
            for h in all {
                [h.index, u32::from_le_bytes([h.kind, h.comp, h.cols, h.usage]), h.word, h.name.len() as u32].into_iter().for_each(&mut word);
                h.name.bytes().for_each(|b| word(b.into()));
            }
        }
        (&PART, out)
    }

    /// That of a program made with [`set_flat_meshes`]; none for any other.
    pub fn of(container: &[u8]) -> Option<Self> {
        let c = Container::parse(container).ok()?;
        let mut rest = c.part(FourCC(PART))?.data.strip_prefix(TAG)?;
        let mut word = || {
            let (first, behind) = rest.split_first_chunk::<4>()?;
            rest = behind;
            Some(u32::from_le_bytes(*first))
        };
        let [max_vertices, max_primitives, vertex_words, prim_words, wary] = [word()?, word()?, word()?, word()?, word()?];
        let mut all = || {
            let count = word()?;
            let one = |_| {
                let index = word()?;
                let [kind, comp, cols, usage] = word()?.to_le_bytes();
                let (at, long) = (word()?, word()?);
                let name = (0..long).map(|_| word().map(|b| b as u8 as char)).collect::<Option<String>>()?;
                Some(Handed { name, index, kind, comp, cols, usage, word: at })
            };
            (0..count).map(one).collect::<Option<Vec<_>>>()
        };
        let (vertex, prims) = (all()?, all()?);
        Some(Self { max_vertices, max_primitives, vertex_words, prim_words, wary: wary != 0, vertex, prims })
    }

    /// The value a pixel program finds under this name, and whether it is a primitive's.
    fn find(&self, e: &SigElement) -> Option<(&Handed, bool)> {
        let is = |h: &&Handed| h.kind == e.kind && h.index == e.index && (e.kind != 0 || h.name.eq_ignore_ascii_case(&e.name));
        self.vertex.iter().find(is).map(|h| (h, false)).or_else(|| self.prims.iter().find(is).map(|h| (h, true)))
    }
}

/// A value the vertex program hands on: how, and what it is.
struct Out {
    sig: SigElement,
    /// What the group wrote, and whether for a primitive; none: the weights of the corners.
    from: Option<(Handed, bool)>,
    /// Of this corner, whichever vertex it is handed on for.
    corner: Option<u32>,
}

const BAD: fn(&'static str) -> ShaderError = |what| ShaderError::Unsupported { offset: 0, what };

/// What the vertex program hands on: all the pixel program takes, in its rows, then what the hardware wants besides.
fn handed_on(layout: &Layout, pixel: Option<&[u8]>) -> Result<Vec<Out>, ShaderError> {
    let mut out: Vec<Out> = Vec::new();
    if let Some(pixel) = pixel {
        let c = Container::parse(pixel)?;
        let taken = c.part(FourCC::ISG1).map_or_else(|| Ok(Vec::new()), |p| super::signature(p.data))?;
        let modes = c.part(FourCC::PSV0).and_then(|p| modes(p.data)).unwrap_or_default();
        for e in taken {
            // (The others the hardware makes itself, as it does behind any vertex program.)
            if !matches!(e.kind, 0 | 3..=7) || e.row.is_none() {
                continue;
            }
            let of = taken_of(&e);
            let from = of.as_ref().and_then(|of| layout.find(&of.0)).map(|(h, prim)| (h.clone(), prim));
            if from.is_none() && of.is_some() {
                return Err(BAD("a pixel program that takes what the mesh program does not hand on"));
            }
            let primitive = from.as_ref().is_some_and(|f| f.1);
            let mode = modes.iter().find(|m| (Some(m.0), m.1) == (e.row, e.col)).map_or(0, |m| m.2);
            let interp = match (e.kind, mode) {
                (3, _) => 4,
                (4 | 5, _) => 1,
                (6 | 7, _) => 2,
                (_, 1) => 1,
                (_, 2 | 3 | 6) => 2,
                (_, 4 | 5 | 7) => 4,
                _ if primitive || e.comp != 9 => 1,
                _ => 2,
            };
            // (The place on the target is four wide whatever is taken of it.)
            let (col, cols) = if e.kind == 3 { (0, 4) } else { (e.col, e.cols) };
            out.push(Out { sig: SigElement { interp, col, cols, usage: (1 << cols) - 1, half: false, ..e }, from, corner: of.and_then(|of| of.1) });
        }
    }
    let rest = layout.vertex.iter().map(|h| (h, false)).chain(layout.prims.iter().map(|h| (h, true)));
    for (h, primitive) in rest.filter(|(h, _)| matches!(h.kind, 3..=7)) {
        if out.iter().any(|o| (o.sig.kind, o.sig.index) == (h.kind, h.index)) {
            continue;
        }
        let row = out.iter().filter_map(|o| o.sig.row).max().map_or(0, |r| r + 1);
        let interp = match h.kind {
            3 => 4,
            4 | 5 => 1,
            _ => 2,
        };
        let sig = SigElement { name: h.name.clone(), index: h.index, kind: h.kind, comp: h.comp, interp, row: Some(row), col: 0, cols: h.cols, usage: (1 << h.cols) - 1, half: false };
        out.push(Out { sig, from: Some((h.clone(), primitive)), corner: None });
    }
    if !out.iter().any(|o| o.sig.kind == 3) {
        return Err(BAD("a mesh program without a position"));
    }
    if out.iter().filter_map(|o| o.sig.row).any(|r| r > 31) {
        return Err(BAD("a mesh program with more rows than a vertex program may hand on"));
    }
    Ok(out)
}

/// Row, column and way of interpolation of each value a pixel program takes, by its `PSV0` part.
fn modes(psv: &[u8]) -> Option<Vec<(u32, u8, u8)>> {
    let mut at = 0;
    let word = |skip: &mut usize| {
        let n = u32_at(psv, *skip).ok()? as usize;
        *skip += 4;
        Some(n)
    };
    let info = word(&mut at)?;
    let count = usize::from(*psv.get(at + 28)?);
    at += info;
    let resources = word(&mut at)?;
    if resources != 0 {
        at += resources * word(&mut at)?;
    }
    at += word(&mut at)?;
    at += 4 * word(&mut at)?;
    if count == 0 {
        return Some(Vec::new());
    }
    let size = word(&mut at)?;
    (0..count)
        .map(|i| {
            let e = psv.get(at + i * size..at + (i + 1) * size)?;
            Some((u32::from(*e.get(9)?), e[10] >> 4 & 3, *e.get(13)?))
        })
        .collect()
}

/// The vertex program that reads what the groups of `layout` wrote, for `pixel` (a PC container), or for the depth alone.
pub fn reader(layout: &Layout, pixel: Option<&[u8]>) -> Result<Vec<u8>, ShaderError> {
    let outs = handed_on(layout, pixel)?;
    let mut s = Shader::new(false);
    s.inputs = [("SV_VertexID", 1), ("SV_InstanceID", 2)]
        .into_iter()
        .zip(0..)
        .map(|((name, kind), row)| SigElement { name: name.into(), index: 0, kind, comp: 5, interp: 0, row: Some(row), col: 0, cols: 1, usage: 1, half: false })
        .collect();
    s.outputs = outs.iter().map(|o| o.sig.clone()).collect();
    let memory = s.root_srv_handle(MEMORY);
    let e = s.entry;
    let (i32t, f32t) = (s.t.i32, s.t.f32);
    let (zero, first) = (s.m.i32(0), s.m.i8(0));
    let none = s.m.undef(i32t);
    let [vertex, group] = [0, 1].map(|id| {
        let id = s.m.i32(id);
        s.op(e, "loadInput.i32", Attr::ReadNone, i32t, 4, &[id, zero, first, none])
    });
    let words = s.m.named_struct("dx.types.ResRet.i32", vec![i32t; 5]);
    let load = |s: &mut Shader, block: usize, at: V, count: u8| {
        let (mask, align) = (s.m.i8((1 << count) - 1), s.m.i32(4));
        s.op(block, "rawBufferLoad.i32", Attr::ReadOnly, words, 139, &[memory, at, none, mask, align])
    };
    let three = s.m.i32(3);
    let primitive = s.m.bin(e, Bin::UDiv, vertex, three);
    let corner = s.m.bin(e, Bin::URem, vertex, three);
    let bytes = s.m.i32(layout.group_bytes());
    let start = load(&mut s, e, zero, 1);
    let start = s.m.extract(e, start, 0);
    let base = s.m.bin(e, Bin::Mul, group, bytes);
    let base = s.m.bin(e, Bin::Add, start, base);
    let two = s.m.i32(2);
    let within = s.m.bin(e, Bin::Shl, primitive, two);
    let at = s.m.bin(e, Bin::Add, base, within);
    let word = load(&mut s, e, at, 1);
    let word = s.m.extract(e, word, 0);
    let culled = s.m.i32(CULLED);
    let mut culled = s.m.cmp(e, pred::EQ, word, culled);
    // The record of the vertex at a corner of the primitive.
    let record = |s: &mut Shader, block: usize, corner: V| {
        let (ten, mask) = (s.m.i32(10), s.m.i32(CORNER));
        let shift = s.m.bin(block, Bin::Mul, corner, ten);
        let index = s.m.bin(block, Bin::LShr, word, shift);
        let index = s.m.bin(block, Bin::And, index, mask);
        let (bytes, first) = (s.m.i32(layout.vertex_bytes()), s.m.i32(layout.vertices_at()));
        let within = s.m.bin(block, Bin::Mul, index, bytes);
        let within = s.m.bin(block, Bin::Add, within, first);
        s.m.bin(block, Bin::Add, base, within)
    };
    let mut here = e;
    if let Some(position) = layout.vertex.iter().find(|h| h.kind == 3).filter(|_| layout.wary) {
        let looks = s.m.new_block();
        let behind = s.m.new_block();
        s.m.terminate(e, Term::CondBr(culled, behind, looks));
        let mut bad = s.m.bool(false);
        for k in 0..3 {
            let k = s.m.i32(k);
            let of = record(&mut s, looks, k);
            let place = s.m.i32(4 * position.word);
            let at = s.m.bin(looks, Bin::Add, of, place);
            let four = load(&mut s, looks, at, 4);
            for c in 0..4 {
                // (All bits of the exponent: endless, or no number.)
                let all = s.m.i32(0x7f80_0000);
                let v = s.m.extract(looks, four, c);
                let v = s.m.bin(looks, Bin::And, v, all);
                let v = s.m.cmp(looks, pred::EQ, v, all);
                bad = s.m.bin(looks, Bin::Or, bad, v);
            }
        }
        s.m.terminate(looks, Term::Br(behind));
        let i1 = s.t.i1;
        let either = s.m.phi(behind, i1);
        let yes = s.m.bool(true);
        s.m.set_phi(either, vec![(yes, e), (bad, looks)]);
        (culled, here) = (either, behind);
    }
    let (drawn, not_drawn) = (s.m.new_block(), s.m.new_block());
    s.m.terminate(here, Term::CondBr(culled, not_drawn, drawn));
    let of_vertex = record(&mut s, drawn, corner);
    let of_primitive = {
        let (bytes, first) = (s.m.i32(layout.prim_bytes()), s.m.i32(layout.prims_at()));
        let within = s.m.bin(drawn, Bin::Mul, primitive, bytes);
        let within = s.m.bin(drawn, Bin::Add, within, first);
        s.m.bin(drawn, Bin::Add, base, within)
    };
    for (o, id) in outs.iter().zip(0..) {
        let id = s.m.i32(id);
        let float = o.sig.comp == 9;
        let there = o.from.as_ref().map_or(0, |f| f.0.cols).min(o.sig.cols);
        let loaded = o.from.as_ref().filter(|_| there > 0).map(|(h, primitive)| {
            let place = s.m.i32(4 * h.word);
            let of = match o.corner {
                _ if *primitive => of_primitive,
                Some(k) => {
                    let k = s.m.i32(k);
                    record(&mut s, drawn, k)
                }
                None => of_vertex,
            };
            let at = s.m.bin(drawn, Bin::Add, of, place);
            load(&mut s, drawn, at, there)
        });
        for c in 0..o.sig.cols {
            // One that is not drawn: all three corners at one place out of sight, which is no triangle on any card.
            let away = if o.sig.kind == 3 && c < 3 { -2.0f32 } else if o.sig.kind == 3 { 1.0 } else { 0.0 };
            let away = if float { s.m.f32(away.to_bits()) } else { zero };
            let value = match loaded {
                _ if o.from.is_none() => {
                    let (c, one) = (s.m.i32(c.into()), s.m.i32(1.0f32.to_bits()));
                    let here = s.m.cmp(drawn, pred::EQ, corner, c);
                    s.m.select(drawn, here, one, zero)
                }
                Some(four) if c < there && o.from.as_ref().is_some_and(|f| f.0.usage >> c & 1 != 0) => s.m.extract(drawn, four, u32::from(c)),
                _ => zero,
            };
            let value = if float { s.m.cast(drawn, Cast::Bitcast, value, f32t) } else { value };
            let (name, void, column) = (if float { "storeOutput.f32" } else { "storeOutput.i32" }, s.t.void, s.m.i8(c));
            for (block, value) in [(drawn, value), (not_drawn, away)] {
                s.op(block, name, Attr::NoUnwind, void, 5, &[id, zero, column, value]);
            }
        }
    }
    s.m.terminate(drawn, Term::Ret);
    s.m.terminate(not_drawn, Term::Ret);
    Ok(s.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(name: &str, kind: u8, row: u32, cols: u8) -> SigElement {
        SigElement { name: name.into(), index: 0, kind, comp: 9, interp: 4, row: Some(row), col: 0, cols, usage: 0, half: false }
    }

    #[test]
    fn a_layout_is_read_as_it_was_written() {
        let outputs = [element("SV_Position", 3, 0, 4), element("TEXCOORD", 0, 1, 3)];
        let layout = Layout::new(Mesh { max_vertices: 64, max_primitives: 96, topology: 2 }, &outputs, &[element("COLOR", 0, 0, 2)]);
        let (name, data) = layout.part();
        assert_eq!(Layout::of(&super::super::container::build(&[(name, &data)])), Some(layout.clone()));
        assert_eq!((layout.vertices_at(), layout.prims_at(), layout.group_bytes()), (384, 384 + 64 * 28, 384 + 64 * 28 + 96 * 8));
        assert!(!reader(&layout, None).unwrap().is_empty());
    }

    #[test]
    fn the_corners_of_a_triangle_are_handed_on() {
        let outputs = [element("SV_Position", 3, 0, 4), element("TEXCOORD", 0, 1, 3)];
        let layout = Layout::new(Mesh { max_vertices: 64, max_primitives: 96, topology: 2 }, &outputs, &[]);
        let pixel = |names: &[&str]| {
            let taken: Vec<SigElement> = names.iter().zip(0..).map(|(n, row)| SigElement { usage: 7, ..element(n, 0, row, 3) }).collect();
            super::super::container::build(&[(b"ISG1", &super::super::container::signature(&taken, true))])
        };
        let outs = handed_on(&layout, Some(&pixel(&["TEXCOORD", WEIGHTS, &at_corner("TEXCOORD", 1), &at_corner("TEXCOORD", 2)]))).unwrap();
        let of: Vec<_> = outs.iter().map(|o| (o.from.as_ref().map(|f| f.0.name.as_str()), o.corner)).collect();
        assert_eq!(of, [(Some("TEXCOORD"), None), (None, None), (Some("TEXCOORD"), Some(1)), (Some("TEXCOORD"), Some(2)), (Some("SV_Position"), None)]);
        assert!(handed_on(&layout, Some(&pixel(&[&at_corner("COLOR", 1)]))).is_err());
    }
}
