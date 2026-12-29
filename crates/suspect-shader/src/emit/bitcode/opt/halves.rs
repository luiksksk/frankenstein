//! A wave of 64 lanes whose halves are each a wave of 32.
//!
//! AMD's cards before the RX 5000 run waves of 64 lanes and no others (`WaveLaneCountMin` is 64), and refuse a compute program that requires 32. The
//! programs that do take their waves for the console's of 32 lanes. In a group of at most 32 threads there is nothing to it: the wave has the lanes
//! the narrower one had, and the others are never there. In a larger group two of the console's waves share one of the card's, and what one of them
//! asks of its lanes must not be answered with the other's: so every such question is asked of a lane's own half here ([`Module::halve_waves`]).
//!
//! What all lanes of a console's wave have alike the two halves need not: a view that is opened by such a number may be another one in each.
use std::collections::HashMap;

use super::{Attr, Bin, Module, Op, Ty, TypeDef, V, pred};

/// What the lanes of a block are asked for once: the two words of who is there, and the first of each half.
#[derive(Clone, Copy)]
struct There {
    words: [V; 2],
    first: [V; 2],
}

struct Halves {
    /// The lane in its half, and whether that is the upper one.
    lane: V,
    upper: V,
    there: HashMap<usize, There>,
}

/// The codes of DXIL's wave operations.
mod code {
    pub const IS_FIRST: u64 = 110;
    pub const LANE: u64 = 111;
    pub const LANES: u64 = 112;
    pub const ANY: u64 = 113;
    pub const ALL: u64 = 114;
    pub const ALIKE: u64 = 115;
    pub const BALLOT: u64 = 116;
    pub const READ_AT: u64 = 117;
    pub const READ_FIRST: u64 = 118;
    pub const OP: u64 = 119;
    pub const BIT: u64 = 120;
    pub const PREFIX: u64 = 121;
    pub const COUNT: u64 = 135;
    pub const PREFIX_COUNT: u64 = 136;
}

impl Module {
    /// How many lanes a wave has is 32 for who asks (a program whose groups have no more threads).
    pub(crate) fn waves_have_32_lanes(&mut self) {
        let n = self.i32(32);
        let mut to = vec![None; self.insts.len()];
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            if self.wave_op(i) == Some(code::LANES) {
                to[i as usize] = Some(n);
            }
        }
        self.put_in_place(to);
    }

    /// See the module. How many questions were changed; the one that has no such form.
    pub(crate) fn halve_waves(&mut self) -> Result<usize, String> {
        let asks = |m: &Module, i: u32| m.wave_op(i).is_some() || m.opens_a_view(i);
        if !self.blocks.iter().flat_map(|b| &b.body).any(|&i| asks(self, i)) {
            return Ok(0);
        }
        let i32t = self.int(32);
        // In front of all: every block can use it.
        let own = std::mem::take(&mut self.blocks[0].body);
        let lane = self.emit_dx_op(0, "waveGetLaneIndex", Attr::ReadOnly, i32t, 111, &[]);
        let (n31, n32) = (self.i32(31), self.i32(32));
        let low = self.bin(0, Bin::And, lane, n31);
        let upper = self.cmp(0, pred::IUGE, lane, n32);
        let begun = self.blocks[0].body.len();
        self.blocks[0].body.extend(own);
        let mut h = Halves { lane: low, upper, there: HashMap::new() };
        let mut to: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut changed = 0;
        for b in 0..self.blocks.len() {
            let from = if b == 0 { begun } else { 0 };
            if !self.blocks[b].body[from..].iter().any(|&i| asks(self, i)) {
                continue;
            }
            let old = self.blocks[b].body.split_off(from);
            for i in old {
                if self.opens_a_view(i) {
                    let yes = self.bool(true);
                    if let Op::Call(_, args) = &mut self.insts[i as usize].op {
                        *args.last_mut().expect("whether lanes differ") = yes;
                    }
                }
                let Some(asked) = self.wave_op(i) else {
                    self.blocks[b].body.push(i);
                    continue;
                };
                let Op::Call(_, args) = self.insts[i as usize].op.clone() else { unreachable!() };
                let ty = self.insts[i as usize].ty;
                if asked == code::BALLOT {
                    // (Of a structure: who reads a word of it is seen to below.)
                    let word = self.own_word(b, &h, args[1]);
                    to[i as usize] = Some(word);
                } else {
                    to[i as usize] = Some(self.of_its_half(b, &mut h, asked, &args[1..], ty)?);
                }
                changed += 1;
            }
        }
        // A ballot's first word is the half's; it has no others.
        let zero = self.i32(0);
        for i in 0..to.len() {
            if let Op::Extract(V::Inst(of), n) = self.insts[i].op
                && self.wave_op(of) == Some(code::BALLOT)
            {
                to[i] = Some(if n == 0 { to[of as usize].expect("put in above") } else { zero });
            }
        }
        self.put_in_place(to);
        Ok(changed)
    }

    /// The code of a wave operation.
    fn wave_op(&self, i: u32) -> Option<u64> {
        let Op::Call(f, args) = &self.insts[i as usize].op else { return None };
        let name = self.funcs[*f as usize].name.strip_prefix("dx.op.wave")?;
        debug_assert!(!name.is_empty());
        self.int_k(*args.first()?).map(|(_, code)| code)
    }

    /// It opens a view, or a sampler, at a place the code does not fix.
    fn opens_a_view(&self, i: u32) -> bool {
        let Op::Call(f, args) = &self.insts[i as usize].op else { return false };
        let at = match self.funcs[*f as usize].name.as_str() {
            "dx.op.createHandleFromHeap" => 1,
            "dx.op.createHandleFromBinding" => 2,
            _ => return false,
        };
        matches!(args[at], V::Inst(_))
    }

    /// Values in the place of instructions, wherever those are read; a value may be one of them itself.
    fn put_in_place(&mut self, to: Vec<Option<V>>) {
        let last = |mut v: V| {
            while let V::Inst(i) = v
                && let Some(Some(next)) = to.get(i as usize)
            {
                v = *next;
            }
            v
        };
        let all: Vec<Option<V>> = (0..to.len()).map(|i| to[i].map(last)).collect();
        for b in &mut self.blocks {
            b.body.retain(|&i| all.get(i as usize).is_none_or(Option::is_none));
        }
        let mut of_all = all;
        of_all.resize(self.insts.len(), None);
        self.rewrite_values(&of_all);
        self.drop_unused_functions();
    }

    /// Both words of a ballot.
    fn both_words(&mut self, b: usize, yes: V) -> [V; 2] {
        let i32t = self.int(32);
        let four = self.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let ballot = self.emit_dx_op(b, "waveActiveBallot", Attr::NoUnwind, four, 116, &[yes]);
        [0, 1].map(|n| self.extract(b, ballot, n))
    }

    /// Of a ballot: the word of the lane's half.
    fn own_word(&mut self, b: usize, h: &Halves, yes: V) -> V {
        let [low, high] = self.both_words(b, yes);
        self.select(b, h.upper, high, low)
    }

    fn there(&mut self, b: usize, h: &mut Halves) -> There {
        if let Some(there) = h.there.get(&b) {
            return *there;
        }
        let yes = self.bool(true);
        let words = self.both_words(b, yes);
        let (i32t, n31, n32) = (self.int(32), self.i32(31), self.i32(32));
        // (Of a half nobody is in it is any lane: nobody reads that.)
        let [low, high] = words.map(|word| {
            let bit = self.emit_dx_op(b, "unaryBits.i32", Attr::ReadNone, i32t, 32, &[word]);
            self.bin(b, Bin::And, bit, n31)
        });
        let there = There { words, first: [low, self.bin(b, Bin::Or, high, n32)] };
        h.there.insert(b, there);
        there
    }

    /// `x` of the lanes `at`, for the lower and for the upper half.
    fn of_two(&mut self, b: usize, h: &Halves, x: V, at: [V; 2]) -> Result<V, String> {
        let ty = self.type_of(x);
        let name = format!("waveReadLaneAt.{}", self.of_type(ty)?);
        let [low, high] = at.map(|at| self.emit_dx_op(b, &name, Attr::NoUnwind, ty, 117, &[x, at]));
        Ok(self.select(b, h.upper, high, low))
    }

    fn first(&mut self, b: usize, h: &mut Halves, x: V) -> Result<V, String> {
        let there = self.there(b, h);
        self.of_two(b, h, x, there.first)
    }

    /// What the names of operations end with.
    fn of_type(&self, ty: Ty) -> Result<&'static str, String> {
        Ok(match &self.types[ty.0 as usize] {
            TypeDef::Int(1) => "i1",
            TypeDef::Int(16) => "i16",
            TypeDef::Int(32) => "i32",
            TypeDef::Int(64) => "i64",
            TypeDef::Float => "f32",
            TypeDef::Double => "f64",
            other => return Err(format!("a wave operation on {other:?}")),
        })
    }

    /// The answer to one question from the lane's own half, in block `b`.
    fn of_its_half(&mut self, b: usize, h: &mut Halves, asked: u64, args: &[V], ty: Ty) -> Result<V, String> {
        let (i32t, zero) = (self.int(32), self.i32(0));
        let not = |m: &mut Module, x: V| {
            let yes = m.bool(true);
            m.bin(b, Bin::Xor, x, yes)
        };
        Ok(match asked {
            code::LANE => h.lane,
            code::LANES => self.i32(32),
            code::IS_FIRST => {
                let there = self.there(b, h);
                let own = self.select(b, h.upper, there.first[1], there.first[0]);
                let n31 = self.i32(31);
                let own = self.bin(b, Bin::And, own, n31);
                self.cmp(b, pred::EQ, h.lane, own)
            }
            code::ANY => {
                let word = self.own_word(b, h, args[0]);
                self.cmp(b, pred::NE, word, zero)
            }
            code::ALL => {
                let no = not(self, args[0]);
                let word = self.own_word(b, h, no);
                self.cmp(b, pred::EQ, word, zero)
            }
            code::ALIKE => {
                let first = self.first(b, h, args[0])?;
                let of = self.type_of(args[0]);
                let alike = if matches!(self.types[of.0 as usize], TypeDef::Int(_)) { pred::EQ } else { pred::OEQ };
                let same = self.cmp(b, alike, args[0], first);
                let no = not(self, same);
                let word = self.own_word(b, h, no);
                self.cmp(b, pred::EQ, word, zero)
            }
            code::READ_FIRST => self.first(b, h, args[0])?,
            code::READ_AT => {
                let (n31, n32) = (self.i32(31), self.i32(32));
                if let Some((_, lane)) = self.int_k(args[1]) {
                    let at = [self.i32(lane as u32 & 31), self.i32(lane as u32 & 31 | 32)];
                    return self.of_two(b, h, args[0], at);
                }
                let within = self.bin(b, Bin::And, args[1], n31);
                let half = self.select(b, h.upper, n32, zero);
                let at = self.bin(b, Bin::Or, within, half);
                let name = format!("waveReadLaneAt.{}", self.of_type(ty)?);
                self.emit_dx_op(b, &name, Attr::NoUnwind, ty, 117, &[args[0], at])
            }
            code::OP | code::BIT | code::PREFIX => {
                let which = self.int_k(args[1]).ok_or("a wave operation of no fixed kind")?.1;
                let unsigned = args.get(2).and_then(|&s| self.int_k(s)).is_some_and(|s| s.1 != 0);
                let nothing = self.nothing(asked, which, unsigned, ty)?;
                let (name, attr) = match asked {
                    code::OP => ("waveActiveOp", Attr::NoUnwind),
                    code::BIT => ("waveActiveBit", Attr::NoUnwind),
                    _ => ("wavePrefixOp", Attr::NoUnwind),
                };
                let name = format!("{name}.{}", self.of_type(ty)?);
                // (Each half with nothing from the other. A half's lanes stand behind the lower one's all, which has nothing to add then.)
                let low = self.select(b, h.upper, nothing, args[0]);
                let high = self.select(b, h.upper, args[0], nothing);
                let [low, high] = [low, high].map(|x| {
                    let mut all = args.to_vec();
                    all[0] = x;
                    self.emit_dx_op(b, &name, attr, ty, asked as u32, &all)
                });
                self.select(b, h.upper, high, low)
            }
            code::COUNT => {
                let word = self.own_word(b, h, args[0]);
                self.emit_dx_op(b, "unaryBits.i32", Attr::ReadNone, i32t, 31, &[word])
            }
            code::PREFIX_COUNT => {
                let word = self.own_word(b, h, args[0]);
                let one = self.i32(1);
                let bit = self.bin(b, Bin::Shl, one, h.lane);
                let before = self.bin(b, Bin::Sub, bit, one);
                let word = self.bin(b, Bin::And, word, before);
                self.emit_dx_op(b, "unaryBits.i32", Attr::ReadNone, i32t, 31, &[word])
            }
            other => return Err(format!("wave operation {other}")),
        })
    }

    /// What changes nothing in such an operation.
    fn nothing(&mut self, asked: u64, which: u64, unsigned: bool, ty: Ty) -> Result<V, String> {
        let def = self.types[ty.0 as usize].clone();
        let whole = |m: &mut Module, v: i64| Ok(m.int_const(ty, v));
        match (def, asked, which) {
            (TypeDef::Int(_), code::BIT, 0) => whole(self, -1),
            (TypeDef::Int(_), code::BIT, 1 | 2) => whole(self, 0),
            (TypeDef::Int(_), code::OP | code::PREFIX, 0) => whole(self, 0),
            (TypeDef::Int(_), code::OP | code::PREFIX, 1) => whole(self, 1),
            (TypeDef::Int(32), code::OP, 2) => whole(self, if unsigned { -1 } else { i64::from(i32::MAX) }),
            (TypeDef::Int(32), code::OP, 3) => whole(self, if unsigned { 0 } else { i64::from(i32::MIN) }),
            (TypeDef::Float, code::OP | code::PREFIX, 0) => Ok(self.f32(0x8000_0000)),
            (TypeDef::Float, code::OP | code::PREFIX, 1) => Ok(self.f32(1f32.to_bits())),
            (TypeDef::Float, code::OP, 2) => Ok(self.f32(f32::INFINITY.to_bits())),
            (TypeDef::Float, code::OP, 3) => Ok(self.f32(f32::NEG_INFINITY.to_bits())),
            (of, ..) => Err(format!("wave operation {asked} of kind {which} on {of:?}")),
        }
    }
}

#[cfg(test)]
#[path = "halves_tests.rs"]
mod tests;
