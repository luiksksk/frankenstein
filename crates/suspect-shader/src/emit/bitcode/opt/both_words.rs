//! What a ballot says of all lanes, on a card whose waves have 64 of them.
//!
//! A console program of 32 lanes asks the first word of a ballot alone. A host may run it with 64 (AMD's driver does so with pixel programs, which
//! cannot ask for a width), and the second half of the wave is then heard by nobody:
//! - the first lane that is there: once the first 32 are gone there is no such bit, the lane read is none, and what is drawn is black in blocks
//!   (decals, lights);
//! - how many lanes, and whether any: "does a lane have other lights than the first one?" is answered no where the other one is in the second half,
//!   and all of them are lit by the first one's list.
//!
//! So where nobody reads a ballot's second word, that one is looked at too. (The first from an earlier port, the counts and the compares as
//! Hustler-AMD's patch of finished programs has them, by way of Tequila; origin: NOTICE.md.)
use std::collections::HashMap;

use super::{Bin, Inst, Module, Op, V, for_each_operand, pred};

/// What is asked of a ballot's first word.
#[derive(Clone, Copy)]
enum Asks {
    /// Where its first bit is.
    First,
    /// How many bits it has.
    Count,
    /// Whether it has any (or none).
    Any,
}

impl Module {
    /// `v` is a call of `name`: its arguments.
    fn arguments(&self, v: V, name: &str) -> Option<&[V]> {
        let V::Inst(i) = v else { return None };
        let Op::Call(f, args) = &self.insts[i as usize].op else { return None };
        (self.funcs[*f as usize].name == name).then_some(&args[..])
    }

    /// What instruction `reader` asks of `word`, if it is something known here.
    fn asks_of(&self, reader: u32, word: V) -> Option<Asks> {
        if let Op::Cmp(pred::EQ | pred::NE, a, b) = self.insts[reader as usize].op {
            let nothing = |v| matches!(self.int_k(v), Some((32, 0)));
            return (a == word && nothing(b) || b == word && nothing(a)).then_some(Asks::Any);
        }
        let &[code, x] = self.arguments(V::Inst(reader), "dx.op.unaryBits.i32")? else { return None };
        match self.int_k(code) {
            // `Countbits`, `FirstbitLo`.
            Some((32, 31)) if x == word => Some(Asks::Count),
            Some((32, 32)) if x == word => Some(Asks::First),
            _ => None,
        }
    }

    /// See the module. How many places were changed. (Behind all other passes: none of them knows this form.)
    pub(crate) fn look_at_both_ballot_words(&mut self) -> usize {
        let mut readers: HashMap<u32, Vec<u32>> = HashMap::new();
        for b in &self.blocks {
            for &i in b.phis.iter().chain(&b.body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(of) = v {
                        readers.entry(of).or_default().push(i);
                    }
                });
            }
        }
        // By the instruction that asks: the ballot, its first word, and what is asked of it.
        let mut found: HashMap<u32, (V, u32, Asks)> = HashMap::new();
        for &word in self.blocks.iter().flat_map(|b| &b.body) {
            let Op::Extract(ballot @ V::Inst(at), 0) = self.insts[word as usize].op else { continue };
            if self.arguments(ballot, "dx.op.waveActiveBallot").is_none() || readers[&at].iter().any(|&i| matches!(self.insts[i as usize].op, Op::Extract(_, 1))) {
                continue;
            }
            for &reader in readers.get(&word).into_iter().flatten() {
                if let Some(asks) = self.asks_of(reader, V::Inst(word)) {
                    found.insert(reader, (ballot, word, asks));
                }
            }
        }
        if found.is_empty() {
            return 0;
        }
        let (i1t, i32t, zero, n32) = (self.int(1), self.int(32), self.i32(0), self.i32(32));
        for b in 0..self.blocks.len() {
            if !self.blocks[b].body.iter().any(|i| found.contains_key(i)) {
                continue;
            }
            let old = std::mem::take(&mut self.blocks[b].body);
            let mut body = Vec::with_capacity(old.len() + 5);
            for i in old {
                if let Some(&(ballot, word, asks)) = found.get(&i) {
                    let word = V::Inst(word);
                    let was = self.insts[i as usize].op.clone();
                    let mut new = |ty, op| {
                        let at = self.insts.len() as u32;
                        self.insts.push(Inst { ty, op });
                        body.push(at);
                        V::Inst(at)
                    };
                    let second = new(i32t, Op::Extract(ballot, 1));
                    let is = match (asks, was) {
                        (Asks::Any, Op::Cmp(how, ..)) => Op::Cmp(how, new(i32t, Op::Bin(Bin::Or, word, second)), zero),
                        (Asks::Count, Op::Call(f, args)) => {
                            let low = new(i32t, Op::Call(f, vec![args[0], word]));
                            Op::Bin(Bin::Add, low, new(i32t, Op::Call(f, vec![args[0], second])))
                        }
                        (Asks::First, Op::Call(f, args)) => {
                            let low = new(i32t, Op::Call(f, vec![args[0], word]));
                            let high = new(i32t, Op::Call(f, vec![args[0], second]));
                            let high = new(i32t, Op::Bin(Bin::Add, high, n32));
                            let in_low = new(i1t, Op::Cmp(pred::NE, word, zero));
                            Op::Select(in_low, low, high)
                        }
                        _ => unreachable!("what was asked"),
                    };
                    self.insts[i as usize].op = is;
                }
                body.push(i);
            }
            self.blocks[b].body = body;
        }
        found.len()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Term};
    use super::*;

    /// A ballot's first bit is asked of its first word; `both`: the second word is read as well. The program, and the first bit.
    fn first_lane(both: bool) -> (Module, V) {
        let mut m = Module::default();
        let (void, i1t, i32t) = (m.void(), m.int(1), m.int(32));
        let main = m.func_ty(void, vec![]);
        m.ptr(main);
        m.function("main", main, None, true);
        let four = m.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let mut function = |name, result, takes, attr| {
            let of = m.func_ty(result, takes);
            m.ptr(of);
            m.function(name, of, Some(attr), false)
        };
        let ballot = function("dx.op.waveActiveBallot", four, vec![i32t, i1t], Attr::NoUnwind);
        let bits = function("dx.op.unaryBits.i32", i32t, vec![i32t, i32t], Attr::ReadNone);
        let sink = function("dx.op.sink", void, vec![i32t, i32t], Attr::NoUnwind);
        let b = m.new_block();
        let [n116, n32, zero] = [116, 32, 0].map(|n| m.i32(n));
        let yes = m.bool(true);
        let all = m.call(b, ballot, vec![n116, yes]);
        let word = m.extract(b, all, 0);
        let first = m.call(b, bits, vec![n32, word]);
        m.call(b, sink, vec![zero, first]);
        if both {
            let second = m.extract(b, all, 1);
            m.call(b, sink, vec![zero, second]);
        }
        m.terminate(b, Term::Ret);
        (m, first)
    }

    #[test]
    fn a_first_lane_of_the_first_word_alone_is_looked_for_in_both() {
        let (mut m, first) = first_lane(false);
        assert_eq!(m.look_at_both_ballot_words(), 1);
        let V::Inst(at) = first else { unreachable!() };
        let Op::Select(there, low, high) = m.insts[at as usize].op else { panic!("the first bit is chosen of two") };
        let op = |v: V| match v {
            V::Inst(i) => m.insts[i as usize].op.clone(),
            V::Const(_) | V::Func(_) | V::Global(_) => panic!("an instruction"),
        };
        assert!(matches!(op(there), Op::Cmp(pred::NE, ..)) && matches!(op(low), Op::Call(..)));
        let Op::Bin(Bin::Add, second, n32) = op(high) else { panic!("32 lanes further") };
        assert_eq!(m.int_k(n32), Some((32, 32)));
        let Op::Call(_, args) = op(second) else { panic!("the second word's first bit") };
        assert!(matches!(op(args[1]), Op::Extract(_, 1)));
        m.write();
        // Once is enough.
        assert_eq!(m.look_at_both_ballot_words(), 0);
    }

    #[test]
    fn who_reads_the_second_word_too_is_left_alone() {
        assert_eq!(first_lane(true).0.look_at_both_ballot_words(), 0);
    }

    /// How many lanes there are and whether any is, both of one first word: the program, the count and the compare.
    fn lanes_asked(how: u32) -> (Module, V, V) {
        let mut m = Module::default();
        let (void, i1t, i32t) = (m.void(), m.int(1), m.int(32));
        let main = m.func_ty(void, vec![]);
        m.ptr(main);
        m.function("main", main, None, true);
        let four = m.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let mut function = |name, result, takes, attr| {
            let of = m.func_ty(result, takes);
            m.ptr(of);
            m.function(name, of, Some(attr), false)
        };
        let ballot = function("dx.op.waveActiveBallot", four, vec![i32t, i1t], Attr::NoUnwind);
        let bits = function("dx.op.unaryBits.i32", i32t, vec![i32t, i32t], Attr::ReadNone);
        let sink = function("dx.op.sink", void, vec![i32t, i32t], Attr::NoUnwind);
        let b = m.new_block();
        let [n116, n31, zero, one] = [116, 31, 0, 1].map(|n| m.i32(n));
        let yes = m.bool(true);
        let all = m.call(b, ballot, vec![n116, yes]);
        let word = m.extract(b, all, 0);
        let count = m.call(b, bits, vec![n31, word]);
        let any = m.cmp(b, how as _, zero, word);
        let said = m.select(b, any, count, one);
        m.call(b, sink, vec![zero, said]);
        m.terminate(b, Term::Ret);
        (m, count, any)
    }

    #[test]
    fn a_count_and_a_compare_of_one_word_hear_both() {
        for how in [pred::EQ, pred::NE] {
            let (mut m, count, any) = lanes_asked(how as u32);
            assert_eq!(m.look_at_both_ballot_words(), 2);
            let op = |v: V| match v {
                V::Inst(i) => m.insts[i as usize].op.clone(),
                V::Const(_) | V::Func(_) | V::Global(_) => panic!("an instruction"),
            };
            let word_of = |v: V| match op(v) {
                Op::Extract(_, n) => n,
                _ => panic!("a word of the ballot"),
            };
            let Op::Bin(Bin::Add, low, high) = op(count) else { panic!("both counts") };
            let of = |v: V| match op(v) {
                Op::Call(_, args) => word_of(args[1]),
                _ => panic!("a count"),
            };
            assert_eq!((of(low), of(high)), (0, 1));
            let Op::Cmp(is, both, none) = op(any) else { panic!("a compare") };
            assert!(is == how && m.int_k(none) == Some((32, 0)));
            let Op::Bin(Bin::Or, low, high) = op(both) else { panic!("both words") };
            assert_eq!((word_of(low), word_of(high)), (0, 1));
            m.write();
            assert_eq!(m.look_at_both_ballot_words(), 0);
        }
    }
}
