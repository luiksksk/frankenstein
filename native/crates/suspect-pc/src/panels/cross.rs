//! The cross hair in the middle of the picture, for whoever points at a fault of it ([`crate::screenshot::aim`]).
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::Pane;

static SEEN: AtomicBool = AtomicBool::new(false);

/// Shows it, or takes it away.
pub(crate) fn show(on: bool) {
    SEEN.store(on, Relaxed);
    super::changed();
}

pub(crate) fn seen() -> bool {
    SEEN.load(Relaxed)
}

/// White with a black edge, so that it is seen over anything; the middle is open: there is what is pointed at.
pub(super) fn pane(picture: [u32; 2]) -> Pane {
    const WHITE: u32 = 0xffff_ffff;
    const BLACK: u32 = 0xff00_0000;
    let arm = (picture[1] / 45).max(12) as i32;
    let gap = (arm / 4).max(3);
    let size = 2 * arm + 1;
    // How far a texel is from the arms: 0 is on one, 1 beside it.
    let from_arm = |x: i32, y: i32| {
        let along = x.abs().max(y.abs());
        let beside = x.abs().min(y.abs());
        beside.max(gap - along).max(along - (arm - 1))
    };
    let texel = |n: i32| match from_arm(n % size - arm, n / size - arm) {
        ..=0 => WHITE,
        1 => BLACK,
        _ => 0,
    };
    let at = [0, 1].map(|i| (picture[i] / 2).saturating_sub(arm as u32));
    Pane { at, size: [size as u32; 2], texels: (0..size * size).map(texel).collect() }
}

#[cfg(test)]
#[test]
fn its_middle_is_open_and_lies_on_the_pictures() {
    for picture in [[1920, 1080], [1280, 720], [3840, 2160], [640, 360]] {
        let p = pane(picture);
        let of = |x: u32, y: u32| p.texels[(y * p.size[0] + x) as usize];
        let middle = p.size[0] / 2;
        assert_eq!([p.at[0] + middle, p.at[1] + middle], [picture[0] / 2, picture[1] / 2]);
        assert_eq!((of(middle, middle), of(middle + 1, middle)), (0, 0), "what is pointed at is not covered");
        assert_eq!((of(1, middle), of(middle, 1), of(1, middle + 1)), (0xffff_ffff, 0xffff_ffff, 0xff00_0000));
        assert_eq!((of(0, 0), p.texels.len()), (0, (p.size[0] * p.size[1]) as usize));
    }
}