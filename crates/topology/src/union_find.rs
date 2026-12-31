//! Disjoint-set union (Union-Find) with path halving and union by rank.

/// Disjoint-set structure over indices `0..n`.
#[derive(Clone, Debug, Default)]
pub struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
}

impl UnionFind {
    pub fn new(len: usize) -> Self {
        Self { parent: (0..len).collect(), rank: vec![0; len] }
    }

    pub fn len(&self) -> usize {
        self.parent.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
    }

    /// Find the representative root of `x` using path halving.
    pub fn find(&mut self, mut x: usize) -> usize {
        while let Some(&p) = self.parent.get(x) {
            if p == x {
                return x;
            }
            let gp = self.parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.parent.get_mut(x) {
                *slot = gp;
            }
            x = gp;
        }
        x
    }

    /// Merge the sets containing `a` and `b`. Returns `true` if they were distinct.
    pub fn union(&mut self, a: usize, b: usize) -> bool {
        if a >= self.parent.len() || b >= self.parent.len() {
            return false;
        }
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return false;
        }
        let rank_a = self.rank.get(ra).copied().unwrap_or(0);
        let rank_b = self.rank.get(rb).copied().unwrap_or(0);
        if rank_a < rank_b {
            if let Some(slot) = self.parent.get_mut(ra) {
                *slot = rb;
            }
        } else if rank_a > rank_b {
            if let Some(slot) = self.parent.get_mut(rb) {
                *slot = ra;
            }
        } else {
            if let Some(slot) = self.parent.get_mut(rb) {
                *slot = ra;
            }
            if let Some(r) = self.rank.get_mut(ra) {
                *r = r.saturating_add(1);
            }
        }
        true
    }

    /// Collect all non-empty equivalence classes as sorted index groups.
    pub fn groups(&mut self) -> Vec<Vec<usize>> {
        let mut buckets: Vec<Option<Vec<usize>>> = vec![None; self.parent.len()];
        for i in 0..self.parent.len() {
            let root = self.find(i);
            if let Some(slot) = buckets.get_mut(root) {
                slot.get_or_insert_with(Vec::new).push(i);
            }
        }
        buckets.into_iter().flatten().collect()
    }
}
