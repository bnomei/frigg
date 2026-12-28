//! What depends on what.

/// Nodes with their edges. All edges of a node are added before those of the next one.
#[derive(Default)]
pub(super) struct Graph {
    pub edges: Vec<u32>,
    /// Where the edges of each node end. They begin after those of the node before.
    ends: Vec<u32>,
}

impl Graph {
    pub(super) fn end_node(&mut self) {
        self.ends.push(self.edges.len() as u32);
    }

    pub(super) fn nodes(&self) -> usize {
        self.ends.len()
    }

    /// The steps that one look at everything takes.
    pub(super) fn size(&self) -> usize {
        self.ends.len() + self.edges.len()
    }

    /// Where the edges of a node start.
    fn start(&self, node: u32) -> u32 {
        node.checked_sub(1)
            .map_or(0, |last| self.ends[last as usize])
    }

    pub(super) fn edges_of(&self, node: u32) -> &[u32] {
        &self.edges[self.start(node) as usize..self.ends[node as usize] as usize]
    }

    /// Finds the nodes that lead to each other, and gives every such group to `each` after all that
    /// it leads to. This is Tarjan's algorithm for strongly connected components, without
    /// recursion.
    pub(super) fn components(&self, mut each: impl FnMut(&[u32])) {
        let count = self.nodes();
        // When each node was seen first, and the first node of those that it leads back to.
        let mut seen = vec![0; count];
        let mut back = vec![0; count];
        let mut next = (0..count as u32)
            .map(|node| self.start(node))
            .collect::<Vec<_>>();
        let mut path = Vec::new();
        // The nodes that were seen and are in no group yet.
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
                let first = open.iter().rposition(|other| *other == node as u32);
                let members = open.split_off(first.unwrap_or(open.len()));
                for member in &members {
                    is_open[*member as usize] = false;
                }
                each(&members);
            }
        }
    }
}
