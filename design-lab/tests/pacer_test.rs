// rustc --edition=2024 --test design-lab/tests/pacer_test.rs -o "$DEVTMP/.../pacer_test"
include!("../pacer.rs");

use std::time::{Duration, Instant};

#[test]
fn high_refresh_does_not_round_down_to_an_integer_divisor() {
    for hz in [60, 90, 120, 144, 165, 240, 360] {
        let start = Instant::now();
        let mut pacer = LabPacer::default();
        let mut at = start;
        let mut frames = 0;
        while at < start + Duration::from_secs(10) {
            if !pacer.grant(at) {
                at = pacer.deferred.unwrap();
                if at >= start + Duration::from_secs(10) {
                    break;
                }
                assert!(pacer.grant(at));
            }
            assert!(pacer.deferred.is_none());
            frames += 1;
            pacer.presented(at);
            let next = ((at - start).as_nanos() * hz / 1_000_000_000) + 1;
            at = start + Duration::from_nanos((next * 1_000_000_000).div_ceil(hz) as u64);
        }
        assert_eq!(frames, 10 * hz.min(120), "{hz} Hz");
    }
}

#[test]
fn repeated_input_cannot_advance_or_postpone_a_grant() {
    let mut pacer = LabPacer::default();
    let start = Instant::now();
    let due = start + LabPacer::PERIOD;
    pacer.presented(start);
    for n in 1..=83 {
        assert!(!pacer.grant(start + Duration::from_micros(n * 100)));
        assert_eq!(pacer.deferred, Some(due));
    }
    assert!(pacer.grant(due));
    assert_eq!(pacer.deferred, None);
}

#[test]
fn jitter_does_not_drift_and_stalls_do_not_build_up_credit() {
    let start = Instant::now();
    let mut pacer = LabPacer::default();
    pacer.presented(start);
    for n in 1..=1200 {
        let slot = start + n * LabPacer::PERIOD;
        let now = slot + Duration::from_micros((n * 71 % 700) as u64);
        assert!(pacer.grant(now));
        assert_eq!(pacer.sample(now), slot);
        pacer.presented(now);
    }
    let later = start + Duration::from_secs(20);
    assert!(pacer.grant(later));
    assert_eq!(pacer.sample(later), later);
    pacer.presented(later);
    assert!(!pacer.grant(later + Duration::from_millis(8)));
}

#[test]
fn variable_render_cost_does_not_shift_the_grid() {
    let start = Instant::now();
    let mut pacer = LabPacer::default();
    for i in 0..100 {
        let slot = start + LabPacer::PERIOD * i;
        let grant = if i % 2 == 0 {
            slot
        } else {
            slot + Duration::from_millis(5)
        };
        assert!(pacer.grant(grant));
        pacer.presented(grant + Duration::from_millis(4));
        assert_eq!(pacer.next, Some(slot + LabPacer::PERIOD));
    }
}
