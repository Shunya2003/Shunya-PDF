//! Native extraction with a separate optional compatibility backend.
mod cff;
#[cfg(feature = "compat")]
pub mod compat;
mod font;
mod layout;
mod lex;
mod tagged;
use bumpalo::Bump;
use font::Font;
use hayro_syntax::{
    object::{Array, Dict, Name, ObjectIdentifier, Stream},
    page::Resources,
    Pdf,
};
use lex::{Lexer, T};
use std::{collections::HashMap, sync::Arc};
type Res<T> = Result<T, &'static str>;
#[derive(Debug, Clone)]
pub struct Run {
    pub x: f32,
    pub y: f32,
    pub end: f32,
    pub end_y: f32,
    pub em: f32,
    pub text: String,
}
#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub kind: String,
    pub value: String,
    pub rect: [f32; 4],
    pub flags: u32,
}
#[derive(Default, Debug)]
pub struct Page {
    pub runs: Vec<Run>,
    pub uncertain: bool,
    pub width: f32,
    pub height: f32,
    pub image_count: usize,
    pub error: Option<&'static str>,
    pub fields: Vec<Field>,
    pen: Option<(f32, f32, f32, f32)>,
    rules: Vec<[f32; 4]>,
}
#[derive(Clone, Copy)]
struct M([f32; 6]);
impl M {
    const ID: Self = Self([1., 0., 0., 1., 0., 0.]);
    fn mul(self, b: M) -> Self {
        let [a, b1, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = b.0;
        Self([
            a * g + c * h,
            b1 * g + d * h,
            a * i + c * j,
            b1 * i + d * j,
            a * k + c * l + e,
            b1 * k + d * l + f,
        ])
    }
    fn bounds(self, rect: [f32; 4]) -> [f32; 4] {
        let [a, b, c, d, e, f] = self.0;
        let [x0, y0, x1, y1] = rect;
        let points = [(x0, y0), (x0, y1), (x1, y0), (x1, y1)];
        let mut r = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for (x, y) in points {
            let px = a * x + c * y + e;
            let py = b * x + d * y + f;
            r[0] = r[0].min(px);
            r[1] = r[1].min(py);
            r[2] = r[2].max(px);
            r[3] = r[3].max(py);
        }
        r
    }
    fn shift(&mut self, x: f32, y: f32) {
        let [a, b, c, d, _, _] = self.0;
        self.0[4] += a * x + c * y;
        self.0[5] += b * x + d * y
    }
}
#[derive(Clone)]
struct State {
    ctm: M,
    tm: M,
    line: M,
    size: f32,
    font: Option<Arc<Font>>,
    leading: f32,
    scale: f32,
    spacing: f32,
    word: f32,
    rise: f32,
    mode: i32,
    clip: [f32; 4],
    choice_clip: bool,
    appearance: bool,
}
impl State {
    fn move_line(&mut self, x: f32, y: f32) {
        self.line.shift(x, y);
        self.tm = self.line
    }
    fn show(&mut self, data: &[u8], out: &mut Page, actual: Option<&mut String>) -> Res<()> {
        if self.font.as_ref().ok_or("missing font")?.vertical {
            self.show_direction::<true>(data, out, actual)
        } else {
            self.show_direction::<false>(data, out, actual)
        }
    }
    fn show_direction<const VERTICAL: bool>(
        &mut self,
        data: &[u8],
        out: &mut Page,
        actual: Option<&mut String>,
    ) -> Res<()> {
        let font = self.font.as_ref().ok_or("missing font")?;
        let mut pos = self.ctm.mul(self.tm);
        pos.shift(0., self.rise);
        let [a, b, c, d, x, y] = pos.0;
        let em = ((a * d - b * c) * self.scale).abs().sqrt() * self.size.abs();
        let mul = self.size * self.scale;
        let scale = (a * a + b * b).sqrt().max(0.000001) * mul.signum();
        let (u, v) = (a / scale, b / scale);
        if font.issues || self.mode != 0 {
            out.uncertain = true
        }
        let mut dx = 0.;
        let horizontal = !VERTICAL && self.tm.0[1] == 0. && self.ctm.0[1] == 0. && self.rise == 0.;
        let mut tx = self.tm.0[4];
        let converted;
        let data = if font.gbk {
            converted = font::gbk_cids(data);
            converted.as_slice()
        } else {
            data
        };
        let width = if font.wide { 2 } else { 1 };
        if data.len() % width != 0 {
            out.uncertain = true
        }
        let mut actual = actual;
        // Preserve glyph positions across marked-content spans. If this entire
        // string matches after an insertion, keep the surplus at the span end.
        let mut extra = 0;
        if let Some(value) = actual
            .as_ref()
            .filter(|v| v.len() > 1 && data.len() / width > 1)
        {
            let mut raw = String::new();
            for b in data.chunks_exact(width) {
                let k = if font.wide {
                    u16::from_be_bytes([b[0], b[1]])
                } else {
                    b[0] as u16
                };
                raw.push_str(if k < 256 {
                    &font.low[k as usize].0
                } else {
                    font.map.get(&k).map(String::as_str).unwrap_or("�")
                })
            }
            if value.as_str() == raw.trim_end_matches(' ') && value.len() < raw.len() {
                if let Some(v) = actual.as_mut() {
                    v.clear();
                }
                actual = None;
            } else if let Some(i) = value.find(&raw) {
                extra = value[..i].chars().count()
            }
        }
        // A fully interior horizontal glyph with a continuous pen cannot
        // change spacing, clipping or line assignment. Keep all marked text
        // and boundary cases on the general path.
        let [left, top, right, bottom] = self.clip;
        let simple = horizontal
            && actual.is_none()
            && u == 1.
            && v == 0.
            && em >= 1e-6
            && a > 0.
            && y > top
            && y < bottom
            && !self.appearance;
        for (idx, part) in data.chunks_exact(width).enumerate() {
            let k = if font.wide {
                u16::from_be_bytes([part[0], part[1]])
            } else {
                part[0] as u16
            };
            let (t, w) = if let Some((value, w)) = font.low.get(k as usize) {
                (value.as_str(), *w)
            } else {
                (
                    font.map.get(&k).map(String::as_str).unwrap_or("�"),
                    font.widths.get(&k).copied().unwrap_or(font.default),
                )
            };
            let mut cidbuf = [0u8; 4];
            let t = if t == "�"
                || (font.wide
                    && t.chars()
                        .next()
                        .is_some_and(|c| matches!(c as u32, 127..=159)))
            {
                &*char::from_u32(k.into())
                    .unwrap_or('�')
                    .encode_utf8(&mut cidbuf)
            } else {
                t
            };
            if t == "�" {
                out.uncertain = true
            }
            let (origin, q, adv) = if VERTICAL {
                let (wy, vx, vy) = font.vertical_metrics.get(&k).copied().unwrap_or((
                    font.vertical_default.1,
                    w * 0.5,
                    font.vertical_default.0,
                ));
                let ox = x + c * dx - a * vx * mul - c * vy * self.size;
                let oy = y + d * dx - b * vx * mul - d * vy * self.size;
                (
                    (ox, oy),
                    (ox + a * w * mul, oy + b * w * mul),
                    wy * self.size,
                )
            } else {
                let origin = if horizontal {
                    (
                        self.ctm.0[0] * tx + self.ctm.0[2] * self.tm.0[5] + self.ctm.0[4],
                        y,
                    )
                } else {
                    (x + a * dx, y + b * dx)
                };
                let adv = w * mul;
                (origin, (origin.0 + a * adv, origin.1 + b * adv), adv)
            };
            let delta = adv
                + if VERTICAL {
                    self.spacing
                } else {
                    self.scale * (self.spacing + if k == 32 && !font.wide { self.word } else { 0. })
                };
            if horizontal {
                tx += delta * self.tm.0[0];
            } else {
                dx += delta;
            }
            if simple && origin.0 > left.max(0.) && q.0 > origin.0 && q.0 < right && !t.is_empty() {
                if let Some((px, py, 1., 0.)) = out.pen {
                    if py == y && (origin.0 - px).abs() < 0.15 * em && q.0 - px >= 0.1 * em {
                        let row = out.runs.last_mut().unwrap();
                        row.text.push_str(t);
                        row.end = q.0;
                        out.pen = Some((q.0, y, 1., 0.));
                        continue;
                    }
                }
            }
            let [l, top, r, bottom] = self.clip;
            if r <= l || bottom <= top {
                continue;
            }
            // Whitespace has no painted outline. Use the origin in a clipped text box.
            if t == " "
                && ((origin.0 <= l && l > 0. && b == 0. && a > 0.)
                    || (a == 0. && b < 0. && origin.1 >= bottom)
                    || (b == 0. && a > 0. && origin.0 >= r))
            {
                continue;
            }
            if t == " "
                && ((b.abs() > a.abs() && (origin.1 <= top || origin.1 >= bottom))
                    || (b == 0. && origin.1 > bottom))
            {
                continue;
            }
            if b == 0.
                && a > 0.
                && ((origin.0 < 0. && (origin.0 + q.0) <= 0.)
                    || (t == "." && q.0 > r && (origin.0 + q.0) * 0.5 >= r)
                    || (t == " " && origin.1 >= bottom && q.0 > r))
            {
                continue;
            }
            if self.appearance && !VERTICAL {
                if t == " "
                    && (origin.0 <= l || origin.0 >= r || origin.1 <= top || origin.1 >= bottom)
                {
                    continue;
                }
                let mid = ((origin.0 + q.0) * 0.5, (origin.1 + q.1) * 0.5);
                if (a.abs() >= b.abs() && (mid.0 <= l || mid.0 >= r))
                    || (a.abs() < b.abs() && (mid.1 <= top || mid.1 >= bottom))
                {
                    continue;
                }
            }
            if (a < 0. && (origin.0 + q.0) * 0.5 >= r)
                || (a < 0. && (origin.0 + q.0) * 0.5 <= l)
                || origin.0.min(q.0) >= r
                || origin.0.max(q.0)
                    + em * (if b.abs() > a.abs() && t != " " {
                        0.25
                    } else {
                        font.overhang
                    })
                    <= l
                || origin.1.min(q.1) - em * if self.choice_clip { 0.5 } else { 1. } >= bottom
                || origin.1.max(q.1) + 0.25 * em <= top
            {
                continue;
            }
            let replacement;
            let t = if let Some(ref mut val) = actual {
                if val.is_empty() {
                    continue;
                }
                let take = if idx + 1 == data.len() / width {
                    1 + extra
                } else {
                    1
                };
                let n = val.char_indices().nth(take).map_or(val.len(), |p| p.0);
                replacement = val.drain(..n).collect::<String>();
                replacement.as_str()
            } else {
                t
            };
            if em < 1e-6 || t.is_empty() {
                continue;
            }
            let mut line = true;
            let mut space = false;
            if let Some((px, py, du, dv)) = out.pen.filter(|_| !VERTICAL || font.gbk) {
                // Continuous horizontal text cannot introduce a line or duplicate
                // when the new glyph advances more than the overprint tolerance.
                if v == 0.
                    && dv == 0.
                    && u == 1.
                    && du == 1.
                    && py == origin.1
                    && (origin.0 - px).abs() < 0.15 * em
                    && q.0 - px >= 0.1 * em
                {
                    line = false;
                } else if du * u + dv * v >= 0.999 {
                    let delta = (origin.0 - px, origin.1 - py);
                    let along = delta.0 * u + delta.1 * v;
                    let perp = delta.1 * u - delta.0 * v;
                    let prev = &out.runs.last().unwrap().text;
                    if (q.0 - px).abs() < 0.1 * em
                        && (q.0 - px).powi(2) + (q.1 - py).powi(2) < 0.01 * em * em
                        && prev.ends_with(t)
                    {
                        continue;
                    }
                    line = perp.abs() >= 0.8 * em || along.abs() >= 0.8 * em;
                    if line
                        && along > 0.
                        && !t.chars().next().is_some_and(arabic)
                        && perp.abs() < 0.8 * em
                        && prev.as_bytes().last().is_some_and(|b| *b >= 128)
                        && prev.chars().next_back().is_some_and(arabic)
                    {
                        line = false;
                    }
                    if !line && along >= 0.15 * em {
                        if let Some(last) = prev.chars().next_back() {
                            space = last != ' '
                                && along < 0.8 * em
                                && (last < '\u{700}' || ('\u{2000}'..='\u{20cf}').contains(&last));
                        }
                    }
                }
            }
            if line {
                out.runs.push(Run {
                    x: origin.0,
                    y: origin.1,
                    end: q.0,
                    end_y: q.1,
                    em,
                    text: String::with_capacity(64),
                });
            }
            let row = out.runs.last_mut().unwrap();
            if space {
                row.text.push(' ')
            }
            row.text.push_str(t);
            row.end = q.0;
            row.end_y = q.1;
            out.pen = Some((q.0, q.1, u, v));
        }
        if horizontal {
            self.tm.0[4] = tx;
        } else if VERTICAL {
            self.tm.shift(0., dx);
        } else {
            self.tm.shift(dx, 0.);
        }
        Ok(())
    }
}
#[derive(Default)]
struct Cache {
    recover: bool,
    capture_rules: bool,
    fonts: HashMap<ObjectIdentifier, Arc<Font>>,
    forms: HashMap<ObjectIdentifier, Arc<Vec<u8>>>,
    work: usize,
    active: Vec<ObjectIdentifier>,
    replacements: HashMap<i32, String>,
}
fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}
fn dict_rect(d: &Dict, key: &[u8]) -> Option<[f32; 4]> {
    let values: Vec<_> = d.get::<Array>(key)?.iter::<f32>().take(5).collect();
    let rect: [f32; 4] = values.try_into().ok()?;
    rect.iter().all(|x| x.is_finite()).then_some(rect)
}
fn appearance<'a>(ann: &Dict<'a>) -> Option<Stream<'a>> {
    let ap = ann.get::<Dict>(b"AP".as_slice())?;
    if let Some(stream) = ap.get::<Stream>(b"N".as_slice()) {
        return Some(stream);
    }
    // Button/radio and other multi-state appearances: render only the selected state.
    let states = ap.get::<Dict>(b"N".as_slice())?;
    let state = ann.get::<Name>(b"AS".as_slice())?;
    states.get::<Stream>(state.as_str().as_bytes())
}
fn appearance_transform(ann: &Dict, ap: &Dict, page: M) -> Option<(M, [f32; 4])> {
    let [x0, y0, x1, y1] = dict_rect(ann, b"Rect")?;
    let rect = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
    let bbox = dict_rect(ap, b"BBox")?;
    let transform = if let Some(arr) = ap.get::<Array>(b"Matrix".as_slice()) {
        let values: Vec<_> = arr.iter::<f32>().take(7).map(T::Num).collect();
        matrix(&values).ok()?
    } else {
        M::ID
    };
    let [l, b, r, t] = transform.bounds(bbox);
    if !(r > l && t > b && rect[2] > rect[0] && rect[3] > rect[1]) {
        return None;
    }
    let sx = (rect[2] - rect[0]) / (r - l);
    let sy = (rect[3] - rect[1]) / (t - b);
    let map = M([sx, 0., 0., sy, rect[0] - sx * l, rect[1] - sy * b]);
    Some((page.mul(map).mul(transform), page.bounds(rect)))
}
fn matrix(args: &[T]) -> Res<M> {
    if args.len() != 6 {
        return Err("matrix");
    };
    let mut m = [0.; 6];
    for (i, t) in args.iter().enumerate() {
        m[i] = t.num().ok_or("matrix operand")?
    }
    Ok(M(m))
}
impl Cache {
    fn run(
        &mut self,
        bytes: &[u8],
        res: &Resources,
        mut st: State,
        out: &mut Page,
        depth: usize,
    ) -> Res<()> {
        if depth > 64 || self.work.saturating_add(bytes.len()) > 256 << 20 {
            return Err("page work limit");
        }
        self.work += bytes.len();
        let arena = Bump::new();
        let mut l = Lexer {
            data: bytes,
            arena: &arena,
        };
        let mut args = Vec::with_capacity(16);
        let mut stack = Vec::new();
        let mut dict = 0;
        let mut mcid_key = false;
        let mut mcid = None;
        let mut actual_key = false;
        let mut pending = None;
        let mut marks: Vec<Option<(usize, String)>> = vec![];
        let mut rect: Option<[f32; 4]> = None;
        let mut local = HashMap::<&[u8], Arc<Font>>::new();
        let mut position_lost = false;
        let mut line_lost = false;
        let mut in_text = false;
        // Orthogonal, stroked path segments are only retained for structured output.
        let capture = self.capture_rules && depth == 0;
        let trace_paths = capture || depth > 0 || memchr::memmem::find(bytes, b" W").is_some();
        let mut path_rules: Vec<[f32; 4]> = Vec::new();
        let mut current: Option<(f32, f32)> = None;
        let mut origin: Option<(f32, f32)> = None;
        let segment = |a: (f32, f32), b: (f32, f32), rules: &mut Vec<[f32; 4]>| {
            if rules.len() < 512
                && [a.0, a.1, b.0, b.1].iter().all(|v| v.is_finite())
                && (((a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() > 3.)
                    || ((a.1 - b.1).abs() < 0.5 && (a.0 - b.0).abs() > 3.))
            {
                rules.push([a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]);
            }
        };
        loop {
            let t = match l.next() {
                Ok(Some(t)) => t,
                Ok(None) => break,
                Err(error)
                    if self.recover
                        && in_text
                        && dict == 0
                        && marks.is_empty()
                        && matches!(error, "hex digit" | "number") =>
                {
                    // Lexer advanced over a complete malformed token, not an
                    // unterminated string. Discard only a recognized text operator.
                    let mut op = None;
                    for _ in 0..4096 {
                        match l.next() {
                            Ok(Some(T::Op(b"[" | b"]")))
                            | Ok(Some(T::Num(_) | T::Name(_) | T::Str(_))) => {}
                            Ok(Some(T::Op(o))) => {
                                op = Some(o);
                                break;
                            }
                            _ => return Err(error),
                        }
                    }
                    match op {
                        Some(b"Tj" | b"TJ") => position_lost = true,
                        Some(b"Tm" | b"Td") => {
                            position_lost = true;
                            line_lost = true;
                        }
                        Some(b"Tf") => st.font = None,
                        _ => return Err(error),
                    }
                    out.uncertain = true;
                    out.error.get_or_insert(error);
                    out.pen = None;
                    args.clear();
                    continue;
                }
                Err(error) => return Err(error),
            };
            if matches!(t, T::Op(b"<<")) {
                dict += 1;
                continue;
            }
            if dict > 0 {
                if matches!(t, T::Op(b">>")) {
                    dict -= 1
                }
                if mcid_key {
                    mcid = t.num().map(|v| v as i32)
                }
                mcid_key = matches!(t, T::Name(b"MCID"));
                if actual_key {
                    if let T::Str(b) = t {
                        pending = Some(tagged::decode(b))
                    }
                }
                actual_key = matches!(t, T::Name(b"ActualText"));
                continue;
            }
            let T::Op(op) = t else {
                if args.len() > 200000 {
                    return Err("operand limit");
                }
                args.push(t);
                continue;
            };
            let number = |i: usize| args.get(i).and_then(T::num).ok_or("operand");
            match op {
                b"BDC" | b"BMC" => {
                    let tagged = mcid
                        .take()
                        .filter(|_| depth == 0)
                        .and_then(|id| self.replacements.get(&id).cloned());
                    marks.push(pending.take().or(tagged).map(|s| (s.len(), s)))
                }
                b"EMC" => {
                    if let Some(Some((initial, tail))) = marks.pop() {
                        // A ligature or tagged label may expand into more Unicode characters than glyphs.
                        if tail.len() < initial && !tail.is_empty() {
                            if let Some(row) = out.runs.last_mut() {
                                row.text.push_str(&tail);
                            }
                        }
                    }
                }
                b"re" => {
                    let (x, y, w, h) = (number(0)?, number(1)?, number(2)?, number(3)?);
                    let [l, t, r, b] = st.ctm.bounds([x, y, x + w, y + h]);
                    if capture
                        && ((st.ctm.0[1].abs() < 1e-5 && st.ctm.0[2].abs() < 1e-5)
                            || (st.ctm.0[0].abs() < 1e-5 && st.ctm.0[3].abs() < 1e-5))
                    {
                        for (a, b) in [
                            ((l, t), (r, t)),
                            ((r, t), (r, b)),
                            ((r, b), (l, b)),
                            ((l, b), (l, t)),
                        ] {
                            segment(a, b, &mut path_rules);
                        }
                    }
                    rect = Some(match rect {
                        Some([x0, y0, x1, y1]) => [l.min(x0), t.min(y0), r.max(x1), b.max(y1)],
                        None => [l, t, r, b],
                    });
                }
                b"W" | b"W*" => {
                    if let Some([x, y, x1, y1]) = rect.take() {
                        st.clip = intersect(st.clip, [x, y, x1, y1]);
                    }
                }
                b"m" | b"l" if trace_paths => {
                    let next = number(0).ok().zip(number(1).ok()).map(|(x, y)| {
                        let mut m = st.ctm;
                        m.shift(x, y);
                        (m.0[4], m.0[5])
                    });
                    if let Some((x, y)) = next {
                        rect = Some(if let Some([l, t, r, b]) = rect {
                            [l.min(x), t.min(y), r.max(x), b.max(y)]
                        } else {
                            [x, y, x, y]
                        });
                    }
                    if capture {
                        if op == b"l" {
                            if let (Some(a), Some(b)) = (current, next) {
                                segment(a, b, &mut path_rules);
                            }
                        } else {
                            origin = next;
                        }
                        current = next;
                    }
                }
                b"h" if capture => {
                    if capture {
                        if let (Some(a), Some(b)) = (current, origin) {
                            segment(a, b, &mut path_rules);
                        }
                        current = origin;
                    }
                }
                b"c" | b"v" | b"y" if trace_paths => {
                    // The convex hull of Bezier control points bounds the path;
                    // use a conservative clip box, never shrink to endpoints.
                    for pair in args.chunks_exact(2) {
                        if let (Some(x), Some(y)) = (pair[0].num(), pair[1].num()) {
                            let mut m = st.ctm;
                            m.shift(x, y);
                            let (x, y) = (m.0[4], m.0[5]);
                            rect = Some(if let Some([l, t, r, b]) = rect {
                                [l.min(x), t.min(y), r.max(x), b.max(y)]
                            } else {
                                [x, y, x, y]
                            });
                        }
                    }
                    if capture {
                        current = None;
                    }
                }
                b"m" => {
                    rect = None;
                }
                b"n" | b"f" | b"f*" | b"F" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" => {
                    rect = None;
                    if capture {
                        if matches!(op, b"s" | b"b" | b"b*") {
                            if let (Some(a), Some(b)) = (current, origin) {
                                segment(a, b, &mut path_rules);
                            }
                        }
                        if matches!(op, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*") {
                            let remaining = 2048usize.saturating_sub(out.rules.len());
                            out.rules.extend(path_rules.iter().take(remaining).copied());
                        }
                        path_rules.clear();
                        current = None;
                        origin = None;
                    }
                }
                b"[" | b"]" => continue,
                b"q" => {
                    if stack.len() > 512 {
                        return Err("stack");
                    };
                    stack.push(st.clone())
                }
                b"Q" => {
                    if let Some(s) = stack.pop() {
                        st = s
                    } else {
                        out.uncertain = true
                    }
                }
                b"cm" => st.ctm = st.ctm.mul(matrix(&args)?),
                b"BT" => {
                    st.tm = M::ID;
                    st.line = M::ID;
                    position_lost = false;
                    line_lost = false;
                    in_text = true;
                }
                b"ET" => {
                    in_text = false;
                }
                b"Tm" => {
                    st.tm = matrix(&args)?;
                    st.line = st.tm;
                    position_lost = false;
                    line_lost = false;
                }
                b"Td" | b"TD" => {
                    let y = number(1)?;
                    if op == b"TD" {
                        st.leading = -y
                    };
                    st.move_line(number(0)?, y);
                    position_lost = line_lost;
                }
                b"T*" => {
                    st.move_line(0., -st.leading);
                    position_lost = line_lost;
                }
                b"TL" => st.leading = number(0)?,
                b"Ts" => st.rise = number(0)?,
                b"Tc" => st.spacing = number(0)?,
                b"Tw" => st.word = number(0)?,
                b"Tz" => st.scale = number(0)? / 100.,
                b"Tr" => st.mode = number(0)? as i32,
                b"Tf" => {
                    let Some(&T::Name(name)) = args.first() else {
                        return Err("font name");
                    };
                    st.size = number(1)?;
                    if let Some(f) = local.get(name) {
                        st.font = Some(f.clone())
                    } else {
                        let Some(d) =
                            res.get_font(Name::new(name), Box::new(|_| None), Box::new(Some))
                        else {
                            out.uncertain = true;
                            if self.recover {
                                out.error.get_or_insert("font dictionary");
                            }
                            out.pen = None;
                            args.clear();
                            continue;
                        };
                        let f = if let Some(id) = d.obj_id() {
                            self.fonts
                                .entry(id)
                                .or_insert_with(|| Arc::new(Font::load(d)))
                                .clone()
                        } else {
                            Arc::new(Font::load(d))
                        };
                        local.insert(name, f.clone());
                        st.font = Some(f);
                    }
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    // Tj consumes one string. Some producers leave extra operands.
                    let mut start = if op == b"Tj" {
                        args.len().saturating_sub(1)
                    } else {
                        0
                    };
                    if op == b"\"" {
                        st.word = number(0)?;
                        st.spacing = number(1)?;
                        start = 2
                    }
                    if op == b"'" || op == b"\"" {
                        st.move_line(0., -st.leading);
                        position_lost = line_lost;
                    }
                    if self.recover && (st.font.is_none() || position_lost) {
                        out.uncertain = true;
                        out.error.get_or_insert("unresolved text position or font");
                        out.pen = None;
                        position_lost = true;
                        args.clear();
                        continue;
                    }
                    // A TJ array can split a marked span at kerning adjustments.
                    // If its entire visible suffix matches, emit the inserted prefix
                    // at the preceding pen before the first glyph starts a new line.
                    if !marks.is_empty() && matches!(op, b"TJ" | b"Tj") && out.pen.is_some() {
                        if let Some(Some((initial, value))) = marks.last_mut() {
                            if value.len() == *initial && !value.is_empty() {
                                if let Some(font) = st.font.as_ref().filter(|f| !f.wide && !f.gbk) {
                                    let mut suffix = value.len();
                                    for arg in args.iter().rev() {
                                        if let T::Str(bytes) = arg {
                                            for byte in bytes.iter().rev() {
                                                let glyph = &font.low[*byte as usize].0;
                                                if glyph.is_empty()
                                                    || !value[..suffix].ends_with(glyph)
                                                {
                                                    suffix = 0;
                                                    break;
                                                }
                                                suffix -= glyph.len();
                                            }
                                        }
                                        if suffix == 0 {
                                            break;
                                        }
                                    }
                                    if suffix > 0
                                        && suffix < value.len()
                                        && !value[..suffix].trim().is_empty()
                                        && !value[suffix..].trim().is_empty()
                                        && value[..suffix].ends_with(' ')
                                        && value.ends_with(' ')
                                    {
                                        if let Some(last) = out.runs.last_mut() {
                                            last.text.push_str(&value[..suffix]);
                                            value.drain(..suffix);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    for arg in &args[start..] {
                        match arg {
                            T::Str(s) => st.show(
                                s,
                                out,
                                marks
                                    .iter_mut()
                                    .rev()
                                    .find_map(Option::as_mut)
                                    .map(|pair| &mut pair.1),
                            )?,
                            T::Num(v) => {
                                if st.font.as_ref().is_some_and(|f| f.vertical) {
                                    st.tm.shift(0., -v * st.size / 1000.)
                                } else {
                                    st.tm.shift(-v * st.size * st.scale / 1000., 0.)
                                }
                            }
                            _ => out.uncertain = true,
                        }
                    }
                }
                b"Do" => {
                    let Some(&T::Name(name)) = args.first() else {
                        return Err("xobject name");
                    };
                    let Some(obj): Option<Stream> =
                        res.get_x_object(Name::new(name), Box::new(|_| None), Box::new(Some))
                    else {
                        out.uncertain = true;
                        args.clear();
                        continue;
                    };
                    let d = obj.dict();
                    if d.get::<Name>(b"Subtype".as_slice())
                        .is_some_and(|n| n.as_str() == "Image")
                    {
                        out.image_count += 1;
                    }
                    if d.get::<Name>(b"Subtype".as_slice())
                        .is_some_and(|n| n.as_str() == "Form")
                    {
                        let mut child = st.clone();
                        if let Some(m) = d.get::<Array>(b"Matrix".as_slice()) {
                            let v: Vec<_> = m.iter::<f32>().map(T::Num).collect();
                            child.ctm = child.ctm.mul(matrix(&v)?)
                        }
                        if let Some(bbox) = d.get::<Array>(b"BBox".as_slice()) {
                            let b: Vec<_> = bbox.iter::<f32>().take(4).collect();
                            if let [x0, y0, x1, y1] = b[..] {
                                let mut lo = child.ctm;
                                lo.shift(x0, y0);
                                let mut hi = child.ctm;
                                hi.shift(x1, y1);
                                let c = &mut child.clip;
                                if (child.ctm.0[1].abs() < 1e-6 && child.ctm.0[2].abs() < 1e-6)
                                    || (child.ctm.0[0].abs() < 1e-6 && child.ctm.0[3].abs() < 1e-6)
                                {
                                    *c = [
                                        c[0].max(lo.0[4].min(hi.0[4])),
                                        c[1].max(lo.0[5].min(hi.0[5])),
                                        c[2].min(lo.0[4].max(hi.0[4])),
                                        c[3].min(lo.0[5].max(hi.0[5])),
                                    ];
                                }
                            }
                        }
                        let resources = d
                            .get::<Dict>(b"Resources".as_slice())
                            .map(|r| Resources::from_parent(r, res.clone()));
                        let buf = match self.forms.get(&obj.obj_id()) {
                            Some(v) => v.clone(),
                            None => {
                                let mut raw = match obj.decoded() {
                                    Ok(raw) => raw,
                                    Err(_) if self.recover => {
                                        out.uncertain = true;
                                        out.error.get_or_insert("form decode");
                                        out.pen = None;
                                        args.clear();
                                        continue;
                                    }
                                    Err(_) => return Err("form decode"),
                                };
                                // A Form with neither a text object nor nested XObjects cannot emit text.
                                if memchr::memmem::find(&raw, b"BT").is_none()
                                    && memchr::memmem::find(&raw, b"Do").is_none()
                                {
                                    raw = Vec::new();
                                }
                                let v = Arc::new(raw);
                                if v.capacity() <= 512 * 1024 {
                                    self.forms.insert(obj.obj_id(), v.clone());
                                }
                                v
                            }
                        };
                        if !buf.is_empty() && !self.active.contains(&obj.obj_id()) {
                            self.active.push(obj.obj_id());
                            let result = self.run(
                                &buf,
                                resources.as_ref().unwrap_or(res),
                                child,
                                out,
                                depth + 1,
                            );
                            self.active.pop();
                            if let Err(error) = result {
                                if !self.recover {
                                    return Err(error);
                                }
                                // A Form has isolated graphics state. Later parent content
                                // is still interpretable even if this child cannot be decoded.
                                out.uncertain = true;
                                out.error.get_or_insert(error);
                                out.pen = None;
                            }
                        }
                    }
                }
                b"BI" => {
                    l.skip_image()?;
                    out.image_count += 1;
                }
                _ => {}
            }
            args.clear()
        }
        Ok(())
    }
}
/// Parses one file, using a document-local font and form cache.
pub fn parse(data: Vec<u8>) -> Res<Vec<Page>> {
    parse_map(data, |page| page)
}
pub fn parse_map<T>(data: Vec<u8>, convert: impl FnMut(Page) -> T) -> Res<Vec<T>> {
    parse_map_layout(data, true, convert)
}
pub fn parse_map_layout<T>(
    data: Vec<u8>,
    layout: bool,
    convert: impl FnMut(Page) -> T,
) -> Res<Vec<T>> {
    let mut pages = Vec::new();
    let mut convert = convert;
    visit_source(Arc::new(data), false, layout, |page| {
        pages.push(convert(page));
        Ok(())
    })?;
    Ok(pages)
}
/// The caller must ensure the file is not modified or truncated during extraction.
pub unsafe fn parse_file_map<T>(
    file: &std::fs::File,
    convert: impl FnMut(Page) -> T,
) -> Res<Vec<T>> {
    unsafe { parse_file_map_layout(file, true, convert) }
}
pub unsafe fn parse_file_map_layout<T>(
    file: &std::fs::File,
    layout: bool,
    mut convert: impl FnMut(Page) -> T,
) -> Res<Vec<T>> {
    let mut pages = Vec::new();
    unsafe {
        visit_file_map_options(file, false, layout, |page| {
            pages.push(convert(page));
            Ok(())
        })
    }?;
    Ok(pages)
}
/// Stream pages without retaining earlier text or geometry. The input must remain unchanged.
pub unsafe fn visit_file_map(file: &std::fs::File, visit: impl FnMut(Page) -> Res<()>) -> Res<()> {
    unsafe { visit_file_map_policy(file, false, visit) }
}
/// Recovery retains partially extracted pages with an explicit error, never silently
/// reports a failed page as valid. The file must remain unchanged.
pub unsafe fn visit_file_map_policy(
    file: &std::fs::File,
    recover: bool,
    visit: impl FnMut(Page) -> Res<()>,
) -> Res<()> {
    unsafe { visit_file_map_options(file, recover, true, visit) }
}
pub unsafe fn visit_file_map_options(
    file: &std::fs::File,
    recover: bool,
    layout: bool,
    mut visit: impl FnMut(Page) -> Res<()>,
) -> Res<()> {
    let mapping =
        Arc::new(unsafe { memmap2::MmapOptions::new().map(file) }.map_err(|_| "file map")?);
    let mut pages = 0usize;
    visit_source(mapping.clone(), recover, layout, |page| {
        visit(page)?;
        pages += 1;
        #[cfg(unix)]
        if pages % 6 == 0 && mapping.len() > 4 * 1024 * 1024 {
            let _ = unsafe { mapping.unchecked_advise(memmap2::UncheckedAdvice::DontNeed) };
        }
        Ok(())
    })
}
pub fn visit_owned(data: Vec<u8>, visit: impl FnMut(Page) -> Res<()>) -> Res<()> {
    visit_source(Arc::new(data), false, true, visit)
}
pub fn visit_owned_policy(
    data: Vec<u8>,
    recover: bool,
    visit: impl FnMut(Page) -> Res<()>,
) -> Res<()> {
    visit_source(Arc::new(data), recover, true, visit)
}
pub fn visit_owned_options(
    data: Vec<u8>,
    recover: bool,
    layout: bool,
    visit: impl FnMut(Page) -> Res<()>,
) -> Res<()> {
    visit_source(Arc::new(data), recover, layout, visit)
}
fn visit_source(
    data: hayro_syntax::PdfData,
    recover: bool,
    layout: bool,
    mut visit: impl FnMut(Page) -> Res<()>,
) -> Res<()> {
    let mut rebuilt = false;
    let pdf = match Pdf::new(data.clone()) {
        Ok(pdf) => pdf,
        Err(_) => {
            let mut recovered = match lopdf::Document::load_mem(data.as_ref().as_ref()) {
                Ok(d) => d,
                Err(_) if recover => {
                    let d = lopdf::Document::load_mem_repair(data.as_ref().as_ref())
                        .map_err(|_| "PDF parse")?;
                    rebuilt = true;
                    d
                }
                Err(_) => return Err("PDF parse"),
            };
            if recovered.trailer.get(b"Encrypt").is_ok() {
                // lopdf has already decoded the objects iff normal empty-password authentication succeeded.
                if recovered.encryption_state.is_none() {
                    return Err("password required");
                }
                recovered.trailer.remove(b"Encrypt");
            }
            let mut bytes = Vec::new();
            recovered.save_to(&mut bytes).map_err(|_| "PDF recovery")?;
            Pdf::new(Arc::new(bytes)).map_err(|_| "recovered PDF parse")?
        }
    };
    let mut cache = Cache {
        recover,
        capture_rules: layout,
        ..Cache::default()
    };
    let tree = tagged::parent_tree(&pdf);
    for p in pdf.pages().iter() {
        cache.work = 0;
        // Weight limits prevent a few huge resources defeating entry limits.
        if cache.forms.len() > 32
            || cache.forms.values().map(|v| v.capacity()).sum::<usize>() > 2 * 1024 * 1024
        {
            cache.forms.clear();
        }
        if cache.fonts.len() > 16
            || cache
                .fonts
                .values()
                .map(|f| {
                    f.map.capacity() * 48
                        + f.widths.capacity() * 16
                        + f.low.capacity() * 32
                        + f.vertical_metrics.capacity() * 24
                })
                .sum::<usize>()
                > 2 * 1024 * 1024
        {
            cache.fonts.clear();
        }
        cache.replacements = tagged::replacements(p.raw(), tree.as_ref());
        let (mut width, mut height) = p.render_dimensions();
        let mut ctm = M(p.initial_transform(true).as_coeffs().map(|x| x as f32));
        // Some producers emit reversed MediaBox corners. Normalize the rectangle
        // instead of allowing the parser's default A4 fallback to clip the page.
        if let Some([x0, y0, x1, y1]) = dict_rect(p.raw(), b"MediaBox") {
            if (x0 > x1 || y0 > y1) && p.raw().get::<f32>(b"Rotate".as_slice()).unwrap_or(0.) == 0.
            {
                let media = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
                let crop = dict_rect(p.raw(), b"CropBox")
                    .map(|[a, b, c, d]| [a.min(c), b.min(d), a.max(c), b.max(d)])
                    .unwrap_or(media);
                let [l, b, r, t] = intersect(media, crop);
                if r > l && t > b && [l, b, r, t].iter().all(|v| v.is_finite()) {
                    width = r - l;
                    height = t - b;
                    ctm = M([1., 0., 0., -1., -l, t]);
                }
            }
        }
        let mut out = Page {
            width,
            height,
            uncertain: rebuilt,
            error: if rebuilt {
                Some("document xref reconstructed")
            } else {
                None
            },
            ..Page::default()
        };
        let state = State {
            ctm,
            tm: M::ID,
            line: M::ID,
            size: 1.,
            font: None,
            leading: 0.,
            scale: 1.,
            word: 0.,
            spacing: 0.,
            rise: 0.,
            mode: 0,
            clip: [0., 0., width, height],
            choice_clip: false,
            appearance: false,
        };
        let contents_result = (|| -> Res<()> {
            if let Some(stream) = p.raw().get::<Stream>(b"Contents".as_slice()) {
                let bytes = stream.decoded().map_err(|_| "stream decode")?;
                cache.run(&bytes, p.resources(), state.clone(), &mut out, 0)?
            } else if let Some(array) = p.raw().get::<Array>(b"Contents".as_slice()) {
                let mut bytes = Vec::new();
                for stream in array.iter::<Stream>() {
                    if let Ok(decoded) = stream.decoded() {
                        bytes.extend(decoded);
                        bytes.push(b' ');
                    } else {
                        out.uncertain = true;
                        if recover {
                            out.error = Some("stream decode");
                        }
                    }
                }
                cache.run(&bytes, p.resources(), state.clone(), &mut out, 0)?
            } else if p.raw().contains_key(b"Contents".as_slice()) {
                return Err("stream decode");
            }
            Ok(())
        })();
        if let Err(error) = contents_result {
            if !recover {
                return Err(error);
            }
            out.error = Some(error);
            out.uncertain = true;
            out.pen = None;
            cache.active.clear();
            cache.forms.clear();
            cache.fonts.clear();
        }
        // Match the visible placeholder generated for a blank signature widget.
        if let Some(items) = p.raw().get::<Array>(b"Annots".as_slice()) {
            for ann in items.iter::<Dict>() {
                if ann.get::<f32>(b"F".as_slice()).unwrap_or(0.) as u32 & 35 != 0 {
                    continue;
                }
                if ann
                    .get::<Name>(b"Subtype".as_slice())
                    .is_some_and(|v| v.as_str() == "Widget")
                {
                    // Structured metadata comes from the actual field dictionary,
                    // independent of whether the producer provided an appearance.
                    let mut field = ann.clone();
                    let mut name = Vec::new();
                    let mut kind = None;
                    let mut value = None;
                    let mut flags = None;
                    for _ in 0..16 {
                        if let Some(t) = field.get::<hayro_syntax::object::String>(b"T".as_slice())
                        {
                            name.push(tagged::decode(&t.get()));
                        }
                        if kind.is_none() {
                            kind = field
                                .get::<Name>(b"FT".as_slice())
                                .map(|v| v.as_str().to_owned());
                        }
                        if flags.is_none() {
                            flags = field.get::<f32>(b"Ff".as_slice()).map(|v| v as u32);
                        }
                        if value.is_none() {
                            value = field
                                .get::<hayro_syntax::object::String>(b"V".as_slice())
                                .map(|v| tagged::decode(&v.get()))
                                .or_else(|| {
                                    field
                                        .get::<Name>(b"V".as_slice())
                                        .map(|v| v.as_str().to_owned())
                                });
                        }
                        let Some(parent) = field.get::<Dict>(b"Parent".as_slice()) else {
                            break;
                        };
                        field = parent;
                    }
                    if let Some(rect) = dict_rect(&ann, b"Rect") {
                        name.reverse();
                        let flags = flags.unwrap_or(0);
                        out.fields.push(Field {
                            name: name.join("."),
                            kind: kind.unwrap_or_default(),
                            value: if flags & 8192 != 0 {
                                String::new()
                            } else {
                                value.unwrap_or_default()
                            },
                            rect: ctm.bounds(rect),
                            flags,
                        });
                        if !ann.contains_key(b"AP".as_slice()) && ctm.0[0].abs() > ctm.0[1].abs() {
                            synthesize_widget(&ann, &mut out);
                        }
                    }
                }
                if let Some(ap) = appearance(&ann) {
                    if let Ok(raw) = ap.decoded() {
                        if memchr::memmem::find(&raw, b"BT").is_some()
                            || memchr::memmem::find(&raw, b"Do").is_some()
                        {
                            let resources = ap
                                .dict()
                                .get::<Dict>(b"Resources".as_slice())
                                .map(|r| Resources::from_parent(r, p.resources().clone()));
                            let mut local = state.clone();
                            local.appearance = ann
                                .get::<Name>(b"FT".as_slice())
                                .is_some_and(|n| n.as_str() == "Tx")
                                && ap.dict().contains_key(b"OC".as_slice())
                                || ann
                                    .get::<Name>(b"Subtype".as_slice())
                                    .is_some_and(|n| n.as_str() == "Stamp");
                            local.choice_clip = ann
                                .get::<Name>(b"FT".as_slice())
                                .is_some_and(|v| v.as_str() == "Ch");
                            if let Some((transform, bounds)) =
                                appearance_transform(&ann, &ap.dict(), state.ctm)
                            {
                                local.ctm = transform;
                                local.clip = intersect(state.clip, bounds);
                            } else {
                                out.uncertain = true;
                                continue;
                            }
                            let mut appearance = Page::default();
                            if cache
                                .run(
                                    &raw,
                                    resources.as_ref().unwrap_or(p.resources()),
                                    local,
                                    &mut appearance,
                                    1,
                                )
                                .is_ok()
                            {
                                out.uncertain |= appearance.uncertain;
                                if let Some(e) = appearance.error {
                                    out.error.get_or_insert(e);
                                }
                                out.image_count += appearance.image_count;
                                if ann.get::<f32>(b"Ff".as_slice()).unwrap_or(0.) as u32 & 4096 != 0
                                {
                                    for r in &mut appearance.runs {
                                        if r.text.starts_with('\t') {
                                            r.text.remove(0);
                                        }
                                    }
                                }
                                if ann
                                    .get::<Name>(b"FT".as_slice())
                                    .is_some_and(|n| n.as_str() == "Tx")
                                {
                                    if let (Some(prev), Some(first)) =
                                        (out.runs.last_mut(), appearance.runs.first_mut())
                                    {
                                        if (prev.y - first.y).abs() < 0.8 * first.em
                                            && (prev.end - first.x).abs() < 0.8 * first.em
                                            && first.em > prev.em * 2.
                                        {
                                            prev.text.push_str(&first.text);
                                            prev.end = first.end;
                                            appearance.runs.remove(0);
                                        }
                                    }
                                }
                                out.runs.extend(appearance.runs);
                            } else {
                                out.uncertain = true;
                            }
                        }
                    }
                }

                if ann
                    .get::<Name>(b"Subtype".as_slice())
                    .is_some_and(|v| v.as_str() == "Widget")
                    && ann
                        .get::<Name>(b"FT".as_slice())
                        .is_some_and(|v| v.as_str() == "Sig")
                    && !ann.contains_key(b"V".as_slice())
                    && ann.get::<f32>(b"F".as_slice()).unwrap_or(0.) as u32 & 35 == 0
                    && ann
                        .get::<Dict>(b"AP".as_slice())
                        .and_then(|d| d.get::<Stream>(b"N".as_slice()))
                        .is_none_or(|s| s.decoded().is_ok_and(|b| lex::blank_stream(&b)))
                {
                    let r: Vec<_> = ann
                        .get::<Array>(b"Rect".as_slice())
                        .into_iter()
                        .flat_map(|a| a.iter::<f32>())
                        .take(4)
                        .collect();
                    if let [x, y, x1, y1] = r[..] {
                        out.runs.push(Run {
                            x,
                            y: height - y,
                            end: x1,
                            end_y: height - y,
                            em: (y1 - y).abs(),
                            text: "SIGN".into(),
                        });
                    }
                }
            }
        }
        for r in &mut out.runs {
            if !r.text.is_ascii() && r.text.chars().any(arabic) {
                reorder_arabic(&mut r.text);
            }
        }
        visit(out)?;
    }
    Ok(())
}
mod ffi;

#[cfg(test)]
mod geometry_tests {
    use super::*;
    #[test]
    fn rotated_box_uses_four_corners() {
        let m = M([1., 1., -1., 1., 0., 0.]);
        assert_eq!(m.bounds([0., 0., 10., 10.]), [-10., 0., 10., 20.]);
    }
}

#[test]
fn classic_xref_repair_is_bounded_and_rejects_ambiguous_trailer() {
    use lopdf::{dictionary, Document, Object};
    let mut d = Document::with_version("1.4");
    let pages = d.new_object_id();
    let page = d.add_object(
        dictionary! {"Type"=>"Page","Parent"=>Object::Reference(pages),
        "MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()]},
    );
    d.objects.insert(
        pages,
        Object::Dictionary(
            dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1},
        ),
    );
    let catalog = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>Object::Reference(pages)});
    d.trailer.set("Root", Object::Reference(catalog));
    d.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    let end = memchr::memmem::rfind(&b, b"startxref").unwrap();
    b.truncate(end);
    let repaired = Document::load_mem_repair(&b).unwrap();
    assert_eq!(repaired.get_pages().len(), 1);
    b.extend_from_slice(b"\ntrailer\n<< /Root 1 0 R >>\n");
    assert!(Document::load_mem_repair(&b).is_err());
}

fn arabic(c: char) -> bool {
    matches!(c as u32,0x61b|0x620..=0x64a|0x671..=0x6d4|0xfb50..=0xfdff|0xfe70..=0xfefc)
}
fn reorder_arabic(text: &mut String) {
    // A line of shaped presentation forms is visual order. Keep leading punctuation anchored.
    if text
        .chars()
        .any(|c| matches!(c as u32,0xfb50..=0xfdff|0xfe70..=0xfefc))
        && text
            .chars()
            .all(|c| arabic(c) || matches!(c, ' ' | '.' | '،' | 'ً'))
    {
        if let Some(i) = text.find(arabic) {
            let reversed: String = text[i..].chars().rev().collect();
            text.replace_range(i.., &reversed);
        }
        return;
    }
    if text.chars().any(|c| matches!(c as u32, 0x64b..=0x65f)) {
        return;
    }
    // Explicitly spaced visual runs include trailing neutral characters.
    // Reverse them together while preserving the preceding Latin prefix.
    if text.ends_with(' ') && !text.contains('\u{200c}') && !text.contains('\u{200f}') {
        let mut result = String::with_capacity(text.len());
        let mut it = text.char_indices().peekable();
        while let Some((i, c)) = it.next() {
            if !arabic(c) {
                result.push(c);
                continue;
            }
            while it
                .peek()
                .is_some_and(|(_, v)| arabic(*v) || matches!(v, ' ' | '“' | '”' | '’'))
            {
                it.next();
            }
            let end = it.peek().map(|p| p.0).unwrap_or(text.len());
            result.extend(text[i..end].chars().rev());
        }
        *text = result;
        return;
    }
    let mut out = String::with_capacity(text.len());
    let mut start = None;
    for (i, c) in text.char_indices() {
        if arabic(c) {
            start.get_or_insert(i);
        } else {
            if let Some(j) = start.take() {
                out.extend(text[j..i].chars().rev());
            }
            out.push(c);
        }
    }
    if let Some(j) = start {
        out.extend(text[j..].chars().rev());
    }
    *text = out;
}

#[cfg(test)]
mod parity17 {
    use super::*;
    #[test]
    fn visual_words_keep_separators() {
        let mut s = String::from("یلحم  ؛نادهاز\n۔ےہ");
        reorder_arabic(&mut s);
        assert_eq!(s, "محلی  زاهدان؛\nہے۔");
    }
    #[test]
    fn preserve_vocalized_text() {
        let mut s = String::from("حَبيبي habibi");
        reorder_arabic(&mut s);
        assert_eq!(s, "حَبيبي habibi");
    }
}

// Approximate the default appearance of visible text and choice controls
// lacking an appearance stream. Retain uncertainty for synthesized geometry.
fn synthesize_widget(ann: &Dict, page: &mut Page) {
    let Some(f) = page.fields.last() else { return };
    if f.flags & 8192 != 0 || !matches!(f.kind.as_str(), "Tx" | "Ch") {
        return;
    }
    let [l, top, r, bottom] = f.rect;
    if r <= l + 4. || bottom <= top + 4. {
        return;
    }
    let da = ann
        .get::<hayro_syntax::object::String>(b"DA".as_slice())
        .map(|s| tagged::decode(&s.get()))
        .unwrap_or_default();
    let em = da
        .split_once("Tf")
        .and_then(|(s, _)| s.split_whitespace().last()?.parse::<f32>().ok())
        .filter(|n| *n > 0. && n.is_finite())
        .unwrap_or(7.);
    let list = f.kind == "Ch" && f.flags & 131072 == 0;
    let comb = f.kind == "Tx" && f.flags & 16777216 != 0;
    let count = ann.get::<f32>(b"MaxLen".as_slice()).unwrap_or(1.).max(1.);
    let mut lines = Vec::new();
    if list {
        if let Some(opts) = ann.get::<Array>(b"Opt".as_slice()) {
            let start = ann.get::<f32>(b"TI".as_slice()).unwrap_or(0.) as usize;
            lines.extend(
                opts.iter::<hayro_syntax::object::String>()
                    .skip(start)
                    .take(4096)
                    .map(|o| tagged::decode(&o.get())),
            );
        }
    } else if comb {
        lines.extend(f.value.chars().take(count as usize).map(|c| c.to_string()));
    } else {
        lines.extend(f.value.lines().map(str::to_owned));
    }
    let align = ann.get::<f32>(b"Q".as_slice()).unwrap_or(0.) as u32;
    for (i, text) in lines.into_iter().enumerate() {
        let y = if list || f.flags & 4096 != 0 {
            top + 2. + em * (0.95 + i as f32 * 1.116)
        } else {
            (top + bottom) * 0.5 + 0.3 * em
        };
        if y > bottom + 0.5 * em {
            break;
        }
        if text.is_empty() {
            continue;
        }
        let width = (text.chars().count() as f32 * em * 0.5).min(r - l - 4.);
        let x = if comb {
            l + (i as f32 + 0.5) * (r - l) / count - width / 2.
        } else {
            match align {
                1 => (l + r - width) * 0.5,
                2 => r - 2. - width,
                _ => l + 2.,
            }
        };
        page.runs.push(Run {
            x,
            y,
            end: x + width,
            end_y: y,
            em,
            text,
        });
        page.uncertain = true;
    }
}
