//! Bounded, resumable steps for the Brain cache rebuild.
//!
//! A long replay (history validation, each domain's replay, fact emission) is
//! split into a stepper that does at most `budget` units of work per call and
//! keeps a cursor between calls. Each stepper's monolithic function stays as a
//! thin wrapper that runs the stepper to completion with [`UNBOUNDED`] and a
//! handle that is never cancelled, so there is one source of truth.

use super::query::CancelHandle;

/// A budget that never limits a step: used by the monolithic wrappers.
pub(crate) const UNBOUNDED: usize = usize::MAX;

/// What one call to a stepper did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepStatus<T> {
    /// Processed `units` units of work (never more than the budget) and has
    /// more to do. A stepper that sees a cancel stops early and returns `More`
    /// with the units done so far; it stays resumable, and the caller decides
    /// what a cancel means.
    More { units: usize },
    /// Finished after processing `units` units of work in this call.
    Done { value: T, units: usize },
}

/// Runs a step function to completion, for the monolithic wrappers.
///
/// Panics if a step reports more units than its budget, so the bound is
/// checked on every existing caller and test.
pub(crate) fn run_to_completion<T, E>(
    budget: usize,
    cancel: &CancelHandle,
    mut step: impl FnMut(usize, &CancelHandle) -> Result<StepStatus<T>, E>,
) -> Result<T, E> {
    assert!(budget >= 1, "a step budget must be at least 1");
    loop {
        match step(budget, cancel)? {
            StepStatus::More { units } => {
                assert!(
                    units <= budget,
                    "a step did {units} units with budget {budget}"
                );
            }
            StepStatus::Done { value, units } => {
                assert!(
                    units <= budget,
                    "a step did {units} units with budget {budget}"
                );
                return Ok(value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_to_completion_drives_a_stepper_and_checks_the_budget() {
        let cancel = CancelHandle::default();
        let mut left = 5usize;
        let total = run_to_completion(2, &cancel, |budget, _| {
            let units = left.min(budget);
            left -= units;
            Ok::<_, ()>(if left == 0 {
                StepStatus::Done { value: 5, units }
            } else {
                StepStatus::More { units }
            })
        });
        assert_eq!(total, Ok(5));
    }
}
