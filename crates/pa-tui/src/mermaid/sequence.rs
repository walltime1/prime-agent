use super::canvas::{Canvas, Cls, D, L, R, U};
use super::layout::{draw_box, fit_label, Placed};
use super::parse::{
    clean_label, decode_html_entities, non_empty, parse_statements, StatementSplit,
};
use super::{
    char_width, MermaidArt, MermaidStyles, Oversize, Shape, CONT, MAX_CANVAS_CELLS, MAX_EDGES,
    MAX_NODES, PAD, WRAP_WIDTH,
};
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SeqHead {
    Arrow,
    Cross,
}

pub(super) enum NoteAnchor {
    Over(usize, usize),
    Left(usize),
    Right(usize),
}

pub(super) enum SeqItem {
    Message {
        from: usize,
        to: usize,
        text: Option<String>,
        dashed: bool,
        head: SeqHead,
    },
    Note {
        anchor: NoteAnchor,
        text: String,
    },
    Divider {
        text: String,
    },
}

pub(super) struct Sequence {
    labels: Vec<String>,
    index: HashMap<String, usize>,
    pub(super) items: Vec<SeqItem>,
}

impl Sequence {
    fn participant(&mut self, id: &str, label: Option<&str>) -> Option<usize> {
        if let Some(&i) = self.index.get(id) {
            if let Some(label) = label {
                if let Some(slot) = self.labels.get_mut(i) {
                    *slot = label.to_string();
                }
            }
            return Some(i);
        }
        if self.labels.len() >= MAX_NODES {
            return None;
        }
        self.index.insert(id.to_string(), self.labels.len());
        self.labels.push(label.unwrap_or(id).to_string());
        Some(self.labels.len() - 1)
    }
}

pub(super) fn parse_sequence(src: &str) -> Option<Sequence> {
    let statements = parse_statements(src, StatementSplit::BeforeColon);
    let header = statements.first()?;
    if !header
        .split_whitespace()
        .next()?
        .eq_ignore_ascii_case("sequencediagram")
    {
        return None;
    }

    let mut seq = Sequence {
        labels: Vec::new(),
        index: HashMap::new(),
        items: Vec::new(),
    };
    let mut autonumber = false;
    let mut msg_count = 0usize;
    let mut blocks: Vec<bool> = Vec::new();

    for st in statements.iter().skip(1) {
        let first = st.split_whitespace().next().unwrap_or("");
        match first.to_ascii_lowercase().as_str() {
            "participant" | "actor" => {
                let Some(rest) = st.get(first.len()..) else {
                    continue;
                };
                let rest = rest.trim();
                if rest.is_empty() {
                    return None;
                }
                let (id, label) = match rest.split_once(" as ") {
                    Some((id, label)) => (id.trim(), Some(clean_label(label))),
                    None => (rest, None),
                };
                seq.participant(id, label.as_deref())?;
            }
            "autonumber" => autonumber = true,
            "activate" | "deactivate" | "create" | "destroy" | "title" | "acctitle"
            | "accdescr" | "links" | "link" | "properties" => {}
            "note" => {
                let Some(rest) = st.get(first.len()..) else {
                    continue;
                };
                let rest = rest.trim();
                let (text_part, anchor) = parse_note_anchor(rest, &mut seq)?;
                if seq.items.len() >= MAX_EDGES {
                    return None;
                }
                seq.items.push(SeqItem::Note {
                    anchor,
                    text: text_part,
                });
            }
            "loop" | "alt" | "opt" | "par" | "critical" | "break" | "else" | "and" | "option" => {
                if matches!(
                    first.to_ascii_lowercase().as_str(),
                    "else" | "and" | "option"
                ) {
                    if blocks.last() != Some(&true) {
                        continue;
                    }
                } else {
                    blocks.push(true);
                }
                if seq.items.len() >= MAX_EDGES {
                    return None;
                }
                seq.items.push(SeqItem::Divider {
                    text: decode_html_entities(st),
                });
            }
            "rect" | "box" => blocks.push(false),
            "end" => {
                if blocks.pop() == Some(true) {
                    if seq.items.len() >= MAX_EDGES {
                        return None;
                    }
                    seq.items.push(SeqItem::Divider {
                        text: "end".to_string(),
                    });
                }
            }
            _ => {
                let (from, to, mut text, dashed, head) = parse_seq_message(st, &mut seq)?;
                if autonumber {
                    msg_count += 1;
                    text = Some(match text {
                        Some(t) => format!("{msg_count}. {t}"),
                        None => format!("{msg_count}."),
                    });
                }
                if seq.items.len() >= MAX_EDGES {
                    return None;
                }
                seq.items.push(SeqItem::Message {
                    from,
                    to,
                    text,
                    dashed,
                    head,
                });
            }
        }
    }

    if seq.labels.is_empty() {
        return None;
    }
    Some(seq)
}

fn parse_note_anchor(rest: &str, seq: &mut Sequence) -> Option<(String, NoteAnchor)> {
    let lower = rest.to_ascii_lowercase();
    let suffix = |r: &str| rest.len().checked_sub(r.len()).and_then(|s| rest.get(s..));
    let (ids_and_text, kind) = if let Some(r) = lower.strip_prefix("over ") {
        (suffix(r)?, 0u8)
    } else if let Some(r) = lower.strip_prefix("left of ") {
        (suffix(r)?, 1)
    } else {
        let r = lower.strip_prefix("right of ")?;
        (suffix(r)?, 2)
    };
    let (ids, text) = ids_and_text.split_once(':')?;
    let text = decode_html_entities(text.trim());
    let mut parts = ids.split(',').map(str::trim).filter(|s| !s.is_empty());
    let a = seq.participant(parts.next()?, None)?;
    let anchor = match kind {
        0 => {
            let b = match parts.next() {
                Some(id) => seq.participant(id, None)?,
                None => a,
            };
            NoteAnchor::Over(a.min(b), a.max(b))
        }
        1 => NoteAnchor::Left(a),
        _ => NoteAnchor::Right(a),
    };
    Some((text, anchor))
}

fn parse_seq_message(
    st: &str,
    seq: &mut Sequence,
) -> Option<(usize, usize, Option<String>, bool, SeqHead)> {
    let mut found: Option<(usize, &str, bool, SeqHead)> = None;
    for (pos, _) in st.char_indices() {
        for &(op, dashed, head) in SEQ_OPS {
            if st.get(pos..).is_some_and(|s| s.starts_with(op)) {
                found = Some((pos, op, dashed, head));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    let (pos, op, dashed, head) = found?;
    let from_id = st.get(..pos)?.trim();
    if from_id.is_empty() {
        return None;
    }
    let rest = st
        .get(pos + op.len()..)?
        .trim_start()
        .trim_start_matches(['+', '-']);
    let (to_id, text) = match rest.split_once(':') {
        Some((to, text)) => (to.trim(), non_empty(decode_html_entities(text.trim()))),
        None => (rest.trim(), None),
    };
    if to_id.is_empty() {
        return None;
    }
    let from = seq.participant(from_id, None)?;
    let to = seq.participant(to_id, None)?;
    Some((from, to, text, dashed, head))
}

fn note_geometry(xs: &[usize], anchor: &NoteAnchor, text_w: usize) -> Option<(usize, usize)> {
    match *anchor {
        NoteAnchor::Over(l, r) => {
            let &xl = xs.get(l)?;
            let &xr = xs.get(r)?;
            let center = usize::midpoint(xl, xr);
            let w = (xr - xl + 5).max(text_w + 2 * PAD + 2);
            Some((center.saturating_sub(w / 2), w))
        }
        NoteAnchor::Left(i) => {
            let w = text_w + 2 * PAD + 2;
            Some((xs.get(i)?.saturating_sub(2 + w - 1), w))
        }
        NoteAnchor::Right(i) => Some((*xs.get(i)? + 2, text_w + 2 * PAD + 2)),
    }
}

pub(super) fn layout_sequence(
    seq: &Sequence,
    styles: &MermaidStyles,
    max_width: Option<usize>,
) -> Result<MermaidArt, Oversize> {
    let count = seq.labels.len();
    let labels: Vec<String> = seq
        .labels
        .iter()
        .map(|lbl| fit_label(lbl, WRAP_WIDTH))
        .collect();
    let box_widths: Vec<usize> = labels
        .iter()
        .map(|lbl| lbl.width().max(1) + 2 * PAD + 2)
        .collect();
    let box_h = 3usize;

    let item_text_width = |text: &Option<String>| text.as_deref().map_or(0, UnicodeWidthStr::width);

    let mut gaps: Vec<usize> = (0..count.saturating_sub(1))
        .filter_map(|i| {
            Some(
                SEQ_GAP
                    .max(box_widths.get(i)?.div_ceil(2) + box_widths.get(i + 1)?.div_ceil(2) + 1),
            )
        })
        .collect();

    let mut reqs: Vec<(usize, usize, usize)> = Vec::new();
    for item in &seq.items {
        match item {
            SeqItem::Message { from, to, text, .. } => {
                let tw = item_text_width(text);
                if from != to {
                    let (lbl, right) = (*from.min(to), *from.max(to));
                    reqs.push((lbl, right, (tw + 2).max(4)));
                } else if *from + 1 < count {
                    reqs.push((*from, *from + 1, 5 + tw + 2));
                }
            }
            SeqItem::Note { anchor, text } => {
                let tw = text.width();
                match *anchor {
                    NoteAnchor::Over(lbl, right) if lbl < right => {
                        reqs.push((lbl, right, tw.saturating_sub(1)));
                    }
                    NoteAnchor::Over(i, _) => {
                        let half = (tw + 4).div_ceil(2) + 2;
                        if i > 0 {
                            reqs.push((i - 1, i, half));
                        }
                        if i + 1 < count {
                            reqs.push((i, i + 1, half));
                        }
                    }
                    NoteAnchor::Left(i) if i > 0 => reqs.push((i - 1, i, tw + 7)),
                    NoteAnchor::Right(i) if i + 1 < count => reqs.push((i, i + 1, tw + 7)),
                    NoteAnchor::Left(_) | NoteAnchor::Right(_) => {}
                }
            }
            SeqItem::Divider { .. } => {}
        }
    }
    reqs.sort_by_key(|&(lbl, right, _)| right - lbl);
    for (lbl, right, need) in reqs {
        let Some(slice) = gaps.get(lbl..right) else {
            continue;
        };
        let cur: usize = slice.iter().sum();
        if cur < need {
            if let Some(g) = right.checked_sub(1).and_then(|j| gaps.get_mut(j)) {
                *g += need - cur;
            }
        }
    }

    let mut xs = vec![0usize; count];
    if let (Some(x0), Some(&w0)) = (xs.first_mut(), box_widths.first()) {
        *x0 = w0 / 2;
    }
    for i in 1..count {
        let Some(prev) = i.checked_sub(1) else {
            continue;
        };
        let Some(&xp) = xs.get(prev) else {
            continue;
        };
        let Some(&g) = gaps.get(prev) else {
            continue;
        };
        if let Some(slot) = xs.get_mut(i) {
            *slot = xp + g;
        }
    }

    let mut canvas_w = xs
        .last()
        .zip(box_widths.last())
        .map_or(1, |(&box_x, &box_w_d)| box_x + box_w_d.div_ceil(2) + 1);
    for item in &seq.items {
        match item {
            SeqItem::Message { from, to, text, .. } if from == to => {
                if let Some(&box_x) = xs.get(*from) {
                    canvas_w = canvas_w.max(box_x + 5 + item_text_width(text) + 1);
                }
            }
            SeqItem::Note { anchor, text } => {
                if let Some((box_x, box_w_d)) = note_geometry(&xs, anchor, text.width()) {
                    canvas_w = canvas_w.max(box_x + box_w_d + 1);
                }
            }
            SeqItem::Divider { text } => {
                canvas_w = canvas_w.max(text.width() + 4);
            }
            SeqItem::Message { .. } => {}
        }
    }

    let mut rows: Vec<usize> = Vec::with_capacity(seq.items.len());
    let mut row_y = box_h + 1;
    for item in &seq.items {
        rows.push(row_y);
        row_y += match item {
            SeqItem::Message { from, to, text, .. } => {
                if from == to {
                    4
                } else if text.is_some() {
                    3
                } else {
                    2
                }
            }
            SeqItem::Note { .. } => 4,
            SeqItem::Divider { .. } => 2,
        };
    }
    let bottom_top = row_y;
    let canvas_h = bottom_top + box_h;

    if let Some(mw) = max_width {
        if canvas_w > mw {
            return Err(Oversize::Width);
        }
    }
    if canvas_w.saturating_mul(canvas_h) > MAX_CANVAS_CELLS {
        return Err(Oversize::Cells);
    }

    let mut canvas = Canvas::new(canvas_w, canvas_h);
    for i in 0..count {
        let Some(&xi) = xs.get(i) else {
            continue;
        };
        let Some(&wi) = box_widths.get(i) else {
            continue;
        };
        let Some(label) = labels.get(i) else {
            continue;
        };
        for by in [0, bottom_top] {
            let p = Placed {
                x: xi.saturating_sub(wi / 2),
                y: by,
                w: wi,
                h: box_h,
                cx: xi,
                cy: by + 1,
                rank: 0,
            };
            draw_box(&mut canvas, &p, std::slice::from_ref(label), Shape::Rect);
        }
    }
    for (item, &right) in seq.items.iter().zip(&rows) {
        if let SeqItem::Note { anchor, text } = item {
            let Some((box_x, box_w_d)) = note_geometry(&xs, anchor, text.width()) else {
                continue;
            };
            let p = Placed {
                x: box_x,
                y: right,
                w: box_w_d,
                h: 3,
                cx: box_x + box_w_d / 2,
                cy: right + 1,
                rank: 0,
            };
            draw_box(&mut canvas, &p, std::slice::from_ref(text), Shape::Rect);
        }
    }
    for &box_x in &xs {
        canvas.junction(box_x, box_h - 1, D);
        canvas.seg_v(box_x, box_h, bottom_top - 1);
        canvas.junction(box_x, bottom_top, U);
    }

    for (item, &right) in seq.items.iter().zip(&rows) {
        match item {
            SeqItem::Message {
                from,
                to,
                text,
                dashed,
                head,
            } => {
                let line_ch = if *dashed { '╌' } else { '─' };
                if from == to {
                    let Some(&box_x) = xs.get(*from) else {
                        continue;
                    };
                    canvas.junction(box_x, right, R);
                    canvas.set(box_x + 1, right, line_ch, Cls::Edge);
                    canvas.set(box_x + 2, right, line_ch, Cls::Edge);
                    canvas.set(box_x + 3, right, '╮', Cls::Edge);
                    canvas.set(box_x + 3, right + 1, '│', Cls::Edge);
                    canvas.set(
                        box_x + 1,
                        right + 2,
                        if *head == SeqHead::Cross { '×' } else { '◄' },
                        Cls::Edge,
                    );
                    canvas.set(box_x + 2, right + 2, line_ch, Cls::Edge);
                    canvas.set(box_x + 3, right + 2, '╯', Cls::Edge);
                    if let Some(t) = text {
                        draw_seq_text(&mut canvas, t, box_x + 5, right + 1, Cls::Text);
                    }
                } else {
                    let (Some(&x0), Some(&x1)) = (xs.get(*from), xs.get(*to)) else {
                        continue;
                    };
                    let rightward = x1 > x0;
                    let arrow_row = if text.is_some() { right + 1 } else { right };
                    let (lo, hi) = (x0.min(x1), x0.max(x1));
                    canvas.junction(x0, arrow_row, if rightward { R } else { L });
                    for box_x in (lo + 1)..hi {
                        canvas.set(box_x, arrow_row, line_ch, Cls::Edge);
                    }
                    let head_ch = match (head, rightward) {
                        (SeqHead::Cross, _) => '×',
                        (SeqHead::Arrow, true) => '▶',
                        (SeqHead::Arrow, false) => '◄',
                    };
                    let head_x = if rightward { x1 - 1 } else { x1 + 1 };
                    canvas.set(head_x, arrow_row, head_ch, Cls::Edge);
                    if let Some(t) = text {
                        let span = hi - lo - 1;
                        let t = fit_label(t, span.max(1));
                        let tx = lo + 1 + span.saturating_sub(t.width()) / 2;
                        draw_seq_text(&mut canvas, &t, tx, right, Cls::Text);
                    }
                }
            }
            SeqItem::Note { .. } => {}
            SeqItem::Divider { text } => {
                for box_x in 0..canvas_w {
                    canvas.set(box_x, right, '─', Cls::Edge);
                }
                let t = fit_label(text, canvas_w.saturating_sub(4));
                draw_seq_text(&mut canvas, &format!(" {t} "), 2, right, Cls::EdgeLabel);
            }
        }
    }

    canvas.finalize_mask();
    let styled_lines = canvas.to_lines(styles);
    Ok(MermaidArt { styled_lines })
}

pub(super) fn draw_seq_text(canvas: &mut Canvas, text: &str, x: usize, y: usize, cls: Cls) {
    let mut cur = x;
    for c in text.chars() {
        let cw = char_width(c).max(1);
        for k in 0..cw {
            if cur + k < canvas.w && y < canvas.h {
                let i = canvas.idx(cur + k, y);
                if let Some(mask) = canvas.mask.get_mut(i) {
                    *mask = 0;
                }
            }
            canvas.set(cur + k, y, if k == 0 { c } else { CONT }, cls);
        }
        cur += cw;
    }
}

const SEQ_GAP: usize = 5;

const SEQ_OPS: &[(&str, bool, SeqHead)] = &[
    ("-->>", true, SeqHead::Arrow),
    ("->>", false, SeqHead::Arrow),
    ("--x", true, SeqHead::Cross),
    ("-x", false, SeqHead::Cross),
    ("--)", true, SeqHead::Arrow),
    ("-)", false, SeqHead::Arrow),
    ("-->", true, SeqHead::Arrow),
    ("->", false, SeqHead::Arrow),
];
