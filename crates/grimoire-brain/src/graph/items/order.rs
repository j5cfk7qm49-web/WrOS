//! Lexicographic ordering keys and sibling-anchor positioning.

use super::{OrderKey, Parent, Placement, PlacementId, Position};

/// Result of computing a placement position relative to current siblings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionPlan {
    pub position: Position,
    /// True when the requested anchor is missing or tied with its successor
    /// and the plan falls back to appending at the end.
    pub stale_anchor: bool,
}

impl OrderKey {
    /// Initial key for the first child in an empty parent.
    pub fn initial() -> Self {
        Self(vec![1])
    }

    /// Valid keys are nonempty and have a nonzero final component so any gap
    /// can always be split further.
    pub fn is_valid(&self) -> bool {
        !self.0.is_empty() && self.0.last().is_some_and(|last| *last != 0)
    }

    /// Compute a valid key strictly between `before` and `after` when possible.
    /// If `before` and `after` are equal (for example after concurrent inserts
    /// with the same key), returns `before` and relies on `PlacementId` tie-breaking.
    pub fn between(before: Option<&Self>, after: Option<&Self>) -> Self {
        match (before, after) {
            (None, None) => Self::initial(),
            (Some(left), None) => after_key(left),
            (None, Some(right)) => before_key(right),
            (Some(left), Some(right)) => {
                if left >= right {
                    return left.clone();
                }
                between_ordered(left, right)
            }
        }
    }
}

fn after_key(left: &OrderKey) -> OrderKey {
    if left.0.is_empty() {
        return OrderKey::initial();
    }
    let mut key = left.0.clone();
    if let Some(last) = key.last_mut() {
        if *last < u64::MAX {
            *last += 1;
        } else {
            key.push(1);
        }
    }
    OrderKey(key)
}

fn before_key(right: &OrderKey) -> OrderKey {
    let Some(first_nonzero) = right.0.iter().position(|&value| value > 0) else {
        return OrderKey::initial();
    };
    let mut key = right.0[..first_nonzero].to_vec();
    let value = right.0[first_nonzero];
    if value > 1 {
        key.push(value / 2);
    } else {
        key.push(0);
        key.push(1);
    }
    OrderKey(key)
}

fn between_ordered(left: &OrderKey, right: &OrderKey) -> OrderKey {
    let mut key = Vec::new();
    let max_len = left.0.len().max(right.0.len());
    for index in 0..=max_len {
        let a = left.0.get(index).copied().unwrap_or(0);
        let b = right.0.get(index).copied().unwrap_or(0);
        if a == b {
            key.push(a);
            continue;
        }
        // Since left < right, at the first differing index we have a < b.
        if b - a > 1 {
            key.push(a + (b - a) / 2);
            return OrderKey(key);
        }
        // Adjacent components (b == a + 1): keep `a` and extend above `left[index+1..]`.
        key.push(a);
        let mut tail = index + 1;
        loop {
            let next_a = left.0.get(tail).copied().unwrap_or(0);
            if next_a < u64::MAX {
                key.push(next_a + 1);
                return OrderKey(key);
            }
            key.push(u64::MAX);
            tail += 1;
        }
    }
    after_key(left)
}

// Historical translation still uses before_key. New prepends reserve enough
// room below a unit gap to avoid a new component on every insert.
fn planned_front(right: &OrderKey) -> OrderKey {
    let Some(index) = right.0.iter().position(|&value| value != 0) else {
        return OrderKey::initial();
    };
    let mut key = right.0[..index].to_vec();
    key.push(right.0[index] - 1);
    if right.0[index] == 1 {
        key.push(u64::MAX);
    }
    OrderKey(key)
}

/// Plan a position under `parent` after `after`, excluding `moving` if we are
/// repositioning an existing placement within the same parent.
pub fn plan_position(
    parent: Parent,
    siblings: &[&Placement],
    after: Option<PlacementId>,
    moving: Option<PlacementId>,
) -> PositionPlan {
    let active: Vec<&Placement> = siblings
        .iter()
        .copied()
        .filter(|placement| Some(placement.id) != moving)
        .collect();
    match after {
        None => {
            let first = active.first().map(|placement| &placement.position.order);
            PositionPlan {
                position: Position {
                    parent,
                    after: None,
                    order: first.map_or_else(OrderKey::initial, planned_front),
                },
                stale_anchor: false,
            }
        }
        Some(anchor) => {
            if let Some(index) = active.iter().position(|placement| placement.id == anchor)
                && active
                    .get(index + 1)
                    .is_none_or(|next| next.position.order != active[index].position.order)
            {
                let left = Some(&active[index].position.order);
                let right = active
                    .get(index + 1)
                    .map(|placement| &placement.position.order);
                PositionPlan {
                    position: Position {
                        parent,
                        after: Some(anchor),
                        order: OrderKey::between(left, right),
                    },
                    stale_anchor: false,
                }
            } else {
                // The anchor is gone or tied with its successor. Report the append fallback.
                let last = active.last();
                PositionPlan {
                    position: Position {
                        parent,
                        after: last.map(|placement| placement.id),
                        order: OrderKey::between(
                            last.map(|placement| &placement.position.order),
                            None,
                        ),
                    },
                    stale_anchor: true,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Lifecycle;
    use crate::model::{NodeId, OpId};

    fn sibling(clock: u64) -> Placement {
        let child = NodeId::Note(OpId { clock, device: 1 });
        Placement {
            id: PlacementId::Legacy(child),
            child,
            lifecycle: Lifecycle::Live,
            position: Position {
                parent: Parent::Root,
                order: OrderKey::initial(),
                after: None,
            },
        }
    }

    #[test]
    fn repeated_front_inserts_keep_keys_short() {
        let mut first = sibling(1);
        for _ in 0..24000 {
            let next = plan_position(Parent::Root, &[&first], None, None)
                .position
                .order;
            assert!(next.is_valid() && next < first.position.order && next.0.len() <= 2);
            first.position.order = next;
        }
        let mut old = vec![0; 128];
        old.push(1);
        first.position.order = OrderKey(old.clone());
        let next = plan_position(Parent::Root, &[&first], None, None)
            .position
            .order;
        assert!(next.is_valid() && next < first.position.order);
        assert_eq!(
            serde_json::from_slice::<OrderKey>(&serde_json::to_vec(&next).unwrap()).unwrap(),
            next
        );
        old.pop();
        old.extend([0, 1]);
        assert_eq!(
            OrderKey::between(None, Some(&first.position.order)),
            OrderKey(old)
        );
    }

    #[test]
    fn rc36_cr250_005_tied_positions_report_fallback() {
        let (left, right) = (sibling(1), sibling(2));
        let plan = plan_position(Parent::Root, &[&left, &right], Some(left.id), None);
        assert!(plan.stale_anchor);
    }
}
