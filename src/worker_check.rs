//! Program-wide inputs for hidden provider effects during one IR check.
use crate::op::{Op, reachability::dead_definitions};
use crate::selected_lists::SelectedLists;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckBoundary {
    OpenModule,
    ClosedExecutable,
}

pub(crate) struct WorkerCheckInput<'p> {
    pub ops: &'p [Op],
    boundary: CheckBoundary,
    live_roots: OnceLock<Vec<&'p Op>>,
    selected_lists: OnceLock<Arc<SelectedLists>>,
}

impl<'p> WorkerCheckInput<'p> {
    pub fn new(ops: &'p [Op], boundary: CheckBoundary) -> Self {
        Self {
            ops,
            boundary,
            live_roots: OnceLock::new(),
            selected_lists: OnceLock::new(),
        }
    }

    /// Keep source order. Only provider facts are restricted to these roots;
    /// type checking and structural worker certification still see every body.
    pub fn live_roots(&self) -> impl Iterator<Item = &'p Op> + '_ {
        self.live_roots
            .get_or_init(|| {
                let dead = dead_definitions(
                    self.ops,
                    &[],
                    self.boundary == CheckBoundary::ClosedExecutable,
                );
                self.ops
                    .iter()
                    .filter(|op| !matches!(op, Op::DefineFn(name, _) if dead.contains(name)))
                    .collect()
            })
            .iter()
            .copied()
    }

    pub fn selected_lists(&self) -> Arc<SelectedLists> {
        self.selected_lists
            .get_or_init(|| {
                Arc::new(SelectedLists::analyze(
                    self.live_roots(),
                    self.boundary == CheckBoundary::ClosedExecutable,
                ))
            })
            .clone()
    }
}
