const EDGE_LABEL_GAP: usize = 2;

use super::canvas::{Canvas, Cls, ConnectorTags, D, L, R, STY_DOT, STY_SOLID, STY_THICK, U};
use super::parse::{display_generics, ClassInfo};
use super::sequence::draw_seq_text;
use super::{
    char_width, Dir, Edge, Graph, Head, LineKind, MermaidArt, MermaidStyles, Node, Oversize, Shape,
    CONT, GAP_X, GAP_Y, LABEL_BREAK_CHARS, MAX_CANVAS_CELLS, MAX_LABEL, MAX_LINES, PAD, WRAP_WIDTH,
};
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

pub(super) struct Placed {
    pub(super) x: usize,
    pub(super) y: usize,
    pub(super) w: usize,
    pub(super) h: usize,
    pub(super) cx: usize,
    pub(super) cy: usize,
    pub(super) rank: usize,
}

struct NodeSizes {
    box_w: Vec<usize>,
    box_h: Vec<usize>,
    lay_w: Vec<usize>,
    lay_h: Vec<usize>,
    extra_h: Vec<usize>,
    self_label_w: Vec<usize>,
    /// Columns the connector tags take right of each box (top-down layouts only).
    tag_right: Vec<usize>,
}

pub(super) fn layout_flowchart(
    graph: &Graph,
    styles: &MermaidStyles,
    max_width: Option<usize>,
) -> Result<MermaidArt, Oversize> {
    let extras: Vec<NodeExtra> = (0..graph.nodes.len()).map(|_| NodeExtra::Plain).collect();
    let mut canvas = layout_canvas(graph, &extras, max_width, &mut 0)?;
    match graph.dir {
        Dir::Up => canvas.flip_vertical(),
        Dir::Left => canvas.flip_horizontal(),
        Dir::Down | Dir::Right => {}
    }
    let styled_lines = canvas.to_lines(styles);
    Ok(MermaidArt { styled_lines })
}

enum NodeExtra {
    Plain,
    Frame(Canvas),
    Compartments(Vec<Vec<String>>),
}

fn layout_canvas(
    graph: &Graph,
    extras: &[NodeExtra],
    max_width: Option<usize>,
    next_tag: &mut usize,
) -> Result<Canvas, Oversize> {
    let n = graph.nodes.len();
    if n == 0 {
        return Err(Oversize::Cells);
    }

    let ranks = compute_ranks(graph);
    let max_rank = *ranks.iter().max().unwrap_or(&0);

    let mut by_rank: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (idx, &r) in ranks.iter().enumerate() {
        if let Some(row) = by_rank.get_mut(r) {
            row.push(idx);
        }
    }
    order_ranks(&mut by_rank, &graph.edges, &ranks);

    let wrapped: Vec<Vec<String>> = graph
        .nodes
        .iter()
        .map(|node| wrap_label(&node.label, WRAP_WIDTH, MAX_LINES))
        .collect();
    let mut box_w: Vec<usize> = extras
        .iter()
        .zip(graph.nodes.iter())
        .zip(wrapped.iter())
        .map(|((extra, node), wrap)| match extra {
            NodeExtra::Frame(sub) => {
                let title_w = fit_label(&node.label, WRAP_WIDTH).width();
                (sub.w + 2).max(title_w + 4)
            }
            NodeExtra::Compartments(sections) => {
                sections
                    .iter()
                    .flatten()
                    .map(|l| l.width())
                    .max()
                    .unwrap_or(1)
                    .max(1)
                    + 2 * PAD
                    + 2
            }
            NodeExtra::Plain => {
                wrap.iter().map(|l| l.width()).max().unwrap_or(1).max(1) + 2 * PAD + 2
            }
        })
        .collect();
    let box_h: Vec<usize> = extras
        .iter()
        .zip(wrapped.iter())
        .map(|(extra, wrap)| match extra {
            NodeExtra::Frame(sub) => sub.h + 2,
            NodeExtra::Compartments(sections) => {
                let filled = sections.iter().filter(|s| !s.is_empty()).count();
                sections.iter().map(Vec::len).sum::<usize>() + filled.saturating_sub(1) + 2
            }
            NodeExtra::Plain => wrap.len() + 2,
        })
        .collect();

    let mut extra_h = vec![0usize; n];
    let mut self_label_w = vec![0usize; n];
    for e in &graph.edges {
        if e.from == e.to {
            if let Some(h) = extra_h.get_mut(e.from) {
                *h = 2;
            }
            if let Some(l) = &e.label {
                if let Some(w) = self_label_w.get_mut(e.from) {
                    *w = (*w).max(l.width().min(MAX_LABEL));
                }
            }
        }
    }
    for (w, &h) in box_w.iter_mut().zip(&extra_h) {
        if h > 0 {
            *w = (*w).max(7);
        }
    }
    // BT/RL reuse the TD/LR layout, then flip the finished canvas (so text stays readable) into the bottom-up / right-to-left orientation
    let vertical = matches!(graph.dir, Dir::Down | Dir::Up);
    let tags = vertical.then(|| ConnectorTags::new(graph, &ranks, next_tag));
    let tag_right: Vec<usize> = (0..n)
        .map(|i| {
            let h = box_h.get(i).copied().unwrap_or(0);
            tags.as_ref().map_or(0, |t| t.right_width(i, h))
        })
        .collect();
    let lay_w: Vec<usize> = box_w
        .iter()
        .zip(&self_label_w)
        .enumerate()
        .map(|(i, (&w, &sl))| {
            let base = w + if sl > 0 { 2 * (sl + 3) } else { 0 };
            let h = box_h.get(i).copied().unwrap_or(0);
            let side = tags
                .as_ref()
                .map_or(0, |t| t.left_width(i, h).max(t.right_width(i, h)));
            base.max(w + 2 * side)
        })
        .collect();
    let lay_h: Vec<usize> = box_h.iter().zip(&extra_h).map(|(&h, &e)| h + e).collect();
    let sizes = NodeSizes {
        box_w,
        box_h,
        lay_w,
        lay_h,
        extra_h,
        self_label_w,
        tag_right,
    };

    let mut placed: Vec<Placed> = (0..n)
        .map(|_| Placed {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
            cx: 0,
            cy: 0,
            rank: 0,
        })
        .collect();

    let plan = if vertical {
        place_td(&ranks, max_rank, &by_rank, &sizes, graph, &mut placed)
    } else {
        place_lr(&ranks, max_rank, &by_rank, &sizes, graph, &mut placed)
    };
    let (canvas_w, canvas_h) = plan.canvas;

    if let Some(mw) = max_width {
        if canvas_w > mw {
            return Err(Oversize::Width);
        }
    }
    if canvas_w.saturating_mul(canvas_h) > MAX_CANVAS_CELLS {
        return Err(Oversize::Cells);
    }

    let mut canvas = Canvas::new(canvas_w, canvas_h);
    for (idx, extra) in extras.iter().enumerate() {
        let Some(p) = placed.get(idx) else {
            continue;
        };
        match extra {
            NodeExtra::Frame(sub) => {
                let Some(node) = graph.nodes.get(idx) else {
                    continue;
                };
                draw_frame(&mut canvas, p, &node.label, sub);
            }
            NodeExtra::Compartments(sections) => draw_class_box(&mut canvas, p, sections),
            NodeExtra::Plain => {
                let Some(wrap) = wrapped.get(idx) else {
                    continue;
                };
                let Some(node) = graph.nodes.get(idx) else {
                    continue;
                };
                if graph.dir == Dir::Up {
                    // The BT flip mirrors rows, so feed label lines bottom-up to read top-down after it.
                    let reversed: Vec<String> = wrap.iter().rev().cloned().collect();
                    draw_box(&mut canvas, p, &reversed, node.shape);
                } else {
                    draw_box(&mut canvas, p, wrap, node.shape);
                }
            }
        }
    }
    for (i, edge) in graph.edges.iter().enumerate() {
        canvas.cur_style = match edge.line {
            LineKind::Solid => STY_SOLID,
            LineKind::Dotted => STY_DOT,
            LineKind::Thick => STY_THICK,
        };
        if edge.from == edge.to {
            if let Some(p) = placed.get(edge.from) {
                route_self(&mut canvas, p, edge);
            }
            continue;
        }
        let (Some(from), Some(to)) = (placed.get(edge.from), placed.get(edge.to)) else {
            continue;
        };
        let adjacent = to.rank == from.rank + 1;
        let Some(&band) = plan.band_end.get(from.rank) else {
            continue;
        };
        let Some(&edge_bus) = plan.edge_bus.get(i) else {
            continue;
        };
        let Some(&edge_lane) = plan.edge_lane.get(i) else {
            continue;
        };
        let bus = band + edge_bus;
        let lane = plan.lane_base + edge_lane;
        match (vertical, adjacent) {
            (true, true) => route_forward(&mut canvas, from, to, edge, bus),
            // Drawn as connector tags below.
            (true, false) => {}
            (false, true) => route_forward_lr(&mut canvas, from, to, edge, bus),
            (false, false) => route_back_lr(&mut canvas, from, to, edge, lane),
        }
    }
    if let Some(tags) = &tags {
        tags.draw_on(&mut canvas, &placed);
    }

    canvas.finalize_mask();
    Ok(canvas)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Item {
    Node(usize),
    Group(usize),
}

pub(super) fn render_graph(
    graph: &Graph,
    styles: &MermaidStyles,
    max_width: Option<usize>,
) -> Result<MermaidArt, Oversize> {
    if graph.groups.is_empty() {
        layout_flowchart(graph, styles, max_width)
    } else {
        render_grouped(graph, styles, max_width)
    }
}

fn render_grouped(
    graph: &Graph,
    styles: &MermaidStyles,
    max_width: Option<usize>,
) -> Result<MermaidArt, Oversize> {
    let mut proxy: HashMap<usize, usize> = HashMap::new();
    for (gi, g) in graph.groups.iter().enumerate() {
        if let Some(&ni) = graph.index.get(&g.id) {
            proxy.insert(ni, gi);
        }
    }

    let group_chain = |g: Option<usize>| -> Vec<usize> {
        let mut chain = Vec::new();
        let mut cur = g;
        while let Some(gi) = cur {
            chain.push(gi);
            cur = graph.groups.get(gi).and_then(|g| g.parent);
        }
        chain.reverse();
        chain
    };
    let endpoint = |n: usize| -> (Item, Vec<usize>) {
        match proxy.get(&n) {
            Some(&gi) => (
                Item::Group(gi),
                group_chain(graph.groups.get(gi).and_then(|g| g.parent)),
            ),
            None => (
                Item::Node(n),
                group_chain(graph.node_group.get(n).copied().flatten()),
            ),
        }
    };

    let mut scope_edges: HashMap<Option<usize>, Vec<(Item, Item, usize)>> = HashMap::new();
    let mut referenced: Vec<bool> = vec![false; graph.groups.len()];
    for (ei, e) in graph.edges.iter().enumerate() {
        let (item_f, chain_f) = endpoint(e.from);
        let (item_t, chain_t) = endpoint(e.to);
        let k = chain_f
            .iter()
            .zip(&chain_t)
            .take_while(|(a, b)| a == b)
            .count();
        let scope = k.checked_sub(1).and_then(|j| chain_f.get(j)).copied();
        let f = chain_f.get(k).copied().map_or(item_f, Item::Group);
        let t = chain_t.get(k).copied().map_or(item_t, Item::Group);
        if let Item::Group(gi) = f {
            if let Some(flag) = referenced.get_mut(gi) {
                *flag = true;
            }
        }
        if let Item::Group(gi) = t {
            if let Some(flag) = referenced.get_mut(gi) {
                *flag = true;
            }
        }
        scope_edges.entry(scope).or_default().push((f, t, ei));
    }

    let mut direct_nodes: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (ni, g) in graph.node_group.iter().enumerate() {
        if !proxy.contains_key(&ni) {
            direct_nodes.entry(*g).or_default().push(ni);
        }
    }
    let mut keep = vec![false; graph.groups.len()];
    for gi in (0..graph.groups.len()).rev() {
        let has_nodes = direct_nodes.get(&Some(gi)).is_some_and(|v| !v.is_empty());
        let has_children = (0..graph.groups.len()).any(|c| {
            graph.groups.get(c).is_some_and(|g| g.parent == Some(gi)) && keep.get(c) == Some(&true)
        });
        if let Some(slot) = keep.get_mut(gi) {
            *slot = has_nodes || has_children || referenced.get(gi) == Some(&true);
        }
    }

    let mut canvas = build_scope(
        graph,
        None,
        &scope_edges,
        &direct_nodes,
        &keep,
        max_width,
        &mut 0,
    )?;
    match graph.dir {
        Dir::Up => canvas.flip_vertical(),
        Dir::Left => canvas.flip_horizontal(),
        Dir::Down | Dir::Right => {}
    }
    let styled_lines = canvas.to_lines(styles);
    Ok(MermaidArt { styled_lines })
}

fn build_scope(
    graph: &Graph,
    scope: Option<usize>,
    scope_edges: &HashMap<Option<usize>, Vec<(Item, Item, usize)>>,
    direct_nodes: &HashMap<Option<usize>, Vec<usize>>,
    keep: &[bool],
    max_width: Option<usize>,
    next_tag: &mut usize,
) -> Result<Canvas, Oversize> {
    let mut items: Vec<Item> = Vec::new();
    if let Some(nodes) = direct_nodes.get(&scope) {
        items.extend(nodes.iter().map(|&n| Item::Node(n)));
    }
    let child_groups: Vec<usize> = (0..graph.groups.len())
        .filter(|&gi| {
            graph.groups.get(gi).is_some_and(|g| g.parent == scope) && keep.get(gi) == Some(&true)
        })
        .collect();
    items.extend(child_groups.iter().map(|&gi| Item::Group(gi)));

    if items.is_empty() {
        return Ok(Canvas::new(1, 1));
    }

    let mut index_of: HashMap<Item, usize> = HashMap::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut extras: Vec<NodeExtra> = Vec::new();
    for item in &items {
        index_of.insert(*item, nodes.len());
        match item {
            Item::Node(ni) => {
                let Some(node) = graph.nodes.get(*ni) else {
                    continue;
                };
                nodes.push(Node {
                    label: node.label.clone(),
                    shape: node.shape,
                });
                extras.push(NodeExtra::Plain);
            }
            Item::Group(gi) => {
                let sub = build_scope(
                    graph,
                    Some(*gi),
                    scope_edges,
                    direct_nodes,
                    keep,
                    None,
                    next_tag,
                )?;
                let Some(group) = graph.groups.get(*gi) else {
                    continue;
                };
                nodes.push(Node {
                    label: group.label.clone(),
                    shape: Shape::Rect,
                });
                extras.push(NodeExtra::Frame(sub));
            }
        }
    }

    let mut edges: Vec<Edge> = Vec::new();
    if let Some(list) = scope_edges.get(&scope) {
        for (f, t, ei) in list {
            let (Some(&fi), Some(&ti)) = (index_of.get(f), index_of.get(t)) else {
                continue;
            };
            let Some(e) = graph.edges.get(*ei) else {
                continue;
            };
            edges.push(Edge {
                from: fi,
                to: ti,
                label: e.label.clone(),
                head_to: e.head_to,
                head_from: e.head_from,
                line: e.line,
            });
        }
    }

    let synth = Graph {
        nodes,
        edges,
        index: HashMap::new(),
        groups: Vec::new(),
        node_group: Vec::new(),
        cur_group: None,
        over_cap: false,
        dir: graph.dir,
    };
    layout_canvas(&synth, &extras, max_width, next_tag)
}

fn draw_class_box(canvas: &mut Canvas, p: &Placed, sections: &[Vec<String>]) {
    draw_box(canvas, p, &[], Shape::Rect);
    let inner = p.w.saturating_sub(2 * PAD + 2).max(1);
    let mut row = p.y + 1;
    let mut first = true;
    for (si, section) in sections.iter().enumerate() {
        if section.is_empty() {
            continue;
        }
        if !first {
            canvas.set(p.x, row, '├', Cls::Border);
            for x in (p.x + 1)..(p.x + p.w - 1) {
                canvas.set(x, row, '─', Cls::Border);
            }
            canvas.set(p.x + p.w - 1, row, '┤', Cls::Border);
            row += 1;
        }
        first = false;
        for line in section {
            let text = fit_label(line, inner);
            let tx = if si == 0 {
                p.x + 1 + PAD + inner.saturating_sub(text.width()) / 2
            } else {
                p.x + 1 + PAD
            };
            draw_seq_text(canvas, &text, tx, row, Cls::Text);
            row += 1;
        }
    }
}

fn draw_frame(canvas: &mut Canvas, p: &Placed, title: &str, sub: &Canvas) {
    draw_box(canvas, p, &[], Shape::Rect);
    let t = fit_label(title, p.w.saturating_sub(4));
    draw_seq_text(canvas, &format!(" {t} "), p.x + 1, p.y, Cls::Text);
    let ox = p.x + 1 + (p.w - 2 - sub.w) / 2;
    let oy = p.y + 1 + (p.h - 2 - sub.h) / 2;
    canvas.blit(sub, ox, oy);
}

fn bus_spans_td(
    graph: &Graph,
    ranks: &[usize],
    centers: &[usize],
    r: usize,
    exact: bool,
) -> Vec<(usize, usize, usize, usize, usize)> {
    graph
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            let (Some(&cf), Some(&ct), Some(&rf), Some(&rt)) = (
                centers.get(e.from),
                centers.get(e.to),
                ranks.get(e.from),
                ranks.get(e.to),
            ) else {
                return false;
            };
            let jogs = if exact { cf != ct } else { cf.abs_diff(ct) > 1 };
            e.from != e.to && rf == r && rt == r + 1 && jogs
        })
        .filter_map(|(i, e)| {
            let cf = *centers.get(e.from)?;
            let ct = *centers.get(e.to)?;
            let a = cf.min(ct);
            let b = cf.max(ct);
            Some((a, b, e.from, e.to, i))
        })
        .collect()
}

fn lane_spans(
    graph: &Graph,
    ranks: &[usize],
    placed: &[Placed],
    vertical: bool,
) -> Vec<(usize, usize, usize, usize, usize)> {
    graph
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.from != e.to
                && ranks
                    .get(e.to)
                    .zip(ranks.get(e.from))
                    .is_some_and(|(&rt, &rf)| rt != rf + 1)
        })
        .filter_map(|(i, e)| {
            let (pf, pt) = (placed.get(e.from)?, placed.get(e.to)?);
            let (a, b) = if vertical {
                (pf.cy.min(pt.cy), pf.cy.max(pt.cy))
            } else {
                (pf.cx.min(pt.cx), pf.cx.max(pt.cx))
            };
            Some((a, b, e.from, e.to, i))
        })
        .collect()
}

fn place_td(
    ranks: &[usize],
    max_rank: usize,
    by_rank: &[Vec<usize>],
    sizes: &NodeSizes,
    graph: &Graph,
    placed: &mut [Placed],
) -> RoutePlan {
    let gap_after = label_gaps(graph, ranks, sizes.lay_w.len());
    let centers = assign_positions(by_rank, &sizes.lay_w, &gap_after, &graph.edges, ranks);

    let mut edge_bus = vec![0usize; graph.edges.len()];
    let mut bus_tracks = vec![0usize; max_rank + 1];
    for (r, tracks) in bus_tracks.iter_mut().enumerate().take(max_rank) {
        let spans = bus_spans_td(graph, ranks, &centers, r, false);
        if spans.is_empty() {
            continue;
        }
        let (assigned, count) = assign_tracks(&spans);
        for (idx, slot) in assigned {
            if let Some(bus) = edge_bus.get_mut(idx) {
                *bus = slot;
            }
        }
        *tracks = count;
    }

    let rank_h: Vec<usize> = by_rank
        .iter()
        .map(|row| {
            row.iter()
                .filter_map(|&i| {
                    Some(sizes.box_h.get(i).copied()? + sizes.extra_h.get(i).copied()?)
                })
                .max()
                .unwrap_or(3)
        })
        .collect();
    let mut rank_y = vec![0usize; max_rank + 1];
    for r in 1..=max_rank {
        let Some(prev) = r.checked_sub(1) else {
            continue;
        };
        let Some(&prev_bus) = bus_tracks.get(prev) else {
            continue;
        };
        let Some(&prev_y) = rank_y.get(prev) else {
            continue;
        };
        let Some(&prev_h) = rank_h.get(prev) else {
            continue;
        };
        let gap = GAP_Y.max(prev_bus + 1);
        if let Some(y) = rank_y.get_mut(r) {
            *y = prev_y + prev_h + gap;
        }
    }
    let canvas_h =
        rank_y.get(max_rank).copied().unwrap_or(0) + rank_h.get(max_rank).copied().unwrap_or(0);
    let band_end: Vec<usize> = (0..=max_rank)
        .filter_map(|r| Some(rank_y.get(r).copied()? + rank_h.get(r).copied()?))
        .collect();

    let mut diagram_w = 1;
    for (r, row) in by_rank.iter().enumerate() {
        for &idx in row {
            let Some(&w) = sizes.box_w.get(idx) else {
                continue;
            };
            let Some(&h) = sizes.box_h.get(idx) else {
                continue;
            };
            let Some(&cx) = centers.get(idx) else {
                continue;
            };
            let extra = sizes.extra_h.get(idx).copied().unwrap_or(0);
            let Some(&ry) = rank_y.get(r) else {
                continue;
            };
            let Some(&rh) = rank_h.get(r) else {
                continue;
            };
            let x = cx.saturating_sub(w / 2);
            let y = ry + (rh - h - extra) / 2;
            if let Some(slot) = placed.get_mut(idx) {
                *slot = Placed {
                    x,
                    y,
                    w,
                    h,
                    cx,
                    cy: y + h / 2,
                    rank: r,
                };
            }
            diagram_w = diagram_w.max(x + w + sizes.tag_right.get(idx).copied().unwrap_or(0));
            if extra > 0 {
                if let Some(&sl) = sizes.self_label_w.get(idx) {
                    if sl > 0 {
                        diagram_w = diagram_w.max(x + w + 2 + sl);
                    }
                }
            }
        }
    }

    // Edges that skip a rank or point back are connector tags (see `ConnectorTags`): their
    // labels ride in the tag and they need no lanes.
    let mut canvas_w = diagram_w;
    for e in &graph.edges {
        let adjacent = ranks
            .get(e.to)
            .zip(ranks.get(e.from))
            .is_some_and(|(&rt, &rf)| rt == rf + 1);
        if let (true, Some(label), Some(p)) = (adjacent, &e.label, placed.get(e.to)) {
            canvas_w = canvas_w.max(p.cx + EDGE_LABEL_GAP + 1 + label.width().min(MAX_LABEL));
        }
    }

    RoutePlan {
        canvas: (canvas_w, canvas_h),
        band_end,
        edge_bus,
        lane_base: 0,
        edge_lane: vec![0; graph.edges.len()],
    }
}

fn place_lr(
    ranks: &[usize],
    max_rank: usize,
    by_rank: &[Vec<usize>],
    sizes: &NodeSizes,
    graph: &Graph,
    placed: &mut [Placed],
) -> RoutePlan {
    let col_w: Vec<usize> = by_rank
        .iter()
        .map(|row| {
            row.iter()
                .filter_map(|&i| sizes.box_w.get(i).copied())
                .max()
                .unwrap_or(0)
        })
        .collect();

    let max_label = graph
        .edges
        .iter()
        .filter(|e| {
            e.from == e.to
                || ranks
                    .get(e.to)
                    .zip(ranks.get(e.from))
                    .is_some_and(|(&rt, &rf)| rt == rf + 1)
        })
        .filter_map(|e| e.label.as_ref().map(|l| l.width().min(MAX_LABEL)))
        .max()
        .unwrap_or(0);
    let base_gap = (GAP_X + 1).max(max_label + 3);

    let gap_after = vec![1; sizes.lay_h.len()];
    let centers = assign_positions(by_rank, &sizes.lay_h, &gap_after, &graph.edges, ranks);

    let mut edge_bus = vec![0usize; graph.edges.len()];
    let mut bus_tracks = vec![0usize; max_rank + 1];
    for (r, tracks) in bus_tracks.iter_mut().enumerate().take(max_rank) {
        let spans = bus_spans_td(graph, ranks, &centers, r, true);
        if spans.is_empty() {
            continue;
        }
        let (assigned, count) = assign_tracks(&spans);
        for (idx, slot) in assigned {
            if let Some(bus) = edge_bus.get_mut(idx) {
                *bus = slot;
            }
        }
        *tracks = count;
    }

    let mut rank_x = vec![0usize; max_rank + 1];
    for r in 1..=max_rank {
        let Some(prev) = r.checked_sub(1) else {
            continue;
        };
        let Some(&prev_bus) = bus_tracks.get(prev) else {
            continue;
        };
        let Some(&prev_x) = rank_x.get(prev) else {
            continue;
        };
        let Some(&prev_w) = col_w.get(prev) else {
            continue;
        };
        let gap = base_gap.max(prev_bus + 1);
        if let Some(x) = rank_x.get_mut(r) {
            *x = prev_x + prev_w + gap;
        }
    }
    let extra_right = by_rank
        .get(max_rank)
        .into_iter()
        .flatten()
        .filter(|&&i| {
            sizes.extra_h.get(i).copied().unwrap_or(0) > 0
                && sizes.self_label_w.get(i).copied().unwrap_or(0) > 0
        })
        .filter_map(|&i| sizes.self_label_w.get(i).map(|&sl| 2 + sl))
        .max()
        .unwrap_or(0);
    let canvas_w = rank_x.get(max_rank).copied().unwrap_or(0)
        + col_w.get(max_rank).copied().unwrap_or(0)
        + extra_right;
    let band_end: Vec<usize> = (0..=max_rank)
        .filter_map(|r| Some(rank_x.get(r).copied()? + col_w.get(r).copied()?))
        .collect();

    let mut diagram_h = 1;
    for (r, row) in by_rank.iter().enumerate() {
        let Some(&x) = rank_x.get(r) else {
            continue;
        };
        for &idx in row {
            let Some(&w) = sizes.box_w.get(idx) else {
                continue;
            };
            let Some(&h) = sizes.box_h.get(idx) else {
                continue;
            };
            let Some(&cy) = centers.get(idx) else {
                continue;
            };
            let extra = sizes.extra_h.get(idx).copied().unwrap_or(0);
            let y = cy.saturating_sub(usize::midpoint(h, extra));
            if let Some(slot) = placed.get_mut(idx) {
                *slot = Placed {
                    x,
                    y,
                    w,
                    h,
                    cx: x + w / 2,
                    cy: y + h / 2,
                    rank: r,
                };
            }
            diagram_h = diagram_h.max(y + h + extra);
        }
    }

    let mut edge_lane = vec![0usize; graph.edges.len()];
    let lanes = lane_spans(graph, ranks, placed, false);
    let (canvas_h, lane_base) = if lanes.is_empty() {
        (diagram_h, 0)
    } else {
        let (assigned, count) = assign_tracks(&lanes);
        for (idx, slot) in assigned {
            if let Some(lane) = edge_lane.get_mut(idx) {
                *lane = slot;
            }
        }
        (diagram_h + 1 + count, diagram_h + 1)
    };

    RoutePlan {
        canvas: (canvas_w, canvas_h),
        band_end,
        edge_bus,
        lane_base,
        edge_lane,
    }
}

struct RoutePlan {
    canvas: (usize, usize),
    band_end: Vec<usize>,
    edge_bus: Vec<usize>,
    lane_base: usize,
    edge_lane: Vec<usize>,
}

fn assign_tracks(spans: &[(usize, usize, usize, usize, usize)]) -> (Vec<(usize, usize)>, usize) {
    let mut sorted = spans.to_vec();
    sorted.sort_unstable();
    let mut tracks: Vec<Vec<(usize, usize, usize, usize)>> = Vec::new();
    let mut out = Vec::with_capacity(sorted.len());
    for &(s, e, f, t, idx) in &sorted {
        let compatible = |members: &Vec<(usize, usize, usize, usize)>| {
            members
                .iter()
                .all(|&(s2, e2, f2, t2)| e2 + 2 <= s || e + 2 <= s2 || f2 == f || t2 == t)
        };
        let slot = tracks.iter().position(compatible).unwrap_or_else(|| {
            tracks.push(Vec::new());
            tracks.len() - 1
        });
        if let Some(track) = tracks.get_mut(slot) {
            track.push((s, e, f, t));
        }
        out.push((idx, slot));
    }
    (out, tracks.len())
}

/// Reorder nodes within each rank to minimize edge crossings (Sugiyama-style barycenter sweeps).
/// Alternate down/up passes sort each rank by the mean position of its forward neighbours.
/// The pass keeps the ordering with the fewest crossings between adjacent ranks.
pub(super) fn order_ranks(by_rank: &mut [Vec<usize>], edges: &[Edge], ranks: &[usize]) {
    let n = ranks.len();
    if by_rank.len() < 2 || n < 3 {
        return;
    }
    let mut parents: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in edges {
        if e.from != e.to
            && ranks
                .get(e.to)
                .zip(ranks.get(e.from))
                .is_some_and(|(&rt, &rf)| rt > rf)
        {
            if let Some(p) = parents.get_mut(e.to) {
                p.push(e.from);
            }
            if let Some(c) = children.get_mut(e.from) {
                c.push(e.to);
            }
        }
    }

    let mut pos = vec![0usize; n];
    let set_pos = |by_rank: &[Vec<usize>], pos: &mut Vec<usize>| {
        for row in by_rank {
            for (i, &v) in row.iter().enumerate() {
                if let Some(slot) = pos.get_mut(v) {
                    *slot = i;
                }
            }
        }
    };
    set_pos(by_rank, &mut pos);

    let mut best: Vec<Vec<usize>> = by_rank.to_vec();
    let mut best_crossings = count_crossings(edges, ranks, &pos);
    if best_crossings == 0 {
        return;
    }

    for it in 0..8 {
        if it % 2 == 0 {
            for row in by_rank.iter_mut().skip(1) {
                sort_by_barycenter(row, &parents, &pos);
                for (i, &v) in row.iter().enumerate() {
                    if let Some(slot) = pos.get_mut(v) {
                        *slot = i;
                    }
                }
            }
        } else {
            let Some(prefix) = by_rank
                .len()
                .checked_sub(1)
                .and_then(|last| by_rank.get_mut(..last))
            else {
                continue;
            };
            for row in prefix.iter_mut().rev() {
                sort_by_barycenter(row, &children, &pos);
                for (i, &v) in row.iter().enumerate() {
                    if let Some(slot) = pos.get_mut(v) {
                        *slot = i;
                    }
                }
            }
        }
        let crossings = count_crossings(edges, ranks, &pos);
        if crossings < best_crossings {
            best_crossings = crossings;
            best = by_rank.to_vec();
        }
        if best_crossings == 0 {
            break;
        }
    }

    for (row, b) in by_rank.iter_mut().zip(best) {
        *row = b;
    }
}

fn sort_by_barycenter(row: &mut [usize], neigh: &[Vec<usize>], pos: &[usize]) {
    let mut keyed: Vec<(f64, usize)> = row
        .iter()
        .map(|&v| {
            let key = match neigh.get(v) {
                Some(ns) if !ns.is_empty() => {
                    ns.iter()
                        .filter_map(|&u| pos.get(u).map(|&p| p as f64))
                        .sum::<f64>()
                        / ns.len() as f64
                }
                _ => pos.get(v).copied().unwrap_or(0) as f64,
            };
            (key, v)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (slot, (_, v)) in row.iter_mut().zip(keyed) {
        *slot = v;
    }
}

pub(super) fn count_crossings(edges: &[Edge], ranks: &[usize], pos: &[usize]) -> usize {
    let adjacent: Vec<(usize, usize, usize)> = edges
        .iter()
        .filter(|e| {
            e.from != e.to
                && ranks
                    .get(e.to)
                    .zip(ranks.get(e.from))
                    .is_some_and(|(&rt, &rf)| rt == rf + 1)
        })
        .filter_map(|e| Some((*ranks.get(e.from)?, *pos.get(e.from)?, *pos.get(e.to)?)))
        .collect();
    let mut crossings = 0;
    for (i, a) in adjacent.iter().enumerate() {
        let Some(rest) = adjacent.get(i + 1..) else {
            continue;
        };
        for b in rest {
            if a.0 == b.0 && ((a.1 < b.1 && a.2 > b.2) || (a.1 > b.1 && a.2 < b.2)) {
                crossings += 1;
            }
        }
    }
    crossings
}

/// Assign a center coordinate (along the cross-axis) to every node so nodes line up under their neighbours.
/// Iterative barycenter relaxation straightens chains and centers branches.
/// Each node drifts toward the average of its forward neighbours while ranks keep order and a minimum `sep` between boxes.
/// Gap to the right of each node: `GAP_X`, widened so the label drawn right of an
/// incoming forward edge's arrow head fits before the next column.
fn label_gaps(graph: &Graph, ranks: &[usize], count: usize) -> Vec<usize> {
    let mut gaps = vec![GAP_X; count];
    for e in &graph.edges {
        let Some(label) = &e.label else {
            continue;
        };
        let forward = e.from != e.to
            && ranks
                .get(e.to)
                .zip(ranks.get(e.from))
                .is_some_and(|(&rt, &rf)| rt > rf);
        if !forward {
            continue;
        }
        if let Some(gap) = gaps.get_mut(e.to) {
            *gap = (*gap).max(label.width().min(MAX_LABEL) + EDGE_LABEL_GAP);
        }
    }
    gaps
}

fn assign_positions(
    by_rank: &[Vec<usize>],
    size: &[usize],
    gap_after: &[usize],
    edges: &[Edge],
    ranks: &[usize],
) -> Vec<usize> {
    let n = size.len();
    let mut parents: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in edges {
        if e.from != e.to
            && ranks
                .get(e.to)
                .zip(ranks.get(e.from))
                .is_some_and(|(&rt, &rf)| rt > rf)
        {
            if let Some(p) = parents.get_mut(e.to) {
                p.push(e.from);
            }
            if let Some(c) = children.get_mut(e.from) {
                c.push(e.to);
            }
        }
    }

    let mut pos = vec![0f64; n];
    for row in by_rank {
        let mut x = 0f64;
        for &v in row {
            let half = size.get(v).copied().unwrap_or(0) as f64 / 2.0;
            x += half;
            if let Some(slot) = pos.get_mut(v) {
                *slot = x;
            }
            x += half + gap_after.get(v).copied().unwrap_or(0) as f64;
        }
    }

    for it in 0..10 {
        if it % 2 == 0 {
            for row in by_rank {
                relax_rank(row, &parents, &mut pos, size, gap_after);
            }
        } else {
            for row in by_rank.iter().rev() {
                relax_rank(row, &children, &mut pos, size, gap_after);
            }
        }
    }

    let min_left = (0..n)
        .filter_map(|v| Some(*pos.get(v)? - *size.get(v)? as f64 / 2.0))
        .fold(f64::INFINITY, f64::min);
    let min_left = if min_left.is_finite() { min_left } else { 0.0 };
    (0..n)
        .map(|v| {
            (pos.get(v).copied().unwrap_or(0.0) - min_left)
                .round()
                .max(0.0) as usize
        })
        .collect()
}

fn relax_rank(
    nodes: &[usize],
    neigh: &[Vec<usize>],
    pos: &mut [f64],
    size: &[usize],
    gap_after: &[usize],
) {
    let n = nodes.len();
    if n == 0 {
        return;
    }
    let desired: Vec<f64> = nodes
        .iter()
        .map(|&v| match neigh.get(v) {
            Some(ns) if !ns.is_empty() => {
                ns.iter().filter_map(|&u| pos.get(u).copied()).sum::<f64>() / ns.len() as f64
            }
            _ => pos.get(v).copied().unwrap_or(0.0),
        })
        .collect();

    let half = |i: usize| {
        nodes
            .get(i)
            .and_then(|&ni| size.get(ni))
            .copied()
            .unwrap_or(0) as f64
            / 2.0
    };
    let gap = |i: usize| {
        nodes
            .get(i)
            .and_then(|&ni| gap_after.get(ni))
            .copied()
            .unwrap_or(0) as f64
    };
    let mut left = vec![0f64; n];
    let mut right = vec![0f64; n];
    for i in 0..n {
        let Some(&d) = desired.get(i) else {
            continue;
        };
        let val = if i == 0 {
            d
        } else {
            match i.checked_sub(1).and_then(|j| left.get(j)).copied() {
                Some(prev) => d.max(prev + half(i - 1) + gap(i - 1) + half(i)),
                None => d,
            }
        };
        if let Some(slot) = left.get_mut(i) {
            *slot = val;
        }
    }
    for i in (0..n).rev() {
        let Some(&d) = desired.get(i) else {
            continue;
        };
        let val = if i == n - 1 {
            d
        } else {
            match right.get(i + 1).copied() {
                Some(next) => d.min(next - half(i + 1) - gap(i) - half(i)),
                None => d,
            }
        };
        if let Some(slot) = right.get_mut(i) {
            *slot = val;
        }
    }
    for i in 0..n {
        let Some(&ni) = nodes.get(i) else {
            continue;
        };
        let Some(&l) = left.get(i) else {
            continue;
        };
        let Some(&r) = right.get(i) else {
            continue;
        };
        if let Some(slot) = pos.get_mut(ni) {
            *slot = f64::midpoint(l, r);
        }
    }
    for i in 1..n {
        let Some(prev) = i.checked_sub(1) else {
            continue;
        };
        let Some(&prev_n) = nodes.get(prev) else {
            continue;
        };
        let Some(&cur_n) = nodes.get(i) else {
            continue;
        };
        let Some(&prev_p) = pos.get(prev_n) else {
            continue;
        };
        let min_p = prev_p + half(prev) + gap(prev) + half(i);
        if let Some(slot) = pos.get_mut(cur_n) {
            if *slot < min_p {
                *slot = min_p;
            }
        }
    }
}

pub(super) fn wrap_label(label: &str, width: usize, max_lines: usize) -> Vec<String> {
    let width = width.max(1);
    let char_w = |c: char| char_width(c).max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0usize;
    for word in label.split_whitespace() {
        let ww = word.width();
        if ww > width {
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            let mut chunk = String::new();
            let mut chunk_w = 0usize;
            for ch in word.chars() {
                let cw = char_w(ch);
                if chunk_w + cw > width && !chunk.is_empty() {
                    // Prefer breaking after the last identifier boundary so a long token is not sliced mid-segment; fall back to a per-char break
                    let carry = match chunk.rfind(LABEL_BREAK_CHARS) {
                        Some(p) => chunk.split_off(p + 1),
                        None => String::new(),
                    };
                    lines.push(std::mem::take(&mut chunk));
                    chunk_w = carry.chars().map(char_w).sum();
                    chunk = carry;
                }
                chunk.push(ch);
                chunk_w += cw;
            }
            cur = chunk;
            cur_w = chunk_w;
        } else if cur.is_empty() {
            cur.push_str(word);
            cur_w = ww;
        } else if cur_w + 1 + ww <= width {
            cur.push(' ');
            cur.push_str(word);
            cur_w += 1 + ww;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
            cur_w = ww;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let target = width.saturating_sub(1).max(1);
            let mut s = String::new();
            let mut sw = 0usize;
            for ch in last.chars() {
                let cw = char_w(ch);
                if sw + cw > target {
                    break;
                }
                s.push(ch);
                sw += cw;
            }
            s.push('…');
            *last = s;
        }
    }
    lines
}

pub(super) fn fit_label(label: &str, inner: usize) -> String {
    if label.width() <= inner {
        return label.to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for c in label.chars() {
        let cw = char_width(c);
        if used + cw + 1 > inner {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

pub(super) fn draw_box(canvas: &mut Canvas, p: &Placed, lines: &[String], shape: Shape) {
    let (left, top, width, height) = (p.x, p.y, p.w, p.h);
    let right = left + width - 1;
    let bottom = top + height - 1;

    let (tl, tr, bl, br) = match shape {
        Shape::Round | Shape::Diamond => ('╭', '╮', '╰', '╯'),
        Shape::Rect => ('┌', '┐', '└', '┘'),
    };
    canvas.set(left, top, tl, Cls::Border);
    canvas.set(right, top, tr, Cls::Border);
    canvas.set(left, bottom, bl, Cls::Border);
    canvas.set(right, bottom, br, Cls::Border);

    for col in (left + 1)..right {
        canvas.add_bits(col, top, L | R);
        canvas.add_bits(col, bottom, L | R);
    }
    for row in (top + 1)..bottom {
        canvas.add_bits(left, row, U | D);
        canvas.add_bits(right, row, U | D);
    }

    for row in top..=bottom {
        for col in left..=right {
            let idx = canvas.idx(col, row);
            if let Some(occ) = canvas.occupied.get_mut(idx) {
                *occ = true;
            }
        }
    }

    let inner = width.saturating_sub(2 * PAD + 2).max(1);
    for (li, line) in lines.iter().enumerate() {
        let row = top + 1 + li;
        let text = fit_label(line, inner);
        let tw = text.width();
        let text_x = left + 1 + PAD + inner.saturating_sub(tw) / 2;
        let mut cur = text_x;
        for c in text.chars() {
            let cw = char_width(c).max(1);
            canvas.set(cur, row, c, Cls::Text);
            // Wide glyphs (CJK, emoji) own a second column; mark it as a continuation so the line builder doesn't emit a stray space
            for k in 1..cw {
                canvas.set(cur + k, row, CONT, Cls::Text);
            }
            cur += cw;
        }
    }
}

fn route_forward(canvas: &mut Canvas, from: &Placed, to: &Placed, edge: &Edge, bus: usize) {
    let tx = to.cx;
    let bx = if from.cx.abs_diff(tx) <= 1 {
        tx
    } else {
        from.cx
    };
    let by = from.y + from.h - 1;
    let head_row = to.y - 1;

    canvas.junction(bx, by, D);
    canvas.seg_v(bx, by, bus);
    if bx == tx {
        canvas.seg_v(bx, bus, head_row);
    } else {
        canvas.seg_h(bus, bx, tx);
        canvas.seg_v(tx, bus, head_row);
    }

    if edge.head_to == Head::None {
        canvas.add_bits(tx, head_row, U);
    } else {
        canvas.set(tx, head_row, head_glyph(edge.head_to, '▼'), Cls::Edge);
    }
    if edge.head_from != Head::None {
        canvas.set(bx, by, head_glyph(edge.head_from, '▲'), Cls::Edge);
    }

    if let Some(label) = &edge.label {
        place_label(canvas, label, head_row, tx + EDGE_LABEL_GAP);
    }
}

pub(super) fn head_glyph(head: Head, arrow: char) -> char {
    match head {
        Head::Circle => 'o',
        Head::Cross => '×',
        Head::DiamondFill => '◆',
        Head::DiamondOpen => '◇',
        Head::Triangle => match arrow {
            '▼' => '▽',
            '▲' => '△',
            '◄' => '◁',
            '▶' => '▷',
            other => other,
        },
        Head::None | Head::Arrow => arrow,
    }
}

fn route_self(canvas: &mut Canvas, p: &Placed, edge: &Edge) {
    let bottom = p.y + p.h - 1;
    let exit_x = p.cx + 1;
    let ret_x = p.x + p.w - 2;
    if ret_x <= exit_x || bottom + 2 >= canvas.h {
        return;
    }
    let (v, h, bl, br) = match edge.line {
        LineKind::Dotted => ('╎', '╌', '╰', '╯'),
        LineKind::Thick => ('┃', '━', '┗', '┛'),
        LineKind::Solid => ('│', '─', '╰', '╯'),
    };
    canvas.junction(exit_x, bottom, D);
    canvas.set(exit_x, bottom + 1, v, Cls::Edge);
    canvas.set(exit_x, bottom + 2, bl, Cls::Edge);
    for x in (exit_x + 1)..ret_x {
        canvas.set(x, bottom + 2, h, Cls::Edge);
    }
    canvas.set(ret_x, bottom + 2, br, Cls::Edge);
    canvas.set(ret_x, bottom + 1, head_glyph(edge.head_to, '▲'), Cls::Edge);
    if let Some(label) = &edge.label {
        place_label(canvas, label, bottom + 1, p.x + p.w + 1);
    }
}

fn route_forward_lr(canvas: &mut Canvas, from: &Placed, to: &Placed, edge: &Edge, bus: usize) {
    let rx = from.x + from.w - 1;
    let ry = from.cy;
    let ly = to.cy;
    let head_col = to.x - 1;

    canvas.junction(rx, ry, R);
    canvas.seg_h(ry, rx, bus);
    if ry == ly {
        canvas.seg_h(ry, bus, head_col);
    } else {
        canvas.seg_v(bus, ry, ly);
        canvas.seg_h(ly, bus, head_col);
    }

    if edge.head_to == Head::None {
        canvas.add_bits(head_col, ly, R);
    } else {
        canvas.set(head_col, ly, head_glyph(edge.head_to, '▶'), Cls::Edge);
    }
    if edge.head_from != Head::None {
        canvas.set(rx, ry, head_glyph(edge.head_from, '◄'), Cls::Edge);
    }

    if let Some(label) = &edge.label {
        place_label(canvas, label, ly.saturating_sub(1), bus + 1);
    }
}

fn route_back_lr(canvas: &mut Canvas, from: &Placed, to: &Placed, edge: &Edge, lane_y: usize) {
    let sx = from.cx;
    let sy = from.y + from.h - 1;
    let tx = to.cx;
    let ty = to.y + to.h - 1;

    canvas.junction(sx, sy, D);
    canvas.seg_v(sx, sy, lane_y);
    canvas.seg_h(lane_y, sx, tx);
    canvas.seg_v(tx, lane_y, ty + 1);

    if edge.head_to == Head::None {
        canvas.add_bits(tx, ty + 1, D);
    } else {
        canvas.set(tx, ty + 1, head_glyph(edge.head_to, '▲'), Cls::Edge);
    }
    if edge.head_from != Head::None {
        canvas.set(sx, sy, head_glyph(edge.head_from, '▲'), Cls::Edge);
    }

    if let Some(label) = &edge.label {
        place_label(
            canvas,
            label,
            lane_y.saturating_sub(1),
            usize::midpoint(sx, tx),
        );
    }
}

fn place_label(canvas: &mut Canvas, label: &str, row: usize, start_x: usize) {
    if row >= canvas.h {
        return;
    }
    let text = fit_label(label, MAX_LABEL);
    let mut x = start_x;
    for c in text.chars() {
        let cw = char_width(c).max(1);
        if x + cw > canvas.w {
            break;
        }
        let blocked = (0..cw).any(|k| {
            let i = canvas.idx(x + k, row);
            canvas.ch.get(i).is_some_and(|&c| c != ' ')
                || canvas.mask.get(i).is_some_and(|&m| m != 0)
                || canvas.occupied.get(i) == Some(&true)
        });
        if blocked {
            break;
        }
        canvas.set(x, row, c, Cls::EdgeLabel);
        for k in 1..cw {
            canvas.set(x + k, row, CONT, Cls::EdgeLabel);
        }
        x += cw;
    }
}

pub(super) fn compute_ranks(graph: &Graph) -> Vec<usize> {
    let n = graph.nodes.len();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for e in &graph.edges {
        if e.from != e.to {
            if let Some(ch) = children.get_mut(e.from) {
                ch.push(e.to);
            }
            if let Some(d) = indeg.get_mut(e.to) {
                *d += 1;
            }
        }
    }

    let mut color = vec![0u8; n];
    let mut dag: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut order: Vec<usize> = Vec::with_capacity(n);

    let roots: Vec<usize> = (0..n).filter(|&i| indeg.get(i) == Some(&0)).collect();
    for start in roots.iter().copied().chain(0..n) {
        if color.get(start) == Some(&0) {
            dfs_dag(start, &children, &mut color, &mut dag, &mut order);
        }
    }

    let mut rank = vec![0usize; n];
    for &u in order.iter().rev() {
        let Some(vs) = dag.get(u) else {
            continue;
        };
        for &v in vs {
            let Some(&ru) = rank.get(u) else {
                continue;
            };
            if let Some(rv) = rank.get_mut(v) {
                *rv = (*rv).max(ru + 1);
            }
        }
    }
    rank
}

fn dfs_dag(
    start: usize,
    children: &[Vec<usize>],
    color: &mut [u8],
    dag: &mut [Vec<usize>],
    order: &mut Vec<usize>,
) {
    let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
    if let Some(c) = color.get_mut(start) {
        *c = 1;
    }
    while let Some(frame) = stack.last_mut() {
        let u = frame.0;
        let kids = children.get(u).map_or(&[][..], Vec::as_slice);
        if frame.1 < kids.len() {
            let Some(&v) = kids.get(frame.1) else {
                break;
            };
            frame.1 += 1;
            if color.get(v) == Some(&1) {
                continue;
            }
            if let Some(d) = dag.get_mut(u) {
                d.push(v);
            }
            if color.get(v) == Some(&0) {
                if let Some(c) = color.get_mut(v) {
                    *c = 1;
                }
                stack.push((v, 0));
            }
        } else {
            if let Some(c) = color.get_mut(u) {
                *c = 2;
            }
            order.push(u);
            stack.pop();
        }
    }
}

pub(super) fn render_class(
    graph: &Graph,
    infos: &[ClassInfo],
    styles: &MermaidStyles,
    max_width: Option<usize>,
) -> Result<MermaidArt, Oversize> {
    let extras: Vec<NodeExtra> = graph
        .nodes
        .iter()
        .zip(infos)
        .map(|(node, info)| {
            let mut title = Vec::new();
            if let Some(a) = &info.annotation {
                title.push(format!("«{a}»"));
            }
            title.push(display_generics(&node.label));
            NodeExtra::Compartments(vec![title, info.attrs.clone(), info.methods.clone()])
        })
        .collect();
    let mut canvas = layout_canvas(graph, &extras, max_width, &mut 0)?;
    match graph.dir {
        Dir::Up => canvas.flip_vertical(),
        Dir::Left => canvas.flip_horizontal(),
        Dir::Down | Dir::Right => {}
    }
    let styled_lines = canvas.to_lines(styles);
    Ok(MermaidArt { styled_lines })
}
