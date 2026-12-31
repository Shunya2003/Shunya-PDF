use super::{Page, Run};
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Clone, Debug)]
struct Cell {
    x: f32,
    end: f32,
    em: f32,
    text: String,
}
#[derive(Debug)]
struct Table {
    start: usize,
    end: usize,
    rows: Vec<Vec<String>>,
    spans: Vec<[usize; 4]>,
}

fn close(a: &Cell, b: &Cell) -> bool {
    let tol = a.em.max(b.em) * 0.8;
    (a.x - b.x).abs() <= tol || (a.end - b.end).abs() <= tol
}
fn json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < '\u{20}' => {
                write!(out, "\\u{:04x}", c as u32).unwrap();
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
fn float(out: &mut String, n: f32) {
    if n.is_finite() {
        write!(out, "{n}").unwrap();
    } else {
        out.push_str("null");
    }
}
fn md_text(out: &mut String, s: &str) {
    let mut from = 0;
    for (i, b) in s.bytes().enumerate() {
        let replacement = match b {
            b'-' | b'+' | b'.' | b')'
                if i == 0
                    || (matches!(b, b'.' | b')')
                        && s.as_bytes()[..i].iter().all(u8::is_ascii_digit)
                        && s.as_bytes().get(i + 1) == Some(&b' ')) =>
            {
                Some(b as char)
            }
            b'\n' | b'\r' => {
                out.push_str(&s[from..i]);
                out.push(' ');
                from = i + 1;
                None
            }
            b'\\' | b'|' | b'*' | b'_' | b'`' | b'[' | b']' | b'<' | b'>' | b'#' | b'!' | b'~' => {
                Some(b as char)
            }
            _ => None,
        };
        if let Some(c) = replacement {
            out.push_str(&s[from..i]);
            out.push('\\');
            out.push(c);
            from = i + 1;
        }
    }
    out.push_str(&s[from..]);
}
fn cells(row: &[&Run]) -> Vec<Cell> {
    let mut result: Vec<Cell> = Vec::with_capacity(row.len());
    for r in row {
        let text = r.text.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(last) = result.last_mut() {
            let gap = r.x - last.end;
            if gap >= -0.3 * r.em && gap < 1.10 * last.em.max(r.em) {
                last.text.push(' ');
                last.text.push_str(text);
                last.end = last.end.max(r.end);
                continue;
            }
        }
        result.push(Cell {
            x: r.x,
            end: r.end.max(r.x),
            em: r.em,
            text: text.to_owned(),
        });
    }
    result
}
fn match_row(row: &[Cell], anchors: &[Cell]) -> Option<Vec<String>> {
    if row.is_empty() || row.len() > anchors.len() {
        return None;
    }
    let mut values = vec![String::new(); anchors.len()];
    let mut next = 0;
    for c in row {
        let i = (next..anchors.len())
            .filter(|&i| close(c, &anchors[i]))
            .min_by(|&i, &j| {
                (c.x - anchors[i].x)
                    .abs()
                    .min((c.end - anchors[i].end).abs())
                    .total_cmp(
                        &(c.x - anchors[j].x)
                            .abs()
                            .min((c.end - anchors[j].end).abs()),
                    )
            })?;
        values[i] = c.text.clone();
        next = i + 1;
    }
    Some(values)
}
// Full ruled grids can express merged cells. Only allow missing separators when
// they are completely absent, and refuse an incomplete or non-rectangular grid.
fn merged_grids(rows: &[Vec<Cell>], ys: &[f32], rules: &[[f32; 4]]) -> Vec<Table> {
    const T: f32 = 0.75;
    if rules.len() < 6 || rules.len() > 1024 {
        return vec![];
    }
    let h: Vec<_> = rules.iter().filter(|r| r[3] - r[1] < 0.5).collect();
    let v: Vec<_> = rules.iter().filter(|r| r[2] - r[0] < 0.5).collect();
    if h.len() > 256 || v.len() > 256 {
        return vec![];
    }
    fn boundary(lines: &[&[f32; 4]], pos: f32, lo: f32, hi: f32, vertical: bool) -> Option<bool> {
        let mut pieces: Vec<_> = lines
            .iter()
            .filter_map(|r| {
                let (p, a, b) = if vertical {
                    (r[0], r[1], r[3])
                } else {
                    (r[1], r[0], r[2])
                };
                ((p - pos).abs() <= T && b > lo + T && a < hi - T).then_some((a.max(lo), b.min(hi)))
            })
            .collect();
        if pieces.is_empty() {
            return Some(false);
        }
        pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut end = lo;
        for (a, b) in pieces {
            if a > end + T {
                return None;
            }
            end = end.max(b);
        }
        if end >= hi - T {
            Some(true)
        } else {
            None
        }
    }
    fn axes(mut x: Vec<f32>) -> Vec<f32> {
        x.sort_by(f32::total_cmp);
        x.dedup_by(|a, b| (*a - *b).abs() <= T);
        x
    }
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            let j = p[i];
            p[i] = p[j];
            i = j;
        }
        i
    }
    fn join(p: &mut [usize], a: usize, b: usize) {
        let a = root(p, a);
        let b = root(p, b);
        p[a] = b;
    }
    let mut found: Vec<Table> = vec![];
    let mut groups: Vec<(f32, f32)> = vec![];
    for top in &h {
        let (l, r) = (top[0], top[2]);
        if r - l < 12.
            || groups
                .iter()
                .any(|(a, b)| (a - l).abs() <= T && (b - r).abs() <= T)
        {
            continue;
        }
        if groups.len() >= 64 {
            break;
        }
        groups.push((l, r));
        let full: Vec<_> = h
            .iter()
            .filter(|q| (q[0] - l).abs() <= T && (q[2] - r).abs() <= T)
            .map(|q| q[1])
            .collect();
        let full = axes(full);
        if full.len() < 2 {
            continue;
        }
        let (t, b) = (full[0], *full.last().unwrap());
        if b - t < 10. {
            continue;
        }
        if boundary(&v, l, t, b, true) != Some(true) || boundary(&v, r, t, b, true) != Some(true) {
            continue;
        }
        let xx = axes(
            std::iter::once(l)
                .chain(std::iter::once(r))
                .chain(
                    v.iter()
                        .filter(|q| q[0] > l + T && q[0] < r - T && q[1] >= t - T && q[3] <= b + T)
                        .map(|q| q[0]),
                )
                .collect(),
        );
        let yy = axes(
            std::iter::once(t)
                .chain(std::iter::once(b))
                .chain(
                    h.iter()
                        .filter(|q| q[1] > t + T && q[1] < b - T && q[0] >= l - T && q[2] <= r + T)
                        .map(|q| q[1]),
                )
                .collect(),
        );
        if xx.len() < 3
            || yy.len() < 3
            || xx.len() > 33
            || yy.len() > 129
            || xx.windows(2).any(|a| a[1] - a[0] < 3.)
            || yy.windows(2).any(|a| a[1] - a[0] < 3.)
        {
            continue;
        }
        let nc = xx.len() - 1;
        let nr = yy.len() - 1;
        let mut parent: Vec<_> = (0..nc * nr).collect();
        let mut valid = true;
        let mut separator = false;
        for i in 0..nr {
            for j in 0..nc - 1 {
                match boundary(&v, xx[j + 1], yy[i], yy[i + 1], true) {
                    Some(false) => join(&mut parent, i * nc + j, i * nc + j + 1),
                    Some(true) => separator = true,
                    None => valid = false,
                }
            }
        }
        for i in 0..nr - 1 {
            for j in 0..nc {
                match boundary(&h, yy[i + 1], xx[j], xx[j + 1], false) {
                    Some(false) => join(&mut parent, i * nc + j, (i + 1) * nc + j),
                    Some(true) => separator = true,
                    None => valid = false,
                }
            }
        }
        if !valid || !separator {
            continue;
        }
        let mut components: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..nc * nr {
            components.entry(root(&mut parent, i)).or_default().push(i);
        }
        let mut bounds = BTreeMap::new();
        let mut spans = Vec::new();
        for (&id, c) in &components {
            let i0 = c.iter().map(|i| i / nc).min().unwrap();
            let i1 = c.iter().map(|i| i / nc).max().unwrap();
            let j0 = c.iter().map(|i| i % nc).min().unwrap();
            let j1 = c.iter().map(|i| i % nc).max().unwrap();
            if (i1 - i0 + 1) * (j1 - j0 + 1) != c.len() {
                valid = false;
                break;
            }
            bounds.insert(id, (i0, i1, j0, j1));
            if c.len() > 1 {
                spans.push([i0, j0, i1 - i0 + 1, j1 - j0 + 1]);
            }
        }
        if !valid || spans.is_empty() {
            continue;
        }
        let selected: Vec<_> = ys
            .iter()
            .enumerate()
            .filter(|(_, y)| **y > t && **y < b)
            .map(|(i, _)| i)
            .collect();
        let (Some(&start), Some(&last)) = (selected.first(), selected.last()) else {
            continue;
        };
        if selected.len() < 2 || found.iter().any(|x| start < x.end && last + 1 > x.start) {
            continue;
        }
        let mut matrix = vec![vec![String::new(); nc]; nr];
        let mut occupied = 0;
        for i in start..=last {
            let iy = yy
                .partition_point(|v| *v <= ys[i])
                .saturating_sub(1)
                .min(nr - 1);
            for c in &rows[i] {
                if c.x < l - T || c.end > r + T {
                    valid = false;
                    break;
                }
                let ix = xx
                    .partition_point(|v| *v <= c.x)
                    .saturating_sub(1)
                    .min(nc - 1);
                let id = root(&mut parent, iy * nc + ix);
                let &(i0, _, j0, j1) = &bounds[&id];
                if c.end > xx[j1 + 1] + T {
                    valid = false;
                    break;
                }
                let value = &mut matrix[i0][j0];
                if value.is_empty() {
                    occupied += 1;
                } else {
                    value.push(' ');
                }
                value.push_str(&c.text);
            }
        }
        if valid && occupied >= 3 {
            spans.sort();
            found.push(Table {
                start,
                end: last + 1,
                rows: matrix,
                spans,
            });
        }
    }
    found.sort_by_key(|t| t.start);
    found
}
fn tables(rows: &[Vec<Cell>], baselines: &[f32], rules: &[[f32; 4]]) -> Vec<Table> {
    if rules.len() < 6 && !rows.iter().any(|r| r.len() > 1) {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut i = 0;
    while i + 2 < rows.len() {
        let anchor = &rows[i];
        if rows[i + 1].len() != anchor.len() || !(2..=32).contains(&anchor.len()) {
            i += 1;
            continue;
        }
        // Avoid treating two long prose columns as a table.
        if anchor
            .iter()
            .all(|c| c.text.split_whitespace().nth(4).is_some())
        {
            i += 1;
            continue;
        }
        let mut matrix: Vec<Vec<String>> = Vec::new();
        let mut j = i;
        let mut full = 0;
        while j < rows.len() {
            if j > i && baselines[j] - baselines[j - 1] > 4.5 * anchor[0].em.max(1.) {
                break;
            }
            if j > i
                && rows[j].len() == anchor.len()
                && rows[j]
                    .iter()
                    .all(|c| c.text.split_whitespace().nth(4).is_some())
            {
                break;
            }
            let Some(row) = match_row(&rows[j], anchor) else {
                break;
            };
            // A single anchored fragment directly below an established data row,
            // followed by a wider gap and a full row, is a wrapped cell.
            // Keep the source rows separately in structured output.
            if rows[j].len() < anchor.len()
                && full >= 2
                && j + 1 < rows.len()
                && baselines[j] - baselines[j - 1] <= 1.4 * anchor[0].em
                && baselines[j + 1] - baselines[j] >= 1.3 * (baselines[j] - baselines[j - 1])
                && rows[j + 1].len() == anchor.len()
                && match_row(&rows[j + 1], anchor).is_some()
            {
                if let Some(previous) = matrix.last_mut() {
                    for (cell, extra) in previous.iter_mut().zip(row) {
                        if !extra.is_empty() {
                            if !cell.is_empty() {
                                cell.push(' ');
                            }
                            cell.push_str(&extra);
                        }
                    }
                }
                j += 1;
                continue;
            }
            if rows[j].len() == anchor.len() {
                full += 1;
            }
            // Only bridge missing cells after two consistent full rows.
            if rows[j].len() < anchor.len() && (full < 2 || rows[j].len() < 2) {
                break;
            }
            matrix.push(row);
            j += 1;
        }
        if full >= 3 {
            found.push(Table {
                start: i,
                end: j,
                rows: matrix,
                spans: vec![],
            });
            i = j;
        } else {
            i += 1;
        }
    }
    // A two-row table is too weak to infer from alignment alone. Accept it
    // only when a complete orthogonal grid independently supports the cells.
    if rules.len() < 6 {
        return found;
    }
    let mut covered = vec![false; rows.len()];
    for t in &found {
        covered[t.start..t.end].fill(true);
    }
    if rules.len() >= 6 {
        for i in 0..rows.len().saturating_sub(1) {
            if covered[i]
                || covered[i + 1]
                || !(2..=16).contains(&rows[i].len())
                || rows[i + 1].len() != rows[i].len()
            {
                continue;
            }
            let Some(second) = match_row(&rows[i + 1], &rows[i]) else {
                continue;
            };
            let a = &rows[i];
            let b = &rows[i + 1];
            let em = a[0].em.max(b[0].em).max(1.);
            let left = a[0].x.min(b[0].x);
            let right = a.last().unwrap().end.max(b.last().unwrap().end);
            let y = baselines[i];
            let next = baselines[i + 1];
            let hs: Vec<_> = rules
                .iter()
                .filter(|r| r[3] - r[1] < 0.5 && r[0] <= left && r[2] >= right)
                .map(|r| r[1])
                .collect();
            let top = hs
                .iter()
                .copied()
                .filter(|v| *v < y && y - *v <= 2.5 * em)
                .max_by(f32::total_cmp);
            let bottom = hs
                .iter()
                .copied()
                .filter(|v| *v > next && *v - next <= 3. * em)
                .min_by(f32::total_cmp);
            let (Some(top), Some(bottom)) = (top, bottom) else {
                continue;
            };
            if !hs.iter().any(|v| *v > y && *v < next) {
                continue;
            }
            let vs: Vec<_> = rules
                .iter()
                .filter(|r| r[2] - r[0] < 0.5 && r[1] <= top + 0.5 && r[3] >= bottom - 0.5)
                .map(|r| r[0])
                .collect();
            if !vs.iter().any(|x| *x <= left && left - *x <= 3. * em)
                || !vs.iter().any(|x| *x >= right)
            {
                continue;
            }
            if (0..a.len() - 1).any(|k| {
                !vs.iter()
                    .any(|x| *x >= a[k].end.max(b[k].end) && *x <= a[k + 1].x.min(b[k + 1].x))
            }) {
                continue;
            }
            found.push(Table {
                start: i,
                end: i + 2,
                rows: vec![a.iter().map(|c| c.text.clone()).collect(), second],
                spans: vec![],
            });
            covered[i] = true;
            covered[i + 1] = true;
        }
    }
    let merged = merged_grids(rows, baselines, rules);
    found.retain(|t| !merged.iter().any(|m| m.start < t.end && m.end > t.start));
    found.extend(merged);
    found.sort_by_key(|t| t.start);
    found
}
#[derive(Debug)]
struct Columns {
    start: usize,
    end: usize,
    bands: Vec<f32>,
}
#[derive(Clone)]
struct Band {
    x: f32,
    right: f32,
    em: f32,
    first: f32,
    last: f32,
    count: usize,
}
fn columns(rows: &[Vec<Cell>], tables: &[Table], baselines: &[f32]) -> Vec<Columns> {
    let mut result = Vec::new();
    let mut blocked = vec![false; rows.len()];
    for t in tables {
        blocked[t.start..t.end].fill(true);
    }
    let eligible = |i: usize| {
        !blocked[i]
            && (1..=4).contains(&rows[i].len())
            && rows[i]
                .iter()
                .all(|c| c.text.split_whitespace().nth(4).is_some() && c.em > 0.)
    };
    let mut i = 0;
    while i < rows.len() {
        if !eligible(i) {
            i += 1;
            continue;
        }
        let mut bands: Vec<Band> = Vec::with_capacity(4);
        let mut next: Vec<Band> = Vec::with_capacity(4);
        let mut j = i;
        while j < rows.len() && eligible(j) {
            if j > i && baselines[j] - baselines[j - 1] > 2.8 * rows[j - 1][0].em.max(rows[j][0].em)
            {
                break;
            }
            next.clone_from(&bands);
            let mut used = [false; 4];
            let mut ok = true;
            for c in &rows[j] {
                if let Some(k) = next
                    .iter()
                    .position(|b| (c.x - b.x).abs() <= 2. * b.em.max(c.em))
                {
                    if used[k] {
                        ok = false;
                        break;
                    }
                    used[k] = true;
                    let b = &mut next[k];
                    b.right = b.right.max(c.end);
                    b.last = baselines[j];
                    b.count += 1;
                } else {
                    if next.len() == 4 {
                        ok = false;
                        break;
                    }
                    used[next.len()] = true;
                    next.push(Band {
                        x: c.x,
                        right: c.end,
                        em: c.em,
                        first: baselines[j],
                        last: baselines[j],
                        count: 1,
                    });
                }
            }
            next.sort_by(|a, b| a.x.total_cmp(&b.x));
            if !ok
                || next
                    .windows(2)
                    .any(|b| b[1].x - b[0].right < 2. * b[0].em.max(b[1].em))
            {
                break;
            }
            std::mem::swap(&mut bands, &mut next);
            j += 1;
        }
        let overlap = bands.iter().map(|b| b.last).fold(f32::INFINITY, f32::min)
            - bands
                .iter()
                .map(|b| b.first)
                .fold(f32::NEG_INFINITY, f32::max);
        if bands.len() >= 2 && bands.iter().all(|b| b.count >= 4) && overlap >= 2. * bands[0].em {
            result.push(Columns {
                start: i,
                end: j,
                bands: bands.iter().map(|b| b.x).collect(),
            });
        }
        i = j.max(i + 1);
    }
    result
}
fn row_bins(runs: &[Run]) -> Vec<Vec<&Run>> {
    // A new row above every previous baseline by more than its
    // tolerance cannot match an existing bin.
    let mut bins: BTreeMap<i32, Vec<&Run>> = BTreeMap::new();
    let mut highest = i32::MIN;
    for r in runs {
        let y = (r.y * 4.).round() as i32;

        let tol = (r.em * 1.1).clamp(1., 40.) as i32;
        if y > highest.saturating_add(tol) {
            highest = y;
            bins.insert(y, vec![r]);
            continue;
        }
        if let Some(group) = bins.get_mut(&y) {
            group.push(r);
            continue;
        }
        let k = bins
            .range(y.saturating_sub(tol)..=y.saturating_add(tol))
            .min_by_key(|(k, _)| k.abs_diff(y))
            .map(|(k, _)| *k)
            .unwrap_or(y);
        highest = highest.max(k);
        bins.entry(k).or_default().push(r)
    }
    bins.into_values()
        .map(|mut v| {
            v.sort_by(|a, b| a.x.total_cmp(&b.x));
            v
        })
        .collect()
}
impl Page {
    pub fn rows(&self) -> Vec<Vec<&Run>> {
        row_bins(&self.runs)
    }
    pub fn text(&self) -> String {
        let mut s = String::with_capacity(self.runs.iter().map(|r| r.text.len() + 1).sum());
        for r in &self.runs {
            s.push_str(&r.text);
            if !r.text.ends_with(['\n', '\0']) {
                s.push('\n');
            }
        }
        s
    }
    fn layout(&self) -> (Vec<Vec<Cell>>, Vec<Table>, Vec<Columns>, i32) {
        // Only normalize when all meaningful nonempty runs share one orthogonal
        // direction. Mixed content keeps page coordinates to avoid moving labels.
        let mut counts = [0usize; 4];
        for r in &self.runs {
            if r.text.trim().is_empty() {
                continue;
            }
            let dx = r.end - r.x;
            let dy = r.end_y - r.y;
            let k = if dx.abs() > 3. * dy.abs() {
                if dx > 0. {
                    0
                } else {
                    2
                }
            } else if dy.abs() > 3. * dx.abs() {
                if dy > 0. {
                    1
                } else {
                    3
                }
            } else {
                0
            };
            counts[k] += 1;
        }
        let orientation = (1..4)
            .find(|&k| counts[k] >= 4 && counts[k] == counts.iter().sum::<usize>())
            .unwrap_or(0);
        let (projected, rules): (Vec<Run>, Vec<[f32; 4]>) = if orientation == 0 {
            (vec![], vec![])
        } else {
            let (u, v) = match orientation {
                1 => (0., 1.),
                2 => (-1., 0.),
                _ => (0., -1.),
            };
            let pt = |x: f32, y: f32| (x * u + y * v, -x * v + y * u);
            let rs = self
                .runs
                .iter()
                .map(|r| {
                    let (x, y) = pt(r.x, r.y);
                    let (end, end_y) = pt(r.end, r.end_y);
                    Run {
                        x,
                        y,
                        end,
                        end_y,
                        em: r.em,
                        text: r.text.clone(),
                    }
                })
                .collect();
            let rules = self
                .rules
                .iter()
                .map(|r| {
                    let a = pt(r[0], r[1]);
                    let b = pt(r[2], r[3]);
                    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
                })
                .collect();
            (rs, rules)
        };
        let rows = if orientation == 0 {
            self.rows()
        } else {
            row_bins(&projected)
        };
        let baselines: Vec<_> = rows.iter().map(|r| r[0].y).collect();
        let cells: Vec<_> = rows.iter().map(|r| cells(r)).collect();
        let tables = tables(
            &cells,
            &baselines,
            if orientation == 0 {
                &self.rules
            } else {
                &rules
            },
        );
        let columns = columns(&cells, &tables, &baselines);
        (cells, tables, columns, (orientation * 90) as i32)
    }
    pub fn markdown(&self) -> String {
        let (rows, tables, columns, _) = self.layout();
        let mut ts = tables.iter().peekable();
        let mut cs = columns.iter().peekable();
        let mut out = String::with_capacity(self.runs.iter().map(|r| r.text.len() + 4).sum());
        let mut i = 0;
        while i < rows.len() {
            if ts.peek().is_some_and(|t| t.start == i) {
                let t = ts.next().unwrap();
                out.push('\n');
                for (j, row) in t.rows.iter().enumerate() {
                    out.push('|');
                    for cell in row {
                        out.push(' ');
                        md_text(&mut out, cell);
                        out.push_str(" |");
                    }
                    out.push('\n');
                    if j == 0 {
                        out.push('|');
                        out.push_str(&" --- |".repeat(row.len()));
                        out.push('\n');
                    }
                }
                out.push('\n');
                i = t.end;
            } else if cs.peek().is_some_and(|c| c.start == i) {
                let c = cs.next().unwrap();
                for col in 0..c.bands.len() {
                    for row in &rows[c.start..c.end] {
                        for cell in row {
                            let nearest = c
                                .bands
                                .iter()
                                .enumerate()
                                .min_by(|(_, a), (_, b)| {
                                    (cell.x - **a).abs().total_cmp(&(cell.x - **b).abs())
                                })
                                .map(|(i, _)| i);
                            if nearest == Some(col) {
                                md_text(&mut out, &cell.text);
                                out.push_str("  \n");
                            }
                        }
                    }
                    out.push('\n');
                }
                i = c.end;
            } else {
                for (j, c) in rows[i].iter().enumerate() {
                    if j > 0 {
                        out.push(' ');
                    }
                    md_text(&mut out, &c.text);
                }
                out.push_str("  \n");
                i += 1;
            }
        }
        out
    }
    /// Geometry is approximate: baselines, horizontal endpoints and nominal size in page points.
    pub fn json(&self, index: usize) -> String {
        let (rows, tables, columns, rotation) = self.layout();
        let mut out = format!("{{\"schema\":1,\"page\":{index},\"width\":");
        float(&mut out, self.width);
        out.push_str(",\"height\":");
        float(&mut out, self.height);
        write!(out, ",\"layout_rotation\":{}", rotation).unwrap();
        write!(
            out,
            ",\"uncertain\":{},\"image_draws\":{},\"has_text\":{},\"text\":",
            self.uncertain,
            self.image_count,
            self.runs.iter().any(|r| !r.text.trim().is_empty())
        )
        .unwrap();
        json_string(&mut out, &self.text());
        out.push_str(",\"error\":");
        if let Some(error) = self.error {
            json_string(&mut out, error);
        } else {
            out.push_str("null");
        }
        out.push_str(",\"fields\":[");
        for (i, f) in self.fields.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            json_string(&mut out, &f.name);
            out.push_str(",\"type\":");
            json_string(&mut out, &f.kind);
            out.push_str(",\"value\":");
            json_string(&mut out, &f.value);
            write!(out, ",\"flags\":{},\"rect\":[", f.flags).unwrap();
            for (j, &v) in f.rect.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                float(&mut out, v);
            }
            out.push_str("]}");
        }
        out.push_str("],\"runs\":[");
        for (i, r) in self.runs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"x\":");
            float(&mut out, r.x);
            out.push_str(",\"baseline\":");
            float(&mut out, r.y);
            out.push_str(",\"end_x\":");
            float(&mut out, r.end);
            out.push_str(",\"end_y\":");
            float(&mut out, r.end_y);
            out.push_str(",\"font_size\":");
            float(&mut out, r.em);
            out.push_str(",\"text\":");
            json_string(&mut out, &r.text);
            out.push('}');
        }
        out.push_str("],\"rows\":[");
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push('[');
            for (j, c) in row.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push_str("{\"x\":");
                float(&mut out, c.x);
                out.push_str(",\"end_x\":");
                float(&mut out, c.end);
                out.push_str(",\"text\":");
                json_string(&mut out, &c.text);
                out.push('}');
            }
            out.push(']');
        }
        out.push_str("],\"column_regions\":[");
        for (i, c) in columns.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write!(out,"{{\"start_row\":{},\"end_row_exclusive\":{},\"columns\":{},\"reading_order\":\"column-major\"}}",c.start,c.end,c.bands.len()).unwrap();
        }
        out.push_str("],\"key_values\":[");
        let mut first = true;
        for (i, row) in rows.iter().enumerate() {
            if tables.iter().any(|t| i >= t.start && i < t.end)
                || columns.iter().any(|c| i >= c.start && i < c.end)
            {
                continue;
            }
            let Some(cell) = row.first() else {
                continue;
            };
            let Some((label, inline)) = cell.text.split_once(':') else {
                continue;
            };
            if label.is_empty()
                || label.split_whitespace().nth(8).is_some()
                || !label.chars().any(char::is_alphabetic)
            {
                continue;
            }
            let label = label.trim();
            // Prefer explicit colon labels, do not guess invoice/receipt semantics.
            let value = std::iter::once(inline.trim())
                .chain(row.iter().skip(1).map(|v| v.text.as_str()))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if value.is_empty() {
                continue;
            }
            if !first {
                out.push(',');
            }
            first = false;
            write!(out, "{{\"row\":{i},\"label\":").unwrap();
            json_string(&mut out, label);
            out.push_str(",\"value\":");
            json_string(&mut out, &value);
            out.push('}');
        }
        out.push_str("],\"tables\":[");
        for (i, t) in tables.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write!(
                out,
                "{{\"start_row\":{},\"end_row_exclusive\":{},\"header_inferred\":true,\"rows\":[",
                t.start, t.end
            )
            .unwrap();
            for (j, row) in t.rows.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                out.push('[');
                for (k, c) in row.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    json_string(&mut out, c);
                }
                out.push(']');
            }
            out.push(']');
            if !t.spans.is_empty() {
                out.push_str(",\"spans\":[");
                for (j, s) in t.spans.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    write!(
                        out,
                        "{{\"row\":{},\"column\":{},\"row_span\":{},\"column_span\":{}}}",
                        s[0], s[1], s[2], s[3]
                    )
                    .unwrap();
                }
                out.push(']');
            }
            out.push('}');
        }
        out.push_str("]}");
        out
    }

    /// Case-insensitive (or case-sensitive) substring search across runs on this page.
    /// Returns matching bounding boxes `(x0, y0, x1, y1)` and matched run text as JSONL objects.
    pub fn search(&self, page_num: usize, query: &str, case_sensitive: bool) -> Vec<String> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let mut hits = Vec::new();
        for r in &self.runs {
            let hay = if case_sensitive {
                std::borrow::Cow::Borrowed(r.text.as_str())
            } else {
                std::borrow::Cow::Owned(r.text.to_lowercase())
            };
            if hay.contains(needle.as_str()) {
                let x0 = r.x.min(r.end);
                let x1 = r.x.max(r.end);
                let y0 = (r.y.min(r.end_y) - r.em).max(0.0);
                let y1 = r.y.max(r.end_y);
                let mut out = String::with_capacity(96 + r.text.len());
                write!(out, "{{\"page\":{page_num},\"x0\":").unwrap();
                float(&mut out, x0);
                out.push_str(",\"y0\":");
                float(&mut out, y0);
                out.push_str(",\"x1\":");
                float(&mut out, x1);
                out.push_str(",\"y1\":");
                float(&mut out, y1);
                out.push_str(",\"text\":");
                json_string(&mut out, &r.text);
                out.push('}');
                hits.push(out);
            }
        }
        hits
    }
}
#[test]
fn search_matches_runs() {
    let mut p = Page::default();
    p.runs.push(Run {
        x: 72.,
        y: 100.,
        end: 180.,
        end_y: 100.,
        em: 12.,
        text: "Total Revenue: $42,000".into(),
    });
    let hits = p.search(1, "revenue", false);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].contains("\"page\":1"));
    assert!(hits[0].contains("Total Revenue"));
    assert!(p.search(1, "revenue", true).is_empty());
}
#[test]
fn table_cells() {
    let mut p = Page::default();
    for i in 0..5 {
        for j in 0..3 {
            if i == 2 && j == 1 {
                continue;
            }
            p.runs.push(Run {
                x: 10. + 80. * j as f32,
                y: 10. + 15. * i as f32,
                end: 30. + 80. * j as f32,
                end_y: 10. + 15. * i as f32,
                em: 11.,
                text: format!("{i}/{j}"),
            });
        }
    }
    let s = p.markdown();
    assert!(s.contains("| --- | --- | --- |"));
    assert!(s.contains("| 2/0 |  | 2/2 |"));
    assert!(s.contains("| 4/0 | 4/1 | 4/2 |"));
}
#[test]
fn json_escaping() {
    let mut s = String::new();
    json_string(&mut s, "a\"\n\\\0");
    assert_eq!(s, "\"a\\\"\\n\\\\\\u0000\"");
}
