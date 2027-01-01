//! Dependency graph for Python inference cycles and transitive attribute writes.

/// Append each node's edges contiguously before calling `end_node`.
#[derive(Default)]
pub(super) struct Graph {
    pub edges: Vec<u32>,
    /// Exclusive end offsets into the shared edge array.
    ends: Vec<u32>,
}

impl Graph {
    /// Group edges by source in linear time, retaining input order within each node.
    pub(super) fn grouped(nodes: usize, pairs: impl Iterator<Item = (u32, u32)> + Clone) -> Self {
        let mut ends = vec![0; nodes];
        for (node, _) in pairs.clone() {
            ends[node as usize] += 1;
        }
        // Start each cursor at its first edge. Filling advances it to the exclusive end.
        let mut total = 0;
        for count in &mut ends {
            let start = total;
            total += *count;
            *count = start;
        }
        let mut edges = vec![0; total as usize];
        for (node, other) in pairs {
            let next = &mut ends[node as usize];
            edges[*next as usize] = other;
            *next += 1;
        }
        Self { edges, ends }
    }

    pub(super) fn end_node(&mut self) {
        self.ends.push(self.edges.len() as u32);
    }

    pub(super) fn nodes(&self) -> usize {
        self.ends.len()
    }

    /// Cost of one full traversal in nodes and edges.
    pub(super) fn size(&self) -> usize {
        self.ends.len() + self.edges.len()
    }

    fn start(&self, node: u32) -> u32 {
        node.checked_sub(1)
            .map_or(0, |last| self.ends[last as usize])
    }

    pub(super) fn edges_of(&self, node: u32) -> &[u32] {
        &self.edges[self.start(node) as usize..self.ends[node as usize] as usize]
    }

    /// Iterative Tarjan traversal emits strongly connected components after their dependencies.
    pub(super) fn components(&self, mut each: impl FnMut(&[u32])) {
        let count = self.nodes();
        // Discovery indices and low links.
        let mut seen = vec![0; count];
        let mut back = vec![0; count];
        let mut next = (0..count as u32)
            .map(|node| self.start(node))
            .collect::<Vec<_>>();
        let mut path = Vec::new();
        // Visited nodes not yet assigned to a component.
        let mut open = Vec::new();
        let mut is_open = vec![false; count];
        let mut time = 0;
        for root in 0..count as u32 {
            if seen[root as usize] == 0 {
                path.push(root);
            }
            while let Some(node) = path.last().map(|node| *node as usize) {
                if seen[node] == 0 {
                    time += 1;
                    seen[node] = time;
                    back[node] = time;
                    open.push(node as u32);
                    is_open[node] = true;
                }
                if next[node] < self.ends[node] {
                    let other = self.edges[next[node] as usize];
                    next[node] += 1;
                    if seen[other as usize] == 0 {
                        path.push(other);
                    } else if is_open[other as usize] {
                        back[node] = back[node].min(seen[other as usize]);
                    }
                    continue;
                }
                path.pop();
                if let Some(before) = path.last().map(|before| *before as usize) {
                    back[before] = back[before].min(back[node]);
                }
                if back[node] < seen[node] {
                    continue;
                }
                let first = open
                    .iter()
                    .rposition(|other| *other == node as u32)
                    .unwrap_or(open.len());
                let members = &open[first..];
                for member in members {
                    is_open[*member as usize] = false;
                }
                each(members);
                open.truncate(first);
            }
        }
    }
}
