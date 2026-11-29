//! dtNodePool (hashed node storage) and dtNodeQueue (binary heap on `total`).
//! Node slots are reused between queries without clearing `pos`, as in the C++.

use super::PolyRef;

pub(crate) const DT_NODE_OPEN: u8 = 0x01;
pub(crate) const DT_NODE_CLOSED: u8 = 0x02;
const DT_NULL_IDX: u16 = u16::MAX;

#[derive(Clone, Copy, Default)]
pub(crate) struct Node {
    pub(crate) pos: [f32; 3],
    pub(crate) cost: f32,
    pub(crate) total: f32,
    /// parent index + 1 (0 = none)
    pub(crate) pidx: u32,
    pub(crate) state: u8,
    pub(crate) flags: u8,
    pub(crate) id: PolyRef,
}

fn hash_ref(mut a: u32) -> u32 {
    a = a.wrapping_add(!(a << 15));
    a ^= a >> 10;
    a = a.wrapping_add(a << 3);
    a ^= a >> 6;
    a = a.wrapping_add(!(a << 11));
    a ^= a >> 16;
    a
}

pub(crate) struct NodePool {
    pub(crate) nodes: Vec<Node>,
    first: Vec<u16>,
    next: Vec<u16>,
    count: usize,
}

impl NodePool {
    pub(crate) fn new(max_nodes: usize, hash_size: usize) -> Self {
        NodePool {
            nodes: vec![Node::default(); max_nodes],
            first: vec![DT_NULL_IDX; hash_size.max(1)],
            next: vec![DT_NULL_IDX; max_nodes],
            count: 0,
        }
    }
    pub(crate) fn max_nodes(&self) -> usize {
        self.nodes.len()
    }
    pub(crate) fn clear(&mut self) {
        self.first.fill(DT_NULL_IDX);
        self.count = 0;
    }
    fn bucket(&self, id: PolyRef) -> usize {
        (hash_ref(id) as usize) & (self.first.len() - 1)
    }
    /// getNode: index of the node for (id, state), allocating it; None when the pool is full.
    pub(crate) fn get_node(&mut self, id: PolyRef, state: u8) -> Option<usize> {
        let bucket = self.bucket(id);
        let mut i = self.first[bucket];
        while i != DT_NULL_IDX {
            let n = &self.nodes[i as usize];
            if n.id == id && n.state == state {
                return Some(i as usize);
            }
            i = self.next[i as usize];
        }
        if self.count >= self.nodes.len() {
            return None;
        }
        let i = self.count;
        self.count += 1;
        let n = &mut self.nodes[i];
        n.pidx = 0;
        n.cost = 0.0;
        n.total = 0.0;
        n.id = id;
        n.state = state;
        n.flags = 0;
        self.next[i] = self.first[bucket];
        self.first[bucket] = i as u16;
        Some(i)
    }
    /// getNodeAtIdx(idx) as an index (idx is 1-based, 0 = none)
    pub(crate) fn at_idx(&self, idx: u32) -> Option<usize> {
        (idx != 0).then(|| idx as usize - 1)
    }
}

pub(crate) struct NodeQueue {
    heap: Vec<usize>,
    size: usize,
}

impl NodeQueue {
    pub(crate) fn new(capacity: usize) -> Self {
        NodeQueue {
            heap: vec![0; capacity + 1],
            size: 0,
        }
    }
    pub(crate) fn capacity(&self) -> usize {
        self.heap.len() - 1
    }
    pub(crate) fn clear(&mut self) {
        self.size = 0;
    }
    pub(crate) fn empty(&self) -> bool {
        self.size == 0
    }
    fn set(&mut self, i: usize, n: usize) {
        if i >= self.heap.len() {
            self.heap.resize(i + 1, 0);
        }
        self.heap[i] = n;
    }
    fn bubble_up(&mut self, nodes: &[Node], mut i: usize, node: usize) {
        let mut parent = i.wrapping_sub(1) / 2;
        while i > 0 && nodes[self.heap[parent]].total > nodes[node].total {
            self.heap[i] = self.heap[parent];
            i = parent;
            parent = i.wrapping_sub(1) / 2;
        }
        self.set(i, node);
    }
    fn trickle_down(&mut self, nodes: &[Node], mut i: usize, node: usize) {
        let mut child = i * 2 + 1;
        while child < self.size {
            if child + 1 < self.size
                && nodes[self.heap[child]].total > nodes[self.heap[child + 1]].total
            {
                child += 1;
            }
            self.heap[i] = self.heap[child];
            i = child;
            child = i * 2 + 1;
        }
        self.bubble_up(nodes, i, node);
    }
    pub(crate) fn pop(&mut self, nodes: &[Node]) -> usize {
        let result = self.heap[0];
        self.size -= 1;
        let last = self.heap[self.size];
        self.trickle_down(nodes, 0, last);
        result
    }
    pub(crate) fn push(&mut self, nodes: &[Node], node: usize) {
        self.size += 1;
        self.bubble_up(nodes, self.size - 1, node);
    }
    pub(crate) fn modify(&mut self, nodes: &[Node], node: usize) {
        for i in 0..self.size {
            if self.heap[i] == node {
                self.bubble_up(nodes, i, node);
                return;
            }
        }
    }
}
