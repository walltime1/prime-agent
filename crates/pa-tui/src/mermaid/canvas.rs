use super::layout::{fit_label, head_glyph, Placed};
use super::sequence::draw_seq_text;
use super::{Graph, Head, MermaidStyles, CONT, MAX_LABEL};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

pub(super) const U: u8 = 1;
pub(super) const D: u8 = 2;
pub(super) const L: u8 = 4;
pub(super) const R: u8 = 8;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Cls {
    Empty,
    Border,
    Text,
    Edge,
    EdgeLabel,
}

pub(super) const STY_DOT: u8 = 1;
pub(super) const STY_THICK: u8 = 2;
pub(super) const STY_SOLID: u8 = 4;

pub(super) struct Canvas {
    pub(super) w: usize,
    pub(super) h: usize,
    pub(super) ch: Vec<char>,
    cls: Vec<Cls>,
    pub(super) mask: Vec<u8>,
    style: Vec<u8>,
    pub(super) occupied: Vec<bool>,
    pub(super) cur_style: u8,
}

impl Canvas {
    pub(super) fn new(w: usize, h: usize) -> Self {
        let n = w * h;
        Self {
            w,
            h,
            ch: vec![' '; n],
            cls: vec![Cls::Empty; n],
            mask: vec![0; n],
            style: vec![0; n],
            occupied: vec![false; n],
            cur_style: STY_SOLID,
        }
    }

    pub(super) fn idx(&self, x: usize, y: usize) -> usize {
        y * self.w + x
    }

    pub(super) fn set(&mut self, x: usize, y: usize, c: char, cls: Cls) {
        if x >= self.w || y >= self.h {
            return;
        }
        let i = self.idx(x, y);
        if let Some(ch) = self.ch.get_mut(i) {
            *ch = c;
        }
        if let Some(cl) = self.cls.get_mut(i) {
            *cl = cls;
        }
    }

    pub(super) fn add_bits(&mut self, x: usize, y: usize, bits: u8) {
        if x >= self.w || y >= self.h {
            return;
        }
        let i = self.idx(x, y);
        if self.occupied.get(i) == Some(&true) {
            return;
        }
        if let Some(mask) = self.mask.get_mut(i) {
            *mask |= bits;
        }
        if let Some(style) = self.style.get_mut(i) {
            *style |= self.cur_style;
        }
        if let Some(cls) = self.cls.get_mut(i) {
            if *cls != Cls::Border {
                *cls = Cls::Edge;
            }
        }
    }

    pub(super) fn blit(&mut self, sub: &Canvas, ox: usize, oy: usize) {
        for sy in 0..sub.h {
            for sx in 0..sub.w {
                let (x, y) = (ox + sx, oy + sy);
                if x >= self.w || y >= self.h {
                    continue;
                }
                let si = sub.idx(sx, sy);
                let di = self.idx(x, y);
                let Some(&ch) = sub.ch.get(si) else {
                    continue;
                };
                let Some(&cls) = sub.cls.get(si) else {
                    continue;
                };
                let Some(&style) = sub.style.get(si) else {
                    continue;
                };
                if let Some(dch) = self.ch.get_mut(di) {
                    *dch = ch;
                }
                if let Some(dcl) = self.cls.get_mut(di) {
                    *dcl = cls;
                }
                if let Some(dst) = self.style.get_mut(di) {
                    *dst = style;
                }
                if let Some(occ) = self.occupied.get_mut(di) {
                    *occ = true;
                }
            }
        }
    }

    pub(super) fn junction(&mut self, x: usize, y: usize, bits: u8) {
        if x >= self.w || y >= self.h {
            return;
        }
        let i = self.idx(x, y);
        if let Some(mask) = self.mask.get_mut(i) {
            *mask |= bits;
        }
        if let Some(cls) = self.cls.get_mut(i) {
            if *cls != Cls::Border {
                *cls = Cls::Edge;
            }
        }
    }

    pub(super) fn seg_v(&mut self, x: usize, y0: usize, y1: usize) {
        let (a, b) = (y0.min(y1), y0.max(y1));
        for y in a..=b {
            let mut bits = 0;
            if y > a {
                bits |= U;
            }
            if y < b {
                bits |= D;
            }
            self.add_bits(x, y, bits);
        }
    }

    pub(super) fn seg_h(&mut self, y: usize, x0: usize, x1: usize) {
        let (a, b) = (x0.min(x1), x0.max(x1));
        for x in a..=b {
            let mut bits = 0;
            if x > a {
                bits |= L;
            }
            if x < b {
                bits |= R;
            }
            self.add_bits(x, y, bits);
        }
    }

    pub(super) fn finalize_mask(&mut self) {
        for i in 0..self.ch.len() {
            let Some(&mask) = self.mask.get(i) else {
                continue;
            };
            if mask != 0 && self.ch.get(i) == Some(&' ') {
                let c = mask_char(mask);
                let drawn = match self.style.get(i).copied() {
                    Some(STY_DOT) => dotted_char(c),
                    Some(STY_THICK) => thick_char(c),
                    _ => c,
                };
                if let Some(ch) = self.ch.get_mut(i) {
                    *ch = drawn;
                }
            }
        }
    }

    /// Mirror top-to-bottom for `BT` (rows reorder; within-row text is unaffected, so labels stay readable).
    /// Box-drawing glyphs flip too.
    pub(super) fn flip_vertical(&mut self) {
        for y in 0..self.h / 2 {
            let y2 = self.h - 1 - y;
            for x in 0..self.w {
                let (i, j) = (self.idx(x, y), self.idx(x, y2));
                self.ch.swap(i, j);
                self.cls.swap(i, j);
            }
        }
        for c in &mut self.ch {
            *c = flip_glyph_v(*c);
        }
    }

    /// Mirror left-to-right for `RL`.
    /// Mirroring reverses each row, so after flipping glyphs we reverse each text/label run back to reading order.
    pub(super) fn flip_horizontal(&mut self) {
        for y in 0..self.h {
            for x in 0..self.w / 2 {
                let x2 = self.w - 1 - x;
                let (i, j) = (self.idx(x, y), self.idx(x2, y));
                self.ch.swap(i, j);
                self.cls.swap(i, j);
            }
        }
        for c in &mut self.ch {
            *c = flip_glyph_h(*c);
        }
        for y in 0..self.h {
            let mut x = 0;
            while x < self.w {
                let Some(&cls) = self.cls.get(self.idx(x, y)) else {
                    break;
                };
                if cls == Cls::Text || cls == Cls::EdgeLabel {
                    let start = self.idx(x, y);
                    while x < self.w && self.cls.get(self.idx(x, y)) == Some(&cls) {
                        x += 1;
                    }
                    let end = self.idx(x, y);
                    if let Some(run) = self.ch.get_mut(start..end) {
                        run.reverse();
                    }
                } else {
                    x += 1;
                }
            }
        }
    }

    pub(super) fn to_lines(&self, styles: &MermaidStyles) -> Vec<Line<'static>> {
        let mut styled_lines = Vec::with_capacity(self.h);
        for y in 0..self.h {
            let mut last = self.w;
            for x in (0..self.w).rev() {
                let Some(&c) = self.ch.get(self.idx(x, y)) else {
                    continue;
                };
                if c != ' ' && c != CONT {
                    last = x + 1;
                    break;
                }
            }
            let mut spans: Vec<Span> = Vec::new();
            let mut run = String::new();
            let mut run_cls = Cls::Empty;
            for x in 0..last {
                let i = self.idx(x, y);
                let Some(&c) = self.ch.get(i) else {
                    continue;
                };
                if c == CONT {
                    continue;
                }
                let Some(&cls) = self.cls.get(i) else {
                    continue;
                };
                if cls != run_cls && !run.is_empty() {
                    spans.push(Span::styled(
                        std::mem::take(&mut run),
                        style_for(run_cls, styles),
                    ));
                }
                run_cls = cls;
                run.push(c);
            }
            if !run.is_empty() {
                spans.push(Span::styled(run, style_for(run_cls, styles)));
            }
            styled_lines.push(Line::from(spans));
        }
        styled_lines
    }
}

fn style_for(cls: Cls, styles: &MermaidStyles) -> Style {
    match cls {
        Cls::Empty => Style::default(),
        Cls::Border => styles.border,
        Cls::Text => styles.node_text,
        Cls::Edge => styles.edge,
        Cls::EdgeLabel => styles.edge_label,
    }
}

fn mask_char(mask: u8) -> char {
    match mask {
        0 => ' ',
        m if m == U || m == D || m == U | D => '│',
        m if m == L || m == R || m == L | R => '─',
        m if m == D | R => '┌',
        m if m == D | L => '┐',
        m if m == U | R => '└',
        m if m == U | L => '┘',
        m if m == U | D | R => '├',
        m if m == U | D | L => '┤',
        m if m == D | L | R => '┬',
        m if m == U | L | R => '┴',
        _ => '┼',
    }
}

fn dotted_char(c: char) -> char {
    match c {
        '─' => '╌',
        '│' => '╎',
        other => other,
    }
}

fn thick_char(c: char) -> char {
    match c {
        '─' => '━',
        '│' => '┃',
        '┌' => '┏',
        '┐' => '┓',
        '└' => '┗',
        '┘' => '┛',
        '├' => '┣',
        '┤' => '┫',
        '┬' => '┳',
        '┴' => '┻',
        '┼' => '╋',
        other => other,
    }
}

fn flip_glyph_v(c: char) -> char {
    match c {
        '┌' => '└',
        '└' => '┌',
        '┐' => '┘',
        '┘' => '┐',
        '┏' => '┗',
        '┗' => '┏',
        '┓' => '┛',
        '┛' => '┓',
        '╭' => '╰',
        '╰' => '╭',
        '╮' => '╯',
        '╯' => '╮',
        '┬' => '┴',
        '┴' => '┬',
        '┳' => '┻',
        '┻' => '┳',
        '▼' => '▲',
        '▲' => '▼',
        '▽' => '△',
        '△' => '▽',
        other => other,
    }
}

fn flip_glyph_h(c: char) -> char {
    match c {
        '┌' => '┐',
        '┐' => '┌',
        '└' => '┘',
        '┘' => '└',
        '┏' => '┓',
        '┓' => '┏',
        '┗' => '┛',
        '┛' => '┗',
        '╭' => '╮',
        '╮' => '╭',
        '╰' => '╯',
        '╯' => '╰',
        '├' => '┤',
        '┤' => '├',
        '┣' => '┫',
        '┫' => '┣',
        '▶' => '◄',
        '◄' => '▶',
        '▷' => '◁',
        '◁' => '▷',
        other => other,
    }
}

/// Top-down edges that skip a rank or point back, drawn as a matched pair of short tags beside
/// their two boxes instead of a long run to a lane at the canvas edge, which would pass other
/// boxes and read as edges that do not exist.
pub(super) struct ConnectorTags {
    /// Per node: its outgoing tagged edges, drawn right of the box (`├(a)`).
    outgoing: Vec<Vec<String>>,
    /// Per node: its incoming tagged edges with their labels and heads, drawn left of the box (`(a: retry)▶`).
    incoming: Vec<Vec<(String, Head)>>,
}

impl ConnectorTags {
    /// Names continue from `next_tag`, which the whole diagram shares, so tags in nested
    /// subgraph / composite-state scopes never reuse a letter.
    pub(super) fn new(graph: &Graph, ranks: &[usize], next_tag: &mut usize) -> Self {
        let n = graph.nodes.len();
        let mut tags = Self {
            outgoing: vec![Vec::new(); n],
            incoming: vec![Vec::new(); n],
        };
        for edge in &graph.edges {
            let adjacent = ranks
                .get(edge.to)
                .zip(ranks.get(edge.from))
                .is_some_and(|(&rt, &rf)| rt == rf + 1);
            if edge.from == edge.to || adjacent {
                continue;
            }
            let name = tag_name(*next_tag);
            *next_tag += 1;
            if let Some(out) = tags.outgoing.get_mut(edge.from) {
                out.push(format!("({name})"));
            }
            if let Some(inc) = tags.incoming.get_mut(edge.to) {
                let text = match &edge.label {
                    Some(label) => format!("({name}: {})", fit_label(label, MAX_LABEL)),
                    None => format!("({name})"),
                };
                inc.push((text, edge.head_to));
            }
        }
        tags
    }

    /// Columns the outgoing tags take right of `node`'s box.
    pub(super) fn right_width(&self, node: usize, box_h: usize) -> usize {
        let interior = box_h.saturating_sub(2);
        self.outgoing.get(node).map_or(0, |tags| {
            if tags.is_empty() {
                0
            } else if tags.len() <= interior {
                tags.iter().map(|tag| tag.width()).max().unwrap_or(0)
            } else {
                tags.iter().map(|tag| tag.width()).sum::<usize>() + tags.len().saturating_sub(1)
            }
        })
    }

    /// Columns the incoming tags and their arrow head take left of `node`'s box.
    pub(super) fn left_width(&self, node: usize, box_h: usize) -> usize {
        let interior = box_h.saturating_sub(2);
        self.incoming.get(node).map_or(0, |tags| {
            if tags.is_empty() {
                0
            } else if tags.len() <= interior {
                tags.iter().map(|(tag, _)| tag.width()).max().unwrap_or(0) + 1
            } else {
                tags.iter().map(|(tag, _)| tag.width()).sum::<usize>()
                    + tags.len().saturating_sub(1)
                    + 1
            }
        })
    }

    pub(super) fn draw_on(&self, canvas: &mut Canvas, placed: &[Placed]) {
        for (idx, p) in placed.iter().enumerate() {
            let interior = p.h.saturating_sub(2);
            if let Some(out) = self.outgoing.get(idx).filter(|t| !t.is_empty()) {
                if out.len() <= interior {
                    let start_y = p.y + 1 + (interior - out.len()) / 2;
                    for (k, tag) in out.iter().enumerate() {
                        let y = start_y + k;
                        canvas.junction(p.x + p.w - 1, y, R);
                        draw_seq_text(canvas, tag, p.x + p.w, y, Cls::EdgeLabel);
                    }
                } else {
                    canvas.junction(p.x + p.w - 1, p.cy, R);
                    draw_seq_text(canvas, &out.join(" "), p.x + p.w, p.cy, Cls::EdgeLabel);
                }
            }
            if let Some(inc) = self.incoming.get(idx).filter(|t| !t.is_empty()) {
                let arrow_x = p.x.saturating_sub(1);
                if inc.len() <= interior {
                    let start_y = p.y + 1 + (interior - inc.len()) / 2;
                    for (k, (tag, head)) in inc.iter().enumerate() {
                        let y = start_y + k;
                        canvas.set(arrow_x, y, head_glyph(*head, '▶'), Cls::Edge);
                        draw_seq_text(
                            canvas,
                            tag,
                            arrow_x.saturating_sub(tag.width()),
                            y,
                            Cls::EdgeLabel,
                        );
                    }
                } else {
                    let text = inc
                        .iter()
                        .map(|(tag, _)| tag.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let head = inc.first().map_or(Head::Arrow, |(_, h)| *h);
                    canvas.set(arrow_x, p.cy, head_glyph(head, '▶'), Cls::Edge);
                    draw_seq_text(
                        canvas,
                        &text,
                        arrow_x.saturating_sub(text.width()),
                        p.cy,
                        Cls::EdgeLabel,
                    );
                }
            }
        }
    }
}

/// Tag names in reading order: `a`..`z`, then `aa`, `ab`, ...
fn tag_name(index: usize) -> String {
    let letter = |i: usize| char::from(b'a' + u8::try_from(i % 26).unwrap_or(0));
    if index < 26 {
        letter(index).to_string()
    } else {
        format!("{}{}", letter(index / 26 - 1), letter(index))
    }
}
