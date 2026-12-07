//! Non-destructive analysis orchestration.
//!
//! Each target's `detect` and `analyze` run in isolation: an error or panic
//! in one target produces a Failed result for that target and never stops the
//! rest. Targets are analyzed on several threads at once, because most of the
//! time goes to starting tools and measuring folders; results come back in
//! target order.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use crate::model::{Operation, Status, Target, TargetResult};

/// The number of threads that analyze targets at the same time.
pub const ANALYSIS_THREADS: usize = 4;

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        text.to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "unexpected error".to_string()
    }
}

pub fn analyze_target(target: &dyn Target) -> TargetResult {
    let started = Instant::now();
    let id = &target.meta().id;
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<TargetResult, String> {
        let detection = target.detect()?;
        if !detection.available {
            let message = if detection.details.is_empty() {
                "Not detected.".to_string()
            } else {
                format!("Not detected: {}", detection.details)
            };
            return Ok(TargetResult::new(id, Operation::Analyze, Status::Skipped, &message));
        }
        let analysis = target.analyze()?;
        let mut result = TargetResult::new(id, Operation::Analyze, Status::AnalysisOnly, &analysis.details);
        result.estimated_bytes = analysis.estimated_bytes;
        Ok(result)
    }));
    let mut result = match outcome {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => {
            TargetResult::new(id, Operation::Analyze, Status::Failed, &format!("Analysis failed: {error}"))
        }
        Err(payload) => TargetResult::new(
            id,
            Operation::Analyze,
            Status::Failed,
            &format!("Analysis failed: {}", panic_message(payload.as_ref())),
        ),
    };
    result.duration = Some(started.elapsed());
    result
}

/// Analyzes `targets` (in parallel when there are several) and returns the
/// results in the same order. `progress` is told what is being analyzed, as
/// "Analyzing <names> (<n> of <total>)", whenever that changes; it may be
/// called from several threads.
pub fn analyze_all(targets: &[&dyn Target], progress: &(dyn Fn(&str) + Sync)) -> Vec<TargetResult> {
    let total = targets.len();
    let threads = ANALYSIS_THREADS.min(total);
    if threads <= 1 {
        return targets
            .iter()
            .enumerate()
            .map(|(index, t)| {
                progress(&format!("Analyzing {} ({} of {total})", t.meta().name, index + 1));
                analyze_target(*t)
            })
            .collect();
    }

    // The targets being analyzed, in the order they started, and how many
    // are done (Invoke-ResikParallelAnalysis names every running target).
    let running: Mutex<(Vec<usize>, usize)> = Mutex::new((Vec::new(), 0));
    let report = |state: &(Vec<usize>, usize)| {
        if state.0.is_empty() {
            return;
        }
        let names: Vec<&str> = state.0.iter().map(|&i| targets[i].meta().name.as_str()).collect();
        progress(&format!("Analyzing {} ({} of {total})", names.join(", "), (state.1 + 1).min(total)));
    };
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<TargetResult>>> = Mutex::new(vec![None; total]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some(target) = targets.get(index) else { break };
                    {
                        let mut state = running.lock().unwrap_or_else(|e| e.into_inner());
                        state.0.push(index);
                        report(&state);
                    }
                    let result = analyze_target(*target);
                    results.lock().unwrap_or_else(|e| e.into_inner())[index] = Some(result);
                    let mut state = running.lock().unwrap_or_else(|e| e.into_inner());
                    state.0.retain(|&i| i != index);
                    state.1 += 1;
                    report(&state);
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .zip(targets)
        .map(|(result, target)| result.unwrap_or_else(|| analyze_target(*target)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::testing::FakeTarget;
    use crate::model::{Analysis, Detection};

    #[test]
    fn detected_target_is_analysis_only_with_estimate() {
        let target = FakeTarget::new("uv", Some(42))
            .with_analyze(|| Ok(Analysis { estimated_bytes: Some(42), details: "Cache: C:\\x".to_string() }));
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::AnalysisOnly);
        assert_eq!(result.estimated_bytes, Some(42));
        assert_eq!(result.message, "Cache: C:\\x");
        assert_eq!(result.operation, Operation::Analyze);
        assert!(result.duration.is_some());
    }

    #[test]
    fn missing_tool_is_skipped_as_not_detected() {
        let target = FakeTarget::new("uv", None).with_detect(|| Ok(Detection::missing("uv was not found on PATH.")));
        let result = analyze_target(&target);
        assert_eq!(result.status, Status::Skipped);
        assert_eq!(result.message, "Not detected: uv was not found on PATH.");
        let bare = FakeTarget::new("uv", None).with_detect(|| Ok(Detection::missing("")));
        assert_eq!(analyze_target(&bare).message, "Not detected.");
    }

    #[test]
    fn errors_and_panics_are_isolated() {
        let failing = FakeTarget::new("a", None).with_analyze(|| Err("cannot read".to_string()));
        let panicking = FakeTarget::new("b", None).with_detect(|| panic!("boom"));
        let fine = FakeTarget::new("c", Some(1));
        let fine2 = FakeTarget::new("d", Some(2));
        let fine3 = FakeTarget::new("e", Some(3));
        let targets: Vec<&dyn Target> = vec![&failing, &panicking, &fine, &fine2, &fine3];
        let results = analyze_all(&targets, &|_| {});
        let ids: Vec<&str> = results.iter().map(|r| r.target_id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c", "d", "e"]);
        assert_eq!(results[0].status, Status::Failed);
        assert_eq!(results[0].message, "Analysis failed: cannot read");
        assert_eq!(results[1].status, Status::Failed);
        assert_eq!(results[1].message, "Analysis failed: boom");
        assert_eq!(results[4].estimated_bytes, Some(3));
    }

    #[test]
    fn reports_each_target_with_its_number() {
        let one = FakeTarget::new("one", None);
        let messages = Mutex::new(Vec::new());
        analyze_all(&[&one], &|m| messages.lock().unwrap().push(m.to_string()));
        assert_eq!(messages.into_inner().unwrap(), vec!["Analyzing Fake one (1 of 1)"]);

        let targets: Vec<FakeTarget> = ["a", "b", "c", "d", "e"].iter().map(|id| FakeTarget::new(id, None)).collect();
        let refs: Vec<&dyn Target> = targets.iter().map(|t| t as &dyn Target).collect();
        let messages = Mutex::new(Vec::new());
        analyze_all(&refs, &|m| messages.lock().unwrap().push(m.to_string()));
        let messages = messages.into_inner().unwrap();
        for id in ["a", "b", "c", "d", "e"] {
            assert!(messages.iter().any(|m| m.starts_with("Analyzing ") && m.contains(&format!("Fake {id}"))));
        }
        assert!(messages.iter().all(|m| m.ends_with(" of 5)")));
    }

    #[test]
    fn analyzes_targets_concurrently() {
        let make = |id: &str| {
            FakeTarget::new(id, Some(1)).with_analyze(|| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                Ok(Analysis::default())
            })
        };
        let targets: Vec<FakeTarget> = ["a", "b", "c", "d"].iter().map(|id| make(id)).collect();
        let refs: Vec<&dyn Target> = targets.iter().map(|t| t as &dyn Target).collect();
        let started = Instant::now();
        let results = analyze_all(&refs, &|_| {});
        assert_eq!(results.len(), 4);
        assert!(started.elapsed() < std::time::Duration::from_millis(1000));
    }
}
