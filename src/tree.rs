//! Binary tiling tree (bspwm / GlazeWM style). Pure logic, no Win32.
//!
//! Every leaf is a window. Inserting a window replaces the target leaf with a
//! split whose children are the old leaf and the new one, so the new window
//! takes exactly half of the target's area. Removing a window replaces its
//! parent split with the sibling, so the sibling grows into the freed space.

use crate::geometry::{Direction, Rect, Side};

/// Raw window handle value (HWND as isize). Kept opaque here.
pub type WinId = isize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(usize);

#[derive(Debug, Clone)]
enum Node {
    Split {
        dir: Direction,
        ratio: f32,
        a: NodeId,
        b: NodeId,
    },
    Leaf {
        win: WinId,
    },
}

#[derive(Debug, Clone)]
struct Slot {
    parent: Option<NodeId>,
    node: Node,
}

#[derive(Debug, Clone, Default)]
pub struct Tree {
    slots: Vec<Option<Slot>>,
    free: Vec<usize>,
    root: Option<NodeId>,
}

pub const MIN_RATIO: f32 = 0.1;
pub const MAX_RATIO: f32 = 0.9;

impl Tree {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.windows().len()
    }

    pub fn contains(&self, win: WinId) -> bool {
        self.find_leaf(win).is_some()
    }

    /// Windows in layout order (left-to-right / top-to-bottom, depth first).
    pub fn windows(&self) -> Vec<WinId> {
        let mut out = Vec::new();
        if let Some(root) = self.root {
            self.collect(root, &mut out);
        }
        out
    }

    fn collect(&self, id: NodeId, out: &mut Vec<WinId>) {
        match &self.slot(id).node {
            Node::Leaf { win } => out.push(*win),
            Node::Split { a, b, .. } => {
                self.collect(*a, out);
                self.collect(*b, out);
            }
        }
    }

    fn slot(&self, id: NodeId) -> &Slot {
        self.slots[id.0].as_ref().expect("dangling node id")
    }

    fn slot_mut(&mut self, id: NodeId) -> &mut Slot {
        self.slots[id.0].as_mut().expect("dangling node id")
    }

    fn alloc(&mut self, slot: Slot) -> NodeId {
        if let Some(i) = self.free.pop() {
            self.slots[i] = Some(slot);
            NodeId(i)
        } else {
            self.slots.push(Some(slot));
            NodeId(self.slots.len() - 1)
        }
    }

    fn release(&mut self, id: NodeId) {
        self.slots[id.0] = None;
        self.free.push(id.0);
    }

    fn find_leaf(&self, win: WinId) -> Option<NodeId> {
        self.slots.iter().enumerate().find_map(|(i, s)| match s {
            Some(Slot {
                node: Node::Leaf { win: w },
                ..
            }) if *w == win => Some(NodeId(i)),
            _ => None,
        })
    }

    fn last_leaf(&self) -> Option<NodeId> {
        let mut id = self.root?;
        loop {
            match &self.slot(id).node {
                Node::Leaf { .. } => return Some(id),
                Node::Split { b, .. } => id = *b,
            }
        }
    }

    /// Insert `win` by splitting the leaf holding `target` (or the last leaf if
    /// `target` is None or not in this tree) along `dir`. The new window becomes
    /// the second child (right / bottom). Returns false if `win` already exists.
    pub fn insert(&mut self, win: WinId, target: Option<WinId>, dir: Direction) -> bool {
        if self.contains(win) {
            return false;
        }
        if self.root.is_none() {
            let id = self.alloc(Slot {
                parent: None,
                node: Node::Leaf { win },
            });
            self.root = Some(id);
            return true;
        }
        let target_id = target
            .and_then(|t| self.find_leaf(t))
            .or_else(|| self.last_leaf())
            .expect("non-empty tree has a leaf");
        let parent = self.slot(target_id).parent;
        let new_leaf = self.alloc(Slot {
            parent: None,
            node: Node::Leaf { win },
        });
        let split = self.alloc(Slot {
            parent,
            node: Node::Split {
                dir,
                ratio: 0.5,
                a: target_id,
                b: new_leaf,
            },
        });
        self.slot_mut(target_id).parent = Some(split);
        self.slot_mut(new_leaf).parent = Some(split);
        self.replace_child(parent, target_id, split);
        true
    }

    /// Point `parent`'s reference to `old` at `new` (or the root if no parent).
    fn replace_child(&mut self, parent: Option<NodeId>, old: NodeId, new: NodeId) {
        match parent {
            None => self.root = Some(new),
            Some(p) => {
                if let Node::Split { a, b, .. } = &mut self.slot_mut(p).node {
                    if *a == old {
                        *a = new;
                    } else if *b == old {
                        *b = new;
                    }
                }
            }
        }
    }

    /// Remove `win`. Its sibling takes over the parent's whole area.
    pub fn remove(&mut self, win: WinId) -> bool {
        let Some(leaf) = self.find_leaf(win) else {
            return false;
        };
        match self.slot(leaf).parent {
            None => {
                self.root = None;
                self.release(leaf);
            }
            Some(p) => {
                let sibling = match &self.slot(p).node {
                    Node::Split { a, b, .. } => {
                        if *a == leaf {
                            *b
                        } else {
                            *a
                        }
                    }
                    Node::Leaf { .. } => unreachable!("parent must be a split"),
                };
                let grand = self.slot(p).parent;
                self.slot_mut(sibling).parent = grand;
                self.replace_child(grand, p, sibling);
                self.release(p);
                self.release(leaf);
            }
        }
        true
    }

    /// Flip the direction of the split directly containing `win`.
    /// Returns false when `win` is alone (no parent split) or missing.
    pub fn flip_parent(&mut self, win: WinId) -> bool {
        let Some(leaf) = self.find_leaf(win) else {
            return false;
        };
        let Some(p) = self.slot(leaf).parent else {
            return false;
        };
        if let Node::Split { dir, .. } = &mut self.slot_mut(p).node {
            *dir = dir.flipped();
            true
        } else {
            false
        }
    }

    /// Exchange the positions of two windows.
    pub fn swap(&mut self, x: WinId, y: WinId) -> bool {
        let (Some(lx), Some(ly)) = (self.find_leaf(x), self.find_leaf(y)) else {
            return false;
        };
        if lx == ly {
            return false;
        }
        self.slot_mut(lx).node = Node::Leaf { win: y };
        self.slot_mut(ly).node = Node::Leaf { win: x };
        true
    }

    /// Reset every split to 50/50.
    pub fn balance(&mut self) {
        for s in self.slots.iter_mut().flatten() {
            if let Node::Split { ratio, .. } = &mut s.node {
                *ratio = 0.5;
            }
        }
    }

    /// Grow (`delta > 0`) or shrink `win` along the axis of `dir` by moving the
    /// nearest ancestor split of that direction. Returns false if none exists.
    pub fn resize(&mut self, win: WinId, dir: Direction, delta: f32) -> bool {
        let Some(mut child) = self.find_leaf(win) else {
            return false;
        };
        while let Some(p) = self.slot(child).parent {
            if let Node::Split {
                dir: d, ratio, a, ..
            } = &mut self.slot_mut(p).node
            {
                if *d == dir {
                    let signed = if *a == child { delta } else { -delta };
                    *ratio = (*ratio + signed).clamp(MIN_RATIO, MAX_RATIO);
                    return true;
                }
            }
            child = p;
        }
        false
    }

    /// Move `win`'s left or right edge to the screen position `x` by setting
    /// the split that edge belongs to, so the neighbour on that side takes or
    /// gives up the space. Of the edges that can move (one that lies on the
    /// border of `area` cannot), the one nearer to `x` is used. Returns false
    /// if neither can.
    pub fn set_edge_x(&mut self, win: WinId, area: Rect, gap: i32, x: i32) -> bool {
        let Some(leaf) = self.find_leaf(win) else {
            return false;
        };
        let mut path = vec![leaf];
        while let Some(p) = self.slot(path[path.len() - 1]).parent {
            path.push(p);
        }
        path.reverse();
        // Walk down from the root, noting the deepest side-by-side split on
        // each side of the window together with the area that split divides.
        let mut rect = area;
        let (mut left, mut right) = (None, None);
        for pair in path.windows(2) {
            let (id, child) = (pair[0], pair[1]);
            let Node::Split { dir, ratio, a, .. } = self.slot(id).node else {
                return false;
            };
            let (ra, rb) = rect.split(dir, ratio, gap);
            let first = a == child;
            if dir == Direction::Horizontal {
                if first {
                    right = Some((id, rect));
                } else {
                    left = Some((id, rect));
                }
            }
            rect = if first { ra } else { rb };
        }
        // `rect` is now the window's own tile.
        let nearer_left = (x - rect.x).abs() < (x - rect.right()).abs();
        let (id, split, is_left) = match (left, right) {
            (Some((id, s)), Some(_)) if nearer_left => (id, s, true),
            (_, Some((id, s))) => (id, s, false),
            (Some((id, s)), None) => (id, s, true),
            (None, None) => return false,
        };
        let avail = split.w - gap;
        if avail <= 0 {
            return false;
        }
        // The first part ends at the boundary; the second starts a gap later.
        let first = if is_left { x - gap - split.x } else { x - split.x };
        if let Node::Split { ratio, .. } = &mut self.slot_mut(id).node {
            *ratio = (first as f32 / avail as f32).clamp(MIN_RATIO, MAX_RATIO);
        }
        true
    }

    /// Compute each window's rectangle inside `area`, leaving `gap` pixels
    /// between neighbouring windows.
    pub fn layout(&self, area: Rect, gap: i32) -> Vec<(WinId, Rect)> {
        let mut out = Vec::new();
        if let Some(root) = self.root {
            self.layout_node(root, area, gap, &mut out);
        }
        out
    }

    fn layout_node(&self, id: NodeId, area: Rect, gap: i32, out: &mut Vec<(WinId, Rect)>) {
        match &self.slot(id).node {
            Node::Leaf { win } => out.push((*win, area)),
            Node::Split { dir, ratio, a, b } => {
                let (ra, rb) = area.split(*dir, *ratio, gap);
                self.layout_node(*a, ra, gap, out);
                self.layout_node(*b, rb, gap, out);
            }
        }
    }

    /// Rectangle a single window would get.
    pub fn rect_of(&self, win: WinId, area: Rect, gap: i32) -> Option<Rect> {
        self.layout(area, gap)
            .into_iter()
            .find(|(w, _)| *w == win)
            .map(|(_, r)| r)
    }

    /// Nearest window on the given side of `win`, judged geometrically.
    pub fn neighbor(&self, win: WinId, side: Side, area: Rect, gap: i32) -> Option<WinId> {
        let rects = self.layout(area, gap);
        let cur = rects.iter().find(|(w, _)| *w == win)?.1;
        let mut best: Option<(i32, i32, WinId)> = None; // (distance, -overlap, win)
        for (w, r) in &rects {
            if *w == win {
                continue;
            }
            let (dist, overlap) = match side {
                Side::Left => (cur.x - r.right(), cur.overlap_y(r)),
                Side::Right => (r.x - cur.right(), cur.overlap_y(r)),
                Side::Up => (cur.y - r.bottom(), cur.overlap_x(r)),
                Side::Down => (r.y - cur.bottom(), cur.overlap_x(r)),
            };
            if dist < 0 || overlap <= 0 {
                continue;
            }
            let key = (dist, -overlap);
            if best.is_none_or(|b| key < (b.0, b.1)) {
                best = Some((key.0, key.1, *w));
            }
        }
        best.map(|b| b.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::{Horizontal as H, Vertical as V};

    const AREA: Rect = Rect::new(0, 0, 1008, 808);
    const GAP: i32 = 8;

    fn rect(t: &Tree, w: WinId) -> Rect {
        t.rect_of(w, AREA, GAP).unwrap()
    }

    #[test]
    fn single_window_fills_area() {
        let mut t = Tree::new();
        assert!(t.insert(1, None, H));
        assert_eq!(t.layout(AREA, GAP), vec![(1, AREA)]);
    }

    #[test]
    fn second_window_splits_in_equal_halves() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        let (a, b) = (rect(&t, 1), rect(&t, 2));
        assert_eq!(a.w, b.w);
        assert_eq!(a.w + GAP + b.w, AREA.w);
        assert_eq!(a.h, AREA.h);
        assert_eq!(b.x, a.right() + GAP);
    }

    #[test]
    fn third_window_halves_only_the_focused_window() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(2), V);
        let (r1, r2, r3) = (rect(&t, 1), rect(&t, 2), rect(&t, 3));
        assert_eq!(r1, Rect::new(0, 0, 500, 808));
        assert_eq!(r2, Rect::new(508, 0, 500, 400));
        assert_eq!(r3, Rect::new(508, 408, 500, 400));
        assert_eq!(t.windows(), vec![1, 2, 3]);
    }

    #[test]
    fn duplicate_insert_rejected() {
        let mut t = Tree::new();
        assert!(t.insert(1, None, H));
        assert!(!t.insert(1, None, H));
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn missing_target_falls_back_to_last_leaf() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(999), V);
        assert_eq!(rect(&t, 1).h, AREA.h);
        assert_eq!(rect(&t, 3).y, 408);
    }

    #[test]
    fn remove_gives_sibling_the_parents_area() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(2), V);
        assert!(t.remove(2));
        assert_eq!(rect(&t, 3), Rect::new(508, 0, 500, 808));
        assert!(t.remove(1));
        assert_eq!(rect(&t, 3), AREA);
        assert!(t.remove(3));
        assert!(t.is_empty());
        assert!(!t.remove(3));
    }

    #[test]
    fn remove_first_child_promotes_subtree() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(2), V);
        assert!(t.remove(1));
        assert_eq!(rect(&t, 2), Rect::new(0, 0, 1008, 400));
        assert_eq!(rect(&t, 3), Rect::new(0, 408, 1008, 400));
    }

    #[test]
    fn slots_are_reused_after_removal() {
        let mut t = Tree::new();
        for i in 1..=4 {
            t.insert(i, None, H);
        }
        let cap = t.slots.len();
        t.remove(3);
        t.remove(4);
        t.insert(5, None, V);
        t.insert(6, None, V);
        assert_eq!(t.slots.len(), cap);
        assert_eq!(t.len(), 4);
    }

    #[test]
    fn flip_parent_changes_orientation() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        assert!(!t.flip_parent(1));
        t.insert(2, Some(1), H);
        assert!(t.flip_parent(2));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 1008, 400));
        assert_eq!(rect(&t, 2), Rect::new(0, 408, 1008, 400));
    }

    #[test]
    fn swap_exchanges_positions() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        let (a, b) = (rect(&t, 1), rect(&t, 2));
        assert!(t.swap(1, 2));
        assert_eq!(rect(&t, 1), b);
        assert_eq!(rect(&t, 2), a);
        assert!(!t.swap(1, 1));
        assert!(!t.swap(1, 42));
    }

    #[test]
    fn neighbor_search() {
        // 1 | 2
        //   | 3
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(2), V);
        assert_eq!(t.neighbor(1, Side::Right, AREA, GAP), Some(2));
        assert_eq!(t.neighbor(2, Side::Left, AREA, GAP), Some(1));
        assert_eq!(t.neighbor(3, Side::Left, AREA, GAP), Some(1));
        assert_eq!(t.neighbor(2, Side::Down, AREA, GAP), Some(3));
        assert_eq!(t.neighbor(3, Side::Up, AREA, GAP), Some(2));
        assert_eq!(t.neighbor(1, Side::Left, AREA, GAP), None);
        assert_eq!(t.neighbor(1, Side::Up, AREA, GAP), None);
        assert_eq!(t.neighbor(3, Side::Down, AREA, GAP), None);
    }

    #[test]
    fn resize_moves_matching_ancestor_and_clamps() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(2), V);
        // Window 3 has no horizontal split as direct parent; the root is used.
        assert!(t.resize(3, H, 0.1));
        assert!(rect(&t, 1).w < 500); // 3 is in the second child, so 1 shrinks
        for _ in 0..20 {
            t.resize(1, H, 0.1);
        }
        let r1 = rect(&t, 1);
        assert_eq!(r1.w, (1000.0f32 * MAX_RATIO).round() as i32);
        assert!(!t.resize(1, V, 0.1));
        t.balance();
        assert_eq!(rect(&t, 1).w, 500);
    }

    #[test]
    fn an_edge_is_set_to_an_exact_position() {
        let mut t = Tree::new();
        t.insert(1, None, H);
        assert!(!t.set_edge_x(1, AREA, GAP, 300), "a lone window has no split");
        t.insert(2, Some(1), H);
        // Window 2's right edge is the border of the area: its left edge moves.
        assert!(t.set_edge_x(2, AREA, GAP, 300));
        assert_eq!(rect(&t, 2), Rect::new(300, 0, 708, 808));
        assert_eq!(rect(&t, 1).right() + GAP, 300);
        // Window 1 can only move its right edge, wherever the pointer is.
        assert!(t.set_edge_x(1, AREA, GAP, 100));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 100, 808));
        assert!(t.set_edge_x(1, AREA, GAP, 700));
        assert_eq!(rect(&t, 1).w, 700);
        assert_eq!(rect(&t, 2).x, 708);
        // No tile is squeezed out of existence.
        assert!(t.set_edge_x(1, AREA, GAP, 5));
        assert_eq!(rect(&t, 1).w, (1000.0f32 * MIN_RATIO).round() as i32);
        assert!(!t.set_edge_x(9, AREA, GAP, 5));
    }

    #[test]
    fn the_nearer_edge_of_a_middle_window_moves() {
        // 1 | 2 | 3
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(2), H);
        assert_eq!(rect(&t, 2), Rect::new(508, 0, 246, 808));
        // Near its left edge: the split with window 1 moves, 3 keeps its place
        // in the right-hand part.
        assert!(t.set_edge_x(2, AREA, GAP, 520));
        assert_eq!(rect(&t, 1).w, 512);
        assert_eq!(rect(&t, 2).x, 520);
        // Near its right edge: only the split with window 3 moves.
        assert!(t.set_edge_x(2, AREA, GAP, 700));
        let (r2, r3) = (rect(&t, 2), rect(&t, 3));
        assert_eq!((r2.x, r2.right()), (520, 700));
        assert_eq!((r3.x, r3.right()), (708, 1008));
    }

    #[test]
    fn stacked_windows_share_the_edge_that_moves() {
        // 1 | 2
        //   | 3
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        t.insert(3, Some(2), V);
        assert!(t.set_edge_x(3, AREA, GAP, 400));
        assert_eq!(rect(&t, 3).x, 400);
        assert_eq!(rect(&t, 2).x, 400);
        assert_eq!(rect(&t, 1).w, 392);
        // The split between 2 and 3 is not a left or right edge.
        assert_eq!(rect(&t, 2).h, 400);
    }

    #[test]
    fn negative_origin_monitor() {
        let area = Rect::new(-1920, 0, 1920, 1040);
        let mut t = Tree::new();
        t.insert(1, None, H);
        t.insert(2, Some(1), H);
        let l = t.layout(area, 8);
        assert_eq!(l[0].1, Rect::new(-1920, 0, 956, 1040));
        assert_eq!(l[1].1, Rect::new(-956, 0, 956, 1040));
    }
}
