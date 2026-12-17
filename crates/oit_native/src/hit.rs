use crate::style::NodeInfo;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        self.w > 0.0 && self.h > 0.0 && x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.w).min(o.x + o.w);
        let y1 = (self.y + self.h).min(o.y + o.h);
        Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }
}

/// The topmost visible element under (x, y), honouring what clips it.
fn topmost(nodes: &[NodeInfo], boxes: &[Rect], x: f64, y: f64) -> Option<usize> {
    let n = nodes.len().min(boxes.len());
    let screen = Rect::new(-1e7, -1e7, 2e7, 2e7);
    let mut clip: Vec<Rect> = Vec::with_capacity(n);
    let mut best: Option<(i32, usize)> = None;
    for i in 0..n {
        let c = match nodes[i].parent {
            Some(p) if p < i => {
                if nodes[p].clips {
                    clip[p].intersect(&boxes[p])
                } else {
                    clip[p]
                }
            }
            _ => screen,
        };
        clip.push(c);
        if nodes[i].hidden || !boxes[i].contains(x, y) || !c.contains(x, y) {
            continue;
        }
        let key = (nodes[i].layer, i);
        if best.map_or(true, |b| key >= b) {
            best = Some(key);
        }
    }
    best.map(|b| b.1)
}

/// The `data-act` of the topmost visible element under (x, y) or of its
/// nearest ancestor that has one.
pub fn hit(nodes: &[NodeInfo], boxes: &[Rect], x: f64, y: f64) -> Option<String> {
    let mut cur = topmost(nodes, boxes, x, y);
    while let Some(i) = cur {
        if let Some(a) = &nodes[i].act {
            return Some(a.clone());
        }
        cur = nodes[i].parent;
    }
    None
}

/// The nearest scrolling box over (x, y): the one a wheel step there moves.
pub fn scroller_at(nodes: &[NodeInfo], boxes: &[Rect], x: f64, y: f64) -> Option<(usize, String)> {
    let mut cur = topmost(nodes, boxes, x, y);
    while let Some(i) = cur {
        if let Some(s) = &nodes[i].scroller {
            return Some((i, s.clone()));
        }
        cur = nodes[i].parent;
    }
    None
}

/// How far `idx` can scroll: the bottom of what it holds past its own bottom,
/// with a nested clipping box counting as its own box (efb_native `hit.rs`).
pub fn max_scroll(nodes: &[NodeInfo], boxes: &[Rect], idx: usize) -> f64 {
    let Some(own) = boxes.get(idx) else { return 0.0 };
    let mut bottom = own.y;
    for j in idx + 1..nodes.len().min(boxes.len()) {
        if nodes[j].hidden {
            continue;
        }
        let mut p = nodes[j].parent;
        let mut inside = false;
        while let Some(pi) = p {
            if pi == idx {
                inside = true;
                break;
            }
            if nodes[pi].clips {
                break;
            }
            p = nodes[pi].parent;
        }
        if inside && boxes[j].h > 0.0 {
            bottom = bottom.max(boxes[j].y + boxes[j].h);
        }
    }
    (bottom - (own.y + own.h)).max(0.0)
}
