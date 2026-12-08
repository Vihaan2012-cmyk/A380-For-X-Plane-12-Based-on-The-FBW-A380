use mfd_tree::{Kid, Node};

use crate::tree::ACT;

/// One element of the published document, in document order (the `<body>` first, an
/// element's SVG shapes right after it, then its child elements), as the display
/// reports its boxes.
#[derive(Clone, Debug, PartialEq)]
pub struct Flat {
    pub parent: Option<usize>,
    pub act: Option<String>,
    pub hidden: bool,
    pub overlay: bool,
    /// `data-st`: how far the display scrolls this element's content down.
    pub scroll: f64,
    /// The nearest ancestor that scrolls, if any.
    pub scroller: Option<usize>,
}

fn style_hides(n: &Node) -> bool {
    n.inline.as_deref().is_some_and(|s| {
        s.split(';').any(|d| {
            let mut kv = d.splitn(2, ':');
            let k = kv.next().unwrap_or("").trim();
            let v = kv.next().unwrap_or("").trim();
            (k == "display" && v == "none") || (k == "visibility" && v == "hidden")
        })
    })
}

fn push(n: &Node, parent: Option<usize>, hidden: bool, overlay: bool, scroller: Option<usize>, out: &mut Vec<Flat>) {
    let hidden = hidden || style_hides(n) || n.cls.iter().any(|c| c == "disabled" || c == "invisible");
    let overlay = overlay || n.cls.iter().any(|c| matches!(c.as_str(), "mfd-dropdown-menu" | "mfd-context-menu" | "mfd-fms-fpln-dialog-outer" | "mfd-dialog"));
    let i = out.len();
    let scroll = n.attrs.get("data-st").and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.).unwrap_or(0.);
    out.push(Flat { parent, act: n.attrs.get(ACT).cloned(), hidden, overlay, scroll, scroller });
    let inner = if scroll > 0. { Some(i) } else { scroller };
    for k in &n.kids {
        if let Kid::Node(c) = k {
            push(c, Some(i), hidden, overlay, inner, out);
        }
    }
}

pub fn flatten(body: &Node) -> Vec<Flat> {
    let mut out = Vec::new();
    push(body, None, false, false, None, &mut out);
    out
}

/// How far the display really scrolls `s`, clamped to its content the way the
/// display clamps it: the boxes it reports are the ones it laid out before it
/// scrolled anything, so a hit inside a scrolled element has to be moved by this.
fn scrolled_by(flat: &[Flat], boxes: &[[f32; 4]], n: usize, s: usize) -> f64 {
    let bottom = boxes[s][1] as f64 + boxes[s][3] as f64;
    let mut content: f64 = bottom;
    for (i, f) in flat.iter().enumerate().take(n) {
        if f.scroller == Some(s) && !f.hidden {
            content = content.max(boxes[i][1] as f64 + boxes[i][3] as f64);
        }
    }
    flat[s].scroll.clamp(0., (content - bottom).max(0.))
}

/// The `data-act` of the topmost visible element under (x, y), from the boxes the
/// display laid out (x, y, w, h per element, document order). Open menus paint above
/// the page, so an element inside one wins over later page content.
pub fn hit(flat: &[Flat], boxes: &[[f32; 4]], x: f64, y: f64) -> Option<String> {
    let n = flat.len().min(boxes.len());
    let mut scrolls: Vec<(usize, f64)> = Vec::new();
    for (i, f) in flat.iter().enumerate().take(n) {
        if f.scroll > 0. {
            scrolls.push((i, scrolled_by(flat, boxes, n, i)));
        }
    }
    let mut best = None;
    let mut best_overlay = None;
    for i in 0..n {
        let b = boxes[i];
        let (bx, mut by, bw, bh) = (b[0] as f64, b[1] as f64, b[2] as f64, b[3] as f64);
        if let Some(s) = flat[i].scroller.filter(|s| *s < n) {
            let sb = boxes[s];
            // what the scroller clips away is not there to be hit
            if x < sb[0] as f64 || y < sb[1] as f64 || x >= (sb[0] + sb[2]) as f64 || y >= (sb[1] + sb[3]) as f64 {
                continue;
            }
            by -= scrolls.iter().find(|(j, _)| *j == s).map_or(0., |(_, d)| *d);
        }
        if flat[i].hidden || bw <= 0. || bh <= 0. || x < bx || y < by || x >= bx + bw || y >= by + bh {
            continue;
        }
        best = Some(i);
        if flat[i].overlay {
            best_overlay = Some(i);
        }
    }
    let best = best_overlay.or(best);
    let mut cur = best;
    while let Some(i) = cur {
        if let Some(a) = &flat[i].act {
            return Some(a.clone());
        }
        cur = flat[i].parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_menu_item_wins_over_page_content_laid_out_after_it() {
        let mut menu = Node::el("div", "mfd-dropdown-menu");
        let mut item = Node::el("span", "mfd-dropdown-menu-element");
        item.attrs.insert(ACT.into(), "c|item:x_1".into());
        menu.kids.push(Kid::Node(item));
        let mut field = Node::el("div", "mfd-input-field-root");
        field.attrs.insert(ACT.into(), "c|field:FROM".into());
        let mut body = Node::el("body", "");
        body.kids.push(Kid::Node(menu));
        body.kids.push(Kid::Node(field));
        let flat = flatten(&body);
        let boxes = [[0., 0., 800., 600.], [0., 40., 200., 300.], [0., 80., 200., 40.], [0., 90., 300., 40.]];
        assert_eq!(hit(&flat, &boxes, 50., 100.).as_deref(), Some("c|item:x_1"));
        assert_eq!(hit(&flat, &boxes, 250., 100.).as_deref(), Some("c|field:FROM"));
    }

    /// A menu of `items` 33.33 px items, scrolled by `st`, 275 px high at y = 350.
    fn scrolled_menu(items: usize, st: f64) -> (Vec<Flat>, Vec<[f32; 4]>) {
        let mut menu = Node::el("div", "mfd-dropdown-menu");
        menu.attrs.insert("data-st".into(), format!("{st}"));
        for i in 0..items {
            let mut item = Node::el("span", "mfd-dropdown-menu-element");
            item.attrs.insert(ACT.into(), format!("c|item:appr_{i}"));
            menu.kids.push(Kid::Node(item));
        }
        let mut btn = Node::el("div", "mfd-button");
        btn.attrs.insert(ACT.into(), "c|dd:appr".into());
        let mut body = Node::el("body", "");
        body.kids.push(Kid::Node(menu));
        body.kids.push(Kid::Node(btn));
        let mut boxes = vec![[0., 0., 768., 1024.], [430., 350., 175., 275.]];
        for i in 0..items {
            boxes.push([432., 352. + i as f32 * 33.33, 171., 33.33]);
        }
        boxes.push([430., 312., 175., 37.]);
        (flatten(&body), boxes)
    }

    #[test]
    fn a_scrolled_menu_is_hit_where_its_items_are_drawn() {
        // The APPR menu opens scrolled to the destination runway (FBW apprButtonScrollTo),
        // but the display reports the boxes it laid out before it scrolled: the first item
        // under the pointer was ten rows off.
        let (flat, boxes) = scrolled_menu(20, 324.);
        assert_eq!(hit(&flat, &boxes, 500., 360.).as_deref(), Some("c|item:appr_9"), "the top row");
        assert_eq!(hit(&flat, &boxes, 500., 460.).as_deref(), Some("c|item:appr_12"));
        assert_eq!(hit(&flat, &boxes, 500., 620.).as_deref(), Some("c|item:appr_17"), "the bottom row");
    }

    #[test]
    fn nothing_outside_a_menu_is_an_item_of_it() {
        let (flat, boxes) = scrolled_menu(20, 324.);
        assert_eq!(hit(&flat, &boxes, 500., 690.).as_deref(), None, "below the menu");
        assert_eq!(hit(&flat, &boxes, 500., 330.).as_deref(), Some("c|dd:appr"), "the button above it");
    }

    #[test]
    fn a_menu_never_scrolls_past_its_last_item() {
        // 10 items are 333 px of content in a 275 px menu: 58 px of scroll, not 324.
        let (flat, boxes) = scrolled_menu(10, 324.);
        assert_eq!(hit(&flat, &boxes, 500., 620.).as_deref(), Some("c|item:appr_9"));
        assert_eq!(hit(&flat, &boxes, 500., 360.).as_deref(), Some("c|item:appr_2"));
    }

    #[test]
    fn an_unscrolled_menu_is_hit_item_for_item() {
        let (flat, boxes) = scrolled_menu(8, 0.);
        assert_eq!(hit(&flat, &boxes, 500., 360.).as_deref(), Some("c|item:appr_0"));
        assert_eq!(hit(&flat, &boxes, 500., 460.).as_deref(), Some("c|item:appr_3"));
    }

    #[test]
    fn a_shown_dialog_wins_over_the_page_container_laid_out_after_it() {
        // Tester log: CLOSE on MESSAGE LIST (#103) lost to the later page container (#150).
        let mut dlg = Node::el("div", "mfd-fms-fpln-dialog-outer").style("display: block;");
        let mut close = Node::el("div", "mfd-button");
        close.attrs.insert(ACT.into(), "c|btn:CLOSE".into());
        dlg.kids.push(Kid::Node(close));
        let page = Node::el("div", "mfd-page-container");
        let mut body = Node::el("body", "");
        body.kids.push(Kid::Node(dlg));
        body.kids.push(Kid::Node(page));
        let boxes = [[0., 0., 768., 1024.], [0., 95., 768., 929.], [0., 909., 97., 37.], [0., 131., 768., 828.]];
        assert_eq!(hit(&flatten(&body), &boxes, 47., 915.).as_deref(), Some("c|btn:CLOSE"));
    }
}
