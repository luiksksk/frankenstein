//! The last step of a mesh program for a card without mesh shaders ([`super::super::flat`]): its four operations as writes to memory.
//!
//! It comes behind every clean-up, so that what a vertex's position is computed from is the very code of the mesh program: passes that test depth
//! for equality need the same bits from both.
use super::{Attr, Bin, Cast, Const, Module, Op, V, pred};

/// Where one group writes what it hands on, in bytes from `base`.
pub(crate) struct Room {
    pub memory: V,
    pub base: V,
    pub vertices_at: u32,
    pub vertex_bytes: u32,
    pub prims_at: u32,
    pub prim_bytes: u32,
    /// The first word of each output in its record.
    pub vertex_places: Vec<u32>,
    pub prim_places: Vec<u32>,
}

/// The word of a primitive that is not drawn.
pub(crate) const CULLED: u32 = 0x8000_0000;

/// What waits to be written of one vertex or primitive.
struct Record {
    primitive: bool,
    index: V,
    words: Vec<(u32, V)>,
}

impl Module {
    /// How many instructions `block` has so far.
    pub fn len_of(&self, block: usize) -> usize {
        self.blocks[block].body.len()
    }

    /// Moves what stands behind the first `count` instructions of `block` in front of them.
    pub fn bring_forward(&mut self, block: usize, count: usize) {
        self.blocks[block].body.rotate_left(count);
    }

    fn dx(&mut self, block: usize, name: &str, attr: Attr, opcode: u32, args: &[V]) -> V {
        let (void, i32t) = (self.void(), self.int(32));
        let mut params = vec![i32t];
        params.extend(args.iter().map(|&a| self.type_of(a)));
        let of = self.func_ty(void, params);
        self.ptr(of);
        let f = self.function(&format!("dx.op.{name}"), of, Some(attr), false);
        let mut all = vec![self.i32(opcode)];
        all.extend_from_slice(args);
        self.call(block, f, all)
    }

    /// The elements the code reads at a triangle's corners, each with the corner. None where one is not named by plain numbers.
    pub(crate) fn corners_read(&self) -> Option<Vec<(u32, u8)>> {
        let mut out = Vec::new();
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            let Op::Call(f, args) = &self.insts[i as usize].op else { continue };
            if self.funcs[*f as usize].name.starts_with("dx.op.attributeAtVertex") {
                let of = |at: usize| args.get(at).and_then(|&v| self.int_k(v)).map(|(_, n)| n);
                out.push((of(1)? as u32, of(4)? as u8));
            }
        }
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    /// Makes the reads at a triangle's corners plain reads, each of the element `of` names for what was read.
    pub(crate) fn corners_as_elements(&mut self, of: impl Fn(u32, u8) -> u32) {
        let all: Vec<u32> = self.blocks.iter().flat_map(|b| &b.body).copied().collect();
        for i in all {
            let Op::Call(f, args) = self.insts[i as usize].op.clone() else { continue };
            let Some(kind) = self.funcs[f as usize].name.strip_prefix("dx.op.attributeAtVertex").map(str::to_owned) else { continue };
            let (id, corner) = (self.int_k(args[1]).expect("a plain number").1 as u32, self.int_k(args[4]).expect("a plain number").1 as u8);
            let (i32t, i8t, ret) = (self.int(32), self.int(8), self.insts[i as usize].ty);
            let ty = self.func_ty(ret, vec![i32t, i32t, i32t, i8t, i32t]);
            self.ptr(ty);
            let V::Func(load) = self.function(&format!("dx.op.loadInput{kind}"), ty, Some(Attr::ReadNone), false) else { unreachable!() };
            let args = vec![self.i32(4), self.i32(of(id, corner)), args[2], args[3], self.undef(i32t)];
            self.insts[i as usize].op = Op::Call(load, args);
        }
        // (The validator wants none that nobody calls.)
        self.drop_unused_functions();
    }

    /// Whether what `op` does can be seen by others: then what waits is written before it.
    fn is_seen(&self, op: &Op) -> bool {
        match op {
            Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
            Op::Call(f, _) => !matches!(self.funcs[*f as usize].attr, Some(Attr::ReadNone | Attr::ReadOnly)),
            _ => false,
        }
    }

    /// The bits of `v` as a whole number.
    fn bits_of(&mut self, block: usize, v: V) -> V {
        let i32t = self.int(32);
        if self.type_of(v) == i32t {
            return v;
        }
        if let V::Const(i) = v {
            match self.consts[i as usize].1 {
                Const::Float(bits) => return self.i32(bits),
                Const::Undef => return self.undef(i32t),
                _ => {}
            }
        }
        self.cast(block, Cast::Bitcast, v, i32t)
    }

    fn write_words(&mut self, block: usize, memory: V, at: V, values: &[V]) {
        let i32t = self.int(32);
        let undef = self.undef(i32t);
        let mut four = [undef; 4];
        four[..values.len()].copy_from_slice(values);
        let (mask, align) = (self.i8((1 << values.len()) - 1), self.i32(4));
        self.dx(block, "rawBufferStore.i32", Attr::NoUnwind, 140, &[memory, at, undef, four[0], four[1], four[2], four[3], mask, align]);
    }

    fn write_record(&mut self, block: usize, room: &Room, record: Record) {
        let Record { primitive, index, mut words } = record;
        // (Of two writes of one word the later one counts.)
        words.reverse();
        words.sort_by_key(|w| w.0);
        words.dedup_by_key(|w| w.0);
        let (first, bytes) = if primitive { (room.prims_at, room.prim_bytes) } else { (room.vertices_at, room.vertex_bytes) };
        let bytes = self.i32(bytes);
        let within = self.bin(block, Bin::Mul, index, bytes);
        let of_it = self.bin(block, Bin::Add, room.base, within);
        let mut rest = &words[..];
        while let Some(&(word, _)) = rest.first() {
            let run = rest.iter().zip(word..).take(4).take_while(|(w, at)| w.0 == *at).count();
            let values: Vec<V> = rest[..run].iter().map(|&(_, v)| self.bits_of(block, v)).collect();
            let place = self.i32(first + 4 * word);
            let at = self.bin(block, Bin::Add, of_it, place);
            self.write_words(block, room.memory, at, &values);
            rest = &rest[run..];
        }
    }

    fn write_primitive(&mut self, block: usize, room: &Room, primitive: V, corners: [V; 3]) {
        let [a, b, c] = corners;
        let known = [a, b, c].map(|v| self.int_value(v).map(|x| x as u32));
        let word = if let [Some(a), Some(b), Some(c)] = known {
            self.i32(if a == b { CULLED } else { a | b << 10 | c << 20 })
        } else {
            // (One that is culled names one vertex three times: `Lower::emit_indices`.)
            let (ten, twenty, culled) = (self.i32(10), self.i32(20), self.i32(CULLED));
            let none = self.cmp(block, pred::EQ, a, b);
            let b = self.bin(block, Bin::Shl, b, ten);
            let c = self.bin(block, Bin::Shl, c, twenty);
            let word = self.bin(block, Bin::Or, a, b);
            let word = self.bin(block, Bin::Or, word, c);
            self.select(block, none, culled, word)
        };
        let two = self.i32(2);
        let within = self.bin(block, Bin::Shl, primitive, two);
        let at = self.bin(block, Bin::Add, room.base, within);
        self.write_words(block, room.memory, at, &[word]);
    }

    /// Writes to `room` what the mesh program hands on, in place of handing it on. The number of vertices and primitives it gives is left out: a
    /// primitive it does not have was written as culled.
    pub fn hand_on_in_memory(&mut self, room: &Room) {
        for b in 0..self.blocks.len() {
            let old = std::mem::take(&mut self.blocks[b].body);
            let mut waiting: Option<Record> = None;
            for id in old {
                let op = self.insts[id as usize].op.clone();
                let name = match &op {
                    Op::Call(f, _) => self.funcs[*f as usize].name.clone(),
                    _ => String::new(),
                };
                let args: &[V] = if let Op::Call(_, args) = &op { args } else { &[] };
                let primitive = name.starts_with("dx.op.storePrimitiveOutput.");
                if primitive || name.starts_with("dx.op.storeVertexOutput.") {
                    let [_, element, _, column, value, index] = args[..] else { unreachable!("an output has its place, its value and whose it is") };
                    let element = self.int_value(element).expect("an output is named by a number") as usize;
                    let column = self.int_value(column).expect("a component is named by a number") as u32;
                    if !primitive && self.strict_outputs.contains(&(element as u32)) {
                        self.strict_values.push(value);
                    }
                    if waiting.as_ref().is_some_and(|w| (w.primitive, w.index) != (primitive, index)) {
                        waiting.take().into_iter().for_each(|w| self.write_record(b, room, w));
                    }
                    let places = if primitive { &room.prim_places } else { &room.vertex_places };
                    waiting.get_or_insert_with(|| Record { primitive, index, words: Vec::new() }).words.push((places[element] + column, value));
                } else if name == "dx.op.emitIndices" {
                    waiting.take().into_iter().for_each(|w| self.write_record(b, room, w));
                    self.write_primitive(b, room, args[1], [args[2], args[3], args[4]]);
                } else if name != "dx.op.setMeshOutputCounts" {
                    if waiting.is_some() && self.is_seen(&op) {
                        waiting.take().into_iter().for_each(|w| self.write_record(b, room, w));
                    }
                    self.blocks[b].body.push(id);
                }
            }
            waiting.take().into_iter().for_each(|w| self.write_record(b, room, w));
        }
        // (What the program handed on with is declared no longer: the validator refuses a function nobody calls.)
        self.drop_unused_functions();
    }
}
