//! Sampling under load: the gauge with a fake clock and the per-kind countdown, each on a
//! local value (no process statics, no sleeps), so the tests hold at any thread count.
use super::*;

fn settings(sampling: Sampling) -> RevisionShadow {
    RevisionShadow {
        sampling,
        ..RevisionShadow::default()
    }
}

/// The gauge after each (runs in flight of 10, now in seconds) observation.
fn walk(settings: &RevisionShadow, steps: &[(u64, i64)]) -> Vec<bool> {
    let mut state = Gauge::default();
    steps
        .iter()
        .map(|(in_flight, seconds)| {
            state = next(state, *in_flight, 10, settings, seconds * 1000);
            state.on
        })
        .collect()
}

#[test]
fn sampling_starts_at_high_and_ends_only_after_the_hold_below_low() {
    let under_load = settings(Sampling::UnderLoad);
    assert_eq!(
        walk(
            &under_load,
            &[
                (7, 0),   // 70 %: below high, stays off
                (8, 1),   // 80 %: on
                (7, 2),   // between low and high: stays on
                (5, 10),  // below low: hold starts
                (5, 69),  // 59 s below: still on
                (6, 70),  // back at 60 %: the hold resets
                (5, 80),  // below again: a new hold
                (5, 139), // 59 s: still on
                (5, 140), // 60 s continuously below: off
                (7, 141), // between: stays off (no flicker)
                (10, 142),
            ]
        ),
        [false, true, true, true, true, true, true, true, false, false, true]
    );
}

#[test]
fn no_ceiling_reads_as_no_load_and_the_master_value_overrides_load() {
    let under_load = settings(Sampling::UnderLoad);
    assert!(!next(Gauge::default(), 50, 0, &under_load, 0).on);
    let busy = Gauge {
        on: true,
        below_since_ms: None,
    };
    assert!(!next(busy, 10, 10, &settings(Sampling::Off), 0).on);
    assert!(next(Gauge::default(), 0, 10, &settings(Sampling::Always), 0).on);
    // A zero hold ends sampling at the first observation below low.
    let quick = RevisionShadow {
        hold_seconds: 0,
        ..under_load
    };
    assert!(!next(busy, 0, 10, &quick, 5).on);
}

#[test]
fn the_sampler_follows_published_load_with_its_clock() {
    let sampler = Sampler::new();
    // Until configured (the API process), every check is compared.
    assert!(!sampler.refresh(0));
    sampler.configure(&settings(Sampling::UnderLoad), 10);
    sampler.note_in_flight(9);
    assert!(sampler.refresh(1_000));
    assert!(sampler.flipped());
    assert!(sampler.take_row().is_some_and(|row| row.on));
    sampler.note_in_flight(2);
    assert!(sampler.refresh(2_000));
    assert!(sampler.refresh(61_999));
    assert!(!sampler.refresh(62_000));
    assert!(sampler.flipped());
    assert_eq!(
        sampler.take_row(),
        Some(LoopRow {
            on: false,
            since_ms: 62_000,
            in_flight: 2,
            ceiling: 10,
            mode: 1
        })
    );
}

#[test]
fn the_loop_row_is_taken_only_after_a_change_and_both_flags_clear() {
    let sampler = Sampler::new();
    sampler.configure(&settings(Sampling::UnderLoad), 10);
    // Configured: the mode and ceiling changed once.
    assert!(sampler.take_row().is_some());
    // An idle loop: the same settings and load again give nothing to write.
    sampler.configure(&settings(Sampling::UnderLoad), 10);
    sampler.note_in_flight(0);
    assert!(!sampler.refresh(5_000));
    assert!(sampler.take_row().is_none());
    // A flip sets both the immediate and the regular flag; one take clears both.
    sampler.note_in_flight(9);
    assert!(sampler.refresh(6_000));
    assert!(sampler.flipped());
    assert!(sampler.take_row().is_some());
    assert!(!sampler.flipped());
    assert!(sampler.take_row().is_none());
    // A failed write is retried at the next regular flush, not at once.
    sampler.retry_row();
    assert!(!sampler.flipped());
    assert!(sampler.take_row().is_some());
}

#[test]
fn each_kind_compares_one_check_in_sample_every() {
    let sampler = Sampler::new();
    sampler.configure(&settings(Sampling::Always), 10);
    let mut compared = [0u32; 5];
    // 30 checks of every kind, interleaved.
    for _ in 0..30 {
        for kind in KINDS {
            if sampler.check(kind, true, 0) {
                compared[kind as usize] += 1;
            }
        }
    }
    assert_eq!(compared, [3; 5]);
    // A due kind without a starting point is skipped and stays due for its next check.
    let sampler = Sampler::new();
    sampler.configure(&settings(Sampling::Always), 10);
    assert!(!sampler.check(Kind::ModelReturn, false, 0));
    assert_eq!(sampler.waiting(Kind::ModelReturn), 0);
    assert!(sampler.check(Kind::ModelReturn, true, 0));
    assert_eq!(sampler.waiting(Kind::ModelReturn), 9);
}

#[test]
fn sample_every_one_and_sampling_off_compare_every_check() {
    for settings in [
        RevisionShadow {
            sample_every: 1,
            ..settings(Sampling::Always)
        },
        settings(Sampling::Off),
    ] {
        let sampler = Sampler::new();
        sampler.configure(&settings, 10);
        for _ in 0..20 {
            for kind in KINDS {
                assert!(sampler.check(kind, true, 0));
                assert!(sampler.step_top(0));
            }
        }
    }
}

#[test]
fn a_step_top_reads_its_starting_point_only_while_some_kind_is_due() {
    let sampler = Sampler::new();
    sampler.configure(
        &RevisionShadow {
            sample_every: 3,
            ..settings(Sampling::Always)
        },
        10,
    );
    assert!(sampler.step_top(0));
    for kind in KINDS {
        assert!(sampler.check(kind, true, 0));
    }
    // Every kind waits 2 checks: no starting point is needed.
    assert!(!sampler.step_top(0));
    assert!(!sampler.check(Kind::Fence, false, 0));
    assert!(!sampler.check(Kind::Fence, false, 0));
    // The fence is due again: the next step top reads.
    assert!(sampler.step_top(0));
}
