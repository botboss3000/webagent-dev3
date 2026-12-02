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
    sampler.configure(&settings(Sampling::UnderLoad), 10, 1);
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
    sampler.configure(&settings(Sampling::UnderLoad), 10, 1);
    // Configured: the mode and ceiling changed once.
    assert!(sampler.take_row().is_some());
    // An idle loop: the same settings and load again give nothing to write.
    sampler.configure(&settings(Sampling::UnderLoad), 10, 1);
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
    sampler.configure(&settings(Sampling::Always), 10, 1);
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
    sampler.configure(&settings(Sampling::Always), 10, 1);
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
        sampler.configure(&settings, 10, 1);
        for _ in 0..20 {
            for kind in KINDS {
                assert!(sampler.check(kind, true, 0));
                assert!(sampler.step_top(0));
            }
        }
    }
}

#[test]
fn a_step_top_reads_only_when_a_due_kind_wanted_a_starting_point() {
    let sampler = Sampler::new();
    sampler.configure(
        &RevisionShadow {
            sample_every: 3,
            ..settings(Sampling::Always)
        },
        10,
        1,
    );
    // Every kind is due, but none has asked yet: no read.
    assert!(!sampler.step_top(0));
    // The fence's due check finds no starting point: skipped, and the fence is wanted.
    assert!(!sampler.check(Kind::Fence, false, 0));
    assert!(sampler.wanted(Kind::Fence));
    assert!(sampler.step_top(0));
    // Its next check has one: compared, the mark cleared, then 2 checks wait.
    assert!(sampler.check(Kind::Fence, true, 0));
    assert!(!sampler.wanted(Kind::Fence));
    assert!(!sampler.step_top(0));
    assert!(!sampler.check(Kind::Fence, false, 0));
    assert!(!sampler.check(Kind::Fence, false, 0));
    assert!(!sampler.step_top(0));
    // Due again: one check asks, the next step reads.
    assert!(!sampler.check(Kind::Fence, false, 0));
    assert!(sampler.step_top(0));
}

#[test]
fn sampling_switching_off_clears_the_wanted_marks() {
    let sampler = Sampler::new();
    sampler.configure(&settings(Sampling::UnderLoad), 10, 1);
    sampler.note_in_flight(9);
    assert!(!sampler.check(Kind::ModelReturn, false, 0));
    assert!(sampler.wanted(Kind::ModelReturn));
    sampler.note_in_flight(0);
    assert!(sampler.refresh(1_000));
    assert!(!sampler.refresh(61_000));
    assert!(!sampler.wanted(Kind::ModelReturn));
}

#[test]
fn the_gauge_reads_runs_in_flight_against_this_loops_share_of_the_limit() {
    assert_eq!(share(10, 1), 10);
    assert_eq!(share(10, 2), 5);
    assert_eq!(share(10, 4), 3);
    assert_eq!(share(2, 4), 1);
    assert_eq!(share(0, 4), 0);
    for (loops, on_at, off_below) in [(1u32, 8usize, 7usize), (2, 4, 3), (4, 3, 2)] {
        let sampler = Sampler::new();
        sampler.configure(&settings(Sampling::UnderLoad), 10, loops);
        sampler.note_in_flight(off_below);
        assert!(
            !sampler.refresh(0),
            "{loops} loops: {off_below} runs switched sampling on"
        );
        sampler.note_in_flight(on_at);
        assert!(
            sampler.refresh(1_000),
            "{loops} loops: {on_at} runs left sampling off"
        );
        assert_eq!(sampler.state().ceiling, share(10, loops));
    }
    // No limit: never on, whatever the load.
    let sampler = Sampler::new();
    sampler.configure(&settings(Sampling::UnderLoad), 0, 4);
    sampler.note_in_flight(50);
    assert!(!sampler.refresh(0));
}

#[test]
fn a_kind_that_never_occurs_forces_no_step_top_reads() {
    let sampler = Sampler::new();
    sampler.configure(&settings(Sampling::Always), 10, 1);
    // Model steps only: a step top, then its fence check; the tool kinds never occur.
    let (mut reads, mut compared) = (0, 0);
    for _ in 0..110 {
        let read = sampler.step_top(0);
        reads += u32::from(read);
        compared += u32::from(sampler.check(Kind::Fence, read, 0));
    }
    // One fence compared per window of sample_every checks plus the one that asked: 1 in 11.
    assert_eq!(compared, 10);
    assert_eq!(reads, 10);
    // A tool kind that starts to occur compares at its second check, then 1 in 10.
    let mut tool = Vec::new();
    for _ in 0..21 {
        let read = sampler.step_top(0);
        tool.push(sampler.check(Kind::ToolCheck, read, 0));
    }
    assert_eq!(tool.iter().position(|c| *c), Some(1));
    assert_eq!(tool.iter().filter(|c| **c).count(), 2);
}

/// Always sampling, one check in 10.
fn sampling_one_in_ten() -> Sampler {
    let sampler = Sampler::new();
    sampler.configure(&settings(Sampling::Always), 10, 1);
    sampler
}

#[test]
fn a_kind_that_occurs_once_while_due_causes_at_most_four_step_top_reads() {
    let sampler = sampling_one_in_ten();
    assert!(!sampler.check(Kind::ApprovedDispatch, false, 0));
    let reads = (0..100).filter(|_| sampler.step_top(0)).count();
    assert_eq!(reads, WANTED_READS as usize);
    assert!(!sampler.wanted(Kind::ApprovedDispatch));
    // The kind waits sample_every - 1 more of its own checks before it is due again.
    assert_eq!(sampler.waiting(Kind::ApprovedDispatch), 9);
}

/// One run alternating a model step (fence, model return) and a tool step (tool decision, tool
/// check), with an approved dispatch every `rare` steps (0 = never). Returns the step-top reads,
/// the reads made while only the approved dispatch was wanted, and compared/occurred per kind.
fn alternate(sampler: &Sampler, steps: usize, rare: usize) -> (usize, usize, [[u32; 2]; 5]) {
    let (mut reads, mut rare_reads, mut counts) = (0, 0, [[0u32; 2]; 5]);
    for step in 0..steps {
        let only_rare = sampler.wanted(Kind::ApprovedDispatch)
            && KINDS
                .iter()
                .all(|kind| *kind == Kind::ApprovedDispatch || !sampler.wanted(*kind));
        let read = sampler.step_top(0);
        reads += usize::from(read);
        rare_reads += usize::from(read && only_rare);
        let mut kinds = if step % 2 == 0 {
            vec![Kind::Fence, Kind::ModelReturn]
        } else {
            vec![Kind::ToolDecision, Kind::ToolCheck]
        };
        if rare > 0 && step % rare == rare - 1 {
            kinds.push(Kind::ApprovedDispatch);
        }
        for kind in kinds {
            counts[kind as usize][1] += 1;
            counts[kind as usize][0] += u32::from(sampler.check(kind, read, 0));
        }
    }
    (reads, rare_reads, counts)
}

#[test]
fn one_run_alternating_model_and_tool_steps_compares_each_kind_about_one_in_ten() {
    let sampler = sampling_one_in_ten();
    let (reads, _, counts) = alternate(&sampler, 2000, 0);
    for kind in [
        Kind::Fence,
        Kind::ModelReturn,
        Kind::ToolDecision,
        Kind::ToolCheck,
    ] {
        let [compared, occurred] = counts[kind as usize];
        assert_eq!(occurred, 1000);
        // Measured: 96 of 1000 (1 in 10.4): a due kind asks once, then compares.
        assert!(
            (83..=106).contains(&compared),
            "{kind:?}: {compared} of 1000"
        );
    }
    // Far fewer step-top reads than steps (measured 192 of 2000).
    assert!(reads <= 250, "{reads} step-top reads in 2000 steps");
}

#[test]
fn a_rare_kind_costs_at_most_four_reads_per_sample_every_occurrences() {
    let sampler = sampling_one_in_ten();
    let (_, rare_reads, counts) = alternate(&sampler, 5000, 50);
    let occurred = counts[Kind::ApprovedDispatch as usize][1] as usize;
    assert_eq!(occurred, 100);
    // Measured: 36 reads caused by the rare kind alone for its 100 occurrences.
    assert!(
        rare_reads <= WANTED_READS as usize * occurred / 10,
        "{rare_reads} reads for {occurred} occurrences"
    );
}
