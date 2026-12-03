use super::App;
use grimoire_core::days::DayCounts;
use grimoire_core::measure::count_words_without_footnotes;
use grimoire_core::project::{Kind, Node, Project};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DayTotals {
    pub(crate) total: usize,
    pub(super) without_footnotes: Option<usize>,
}

impl DayTotals {
    pub(super) fn project(project: &Project, split: bool) -> Self {
        let mut totals = Self {
            total: 0,
            without_footnotes: split.then_some(0),
        };
        for node in &project.nodes {
            let scene = Self::scene(node, split);
            totals.total += scene.total;
            if let Some(without) = &mut totals.without_footnotes {
                *without += scene.without_footnotes.unwrap_or(0);
            }
        }
        totals
    }

    pub(super) fn scene(node: &Node, split: bool) -> Self {
        let counted = is_counted_scene(node);
        let total = if counted { node.words() } else { 0 };
        let without_footnotes = split.then(|| {
            if counted && node.body.contains("[^") {
                count_words_without_footnotes(&node.body)
            } else {
                total
            }
        });
        Self {
            total,
            without_footnotes,
        }
    }

    fn project_without_footnotes(project: &Project) -> usize {
        project
            .nodes
            .iter()
            .filter(|node| is_counted_scene(node))
            .map(|node| count_words_without_footnotes(&node.body))
            .sum()
    }
}

impl App {
    pub(super) fn daily_progress(&self) -> DayCounts {
        match self.baseline.without_footnotes {
            Some(baseline) if !self.productivity.config.include_footnotes => counts(
                DayTotals::project_without_footnotes(&self.project),
                baseline,
            ),
            _ => counts(self.project.total_words(), self.baseline.total),
        }
    }

    pub(super) fn day_totals(&self) -> DayTotals {
        DayTotals::project(&self.project, self.baseline.without_footnotes.is_some())
    }

    pub(super) fn day_counts(&self) -> (DayCounts, Option<DayCounts>) {
        let current = self.day_totals();
        (
            counts(current.total, self.baseline.total),
            current
                .without_footnotes
                .zip(self.baseline.without_footnotes)
                .map(|(total, baseline)| counts(total, baseline)),
        )
    }
}

fn counts(total: usize, baseline: usize) -> DayCounts {
    DayCounts {
        total,
        written: total as i64 - baseline as i64,
    }
}

fn is_counted_scene(node: &Node) -> bool {
    node.kind == Kind::Scene && node.in_manuscript && !node.parked
}
