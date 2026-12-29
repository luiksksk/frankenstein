use super::super::super::{Attr, Bin, Module, Op, Term, V};

/// A program that asks its wave one thing; `ask`: the operation, its result's bits (0: the four words of a ballot) and what stands behind its code.
fn asking(name: &str, code: u32, bits: u32, more: impl FnOnce(&mut Module, V) -> Vec<V>) -> Module {
    let mut m = Module::default();
    let (void, i32t) = (m.void(), m.int(32));
    let main = m.func_ty(void, vec![]);
    m.ptr(main);
    m.function("main", main, None, true);
    let b = m.new_block();
    let thread = m.emit_dx_op(b, "flattenedThreadIdInGroup.i32", Attr::ReadNone, i32t, 96, &[]);
    let args = more(&mut m, thread);
    let result = if bits == 0 { m.named_struct("dx.types.fouri32", vec![i32t; 4]) } else { m.int(bits) };
    let said = m.emit_dx_op(b, name, Attr::NoUnwind, result, code, &args);
    let words = if bits == 0 { vec![m.extract(b, said, 0), m.extract(b, said, 1)] } else { vec![said] };
    for word in words {
        let of = m.type_of(word);
        let sink = m.func_ty(void, vec![i32t, of]);
        m.ptr(sink);
        let sink = m.function("dx.op.sink", sink, Some(Attr::NoUnwind), false);
        let zero = m.i32(0);
        m.call(b, sink, vec![zero, word]);
    }
    m.terminate(b, Term::Ret);
    m
}

/// How often block 0 calls each function, by name.
fn calls(m: &Module, name: &str) -> usize {
    m.blocks[0].body.iter().filter(|&&i| matches!(&m.insts[i as usize].op, Op::Call(f, _) if m.funcs[*f as usize].name == name)).count()
}

#[test]
fn the_first_lane_is_that_of_the_own_half() {
    let mut m = asking("waveReadLaneFirst.i32", 118, 32, |_, x| vec![x]);
    assert_eq!(m.halve_waves(), Ok(1));
    // Of both halves, by lanes all threads have alike; the thread takes its own.
    let of = ["dx.op.waveReadLaneFirst.i32", "dx.op.waveReadLaneAt.i32", "dx.op.waveActiveBallot"].map(|name| calls(&m, name));
    assert_eq!(of, [0, 2, 1]);
    m.write();
}

#[test]
fn a_ballot_is_one_word_and_its_others_are_nought() {
    let mut m = asking("waveActiveBallot", 116, 0, |m, _| vec![m.bool(true)]);
    assert_eq!(m.halve_waves(), Ok(1));
    let told: Vec<V> = m.blocks[0]
        .body
        .iter()
        .filter_map(|&i| match &m.insts[i as usize].op {
            Op::Call(f, args) if m.funcs[*f as usize].name == "dx.op.sink" => Some(args[1]),
            _ => None,
        })
        .collect();
    let V::Inst(own) = told[0] else { panic!("the own half's word") };
    assert!(matches!(m.insts[own as usize].op, Op::Select(..)));
    assert_eq!(m.int_k(told[1]), Some((32, 0)));
    m.write();
}

#[test]
fn a_sum_leaves_the_other_half_out() {
    for (name, code, kind) in [("waveActiveOp.i32", 119, 0), ("waveActiveOp.i32", 119, 3), ("wavePrefixOp.i32", 121, 0), ("waveActiveBit.i32", 120, 1)] {
        let mut m = asking(name, code, 32, |m, x| if code == 120 { vec![x, m.i8(kind)] } else { vec![x, m.i8(kind), m.i8(1)] });
        assert_eq!(m.halve_waves(), Ok(1), "{name}");
        assert_eq!(calls(&m, &format!("dx.op.{name}")), 2, "{name}");
        m.write();
    }
}

#[test]
fn a_lane_that_is_named_is_the_same_of_the_own_half() {
    // (One the code names: both are read. Else its number is turned.)
    for fixed in [true, false] {
        let mut m = asking("waveReadLaneAt.i32", 117, 32, |m, x| if fixed { vec![x, m.i32(33)] } else { vec![x, x] });
        assert_eq!(m.halve_waves(), Ok(1));
        assert_eq!(calls(&m, "dx.op.waveReadLaneAt.i32"), if fixed { 2 } else { 1 });
        let ors = m.blocks[0].body.iter().filter(|&&i| matches!(m.insts[i as usize].op, Op::Bin(Bin::Or, ..))).count();
        assert_eq!(ors, usize::from(!fixed));
        m.write();
    }
}

#[test]
fn a_program_that_asks_nothing_stays_as_it_is_and_a_wave_has_32_lanes() {
    let mut m = asking("quadReadLaneAt.i32", 122, 32, |m, x| vec![x, m.i32(1)]);
    let before = m.write();
    assert_eq!(m.halve_waves(), Ok(0));
    assert_eq!(m.write(), before);
    let mut m = asking("waveGetLaneCount", 112, 32, |_, _| vec![]);
    m.waves_have_32_lanes();
    assert_eq!(calls(&m, "dx.op.waveGetLaneCount"), 0);
    m.write();
}
