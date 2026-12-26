// SPDX-FileCopyrightText: 2026 keepvaibin
// SPDX-License-Identifier: GPL-3.0-only
//! How the tests that hold a time to its size take their times.

use std::time::Duration;

/// Each size's fastest time, the sizes in turn in each round: load on the machine (the other tests beside this one, a
/// busy CI runner) falls on every size, not on the larger alone. One round is enough when it is in step (the second
/// size under eight times the first, as the tests ask); otherwise up to five are taken, so a slow spell passes and a
/// time that truly grows too fast stays.
pub fn in_turn<T: Copy, const N: usize>(sizes: [T; N], mut time: impl FnMut(T) -> Duration) -> [Duration; N] {
    let mut took = [Duration::MAX; N];
    for _ in 0..5 {
        for (k, size) in sizes.into_iter().enumerate() {
            took[k] = took[k].min(time(size));
        }
        if took[1] < took[0] * 8 {
            break;
        }
    }
    took
}
