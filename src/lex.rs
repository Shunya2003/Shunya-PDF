//! Borrow ordinary tokens. Unescaped, hex and octal strings share one page arena.
use bumpalo::Bump;
use memchr::{memchr, memchr2, memchr3};
#[derive(Clone, Copy, Debug)]
pub enum T<'a> {
    Num(f32),
    Name(&'a [u8]),
    Str(&'a [u8]),
    Op(&'a [u8]),
}
impl T<'_> {
    pub fn num(&self) -> Option<f32> {
        if let Self::Num(v) = self {
            Some(*v)
        } else {
            None
        }
    }
}
pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub arena: &'a Bump,
}
fn sep(b: u8) -> bool {
    const SEP: [bool; 256] = {
        let mut t = [false; 256];
        let mut i = 0;
        while i < 256 {
            t[i] = matches!(
                i,
                0..=32 | 37 | 40 | 41 | 47 | 60 | 62 | 91 | 93 | 123 | 125
            );
            i += 1;
        }
        t
    };
    SEP[b as usize]
}
fn digit(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|x| x as u8)
}
impl<'a> Lexer<'a> {
    pub fn next(&mut self) -> Result<Option<T<'a>>, &'static str> {
        let mut d = self.data;
        loop {
            while d.first().is_some_and(|x| *x <= 32) {
                d = &d[1..]
            }
            if d.is_empty() {
                self.data = d;
                return Ok(None);
            }
            if d[0] != b'%' {
                break;
            }
            d = &d[memchr2(10, 13, d).unwrap_or(d.len())..];
        }
        let mut i = 1;
        let v = match d[0] {
            b'(' => {
                let mut depth = 1usize;
                let mut start = 1;
                let mut tmp = Vec::new();
                loop {
                    i += memchr3(b'(', b')', b'\\', &d[i..]).ok_or("string")?;
                    match d[i] {
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {
                            tmp.extend_from_slice(&d[start..i]);
                            i += 1;
                            let b = *d.get(i).ok_or("escape")?;
                            match b {
                                b'0'..=b'7' => {
                                    let mut n = b - 48;
                                    for _ in 0..2 {
                                        if let Some(&b @ b'0'..=b'7') = d.get(i + 1) {
                                            i += 1;
                                            n = (n << 3) | (b - 48)
                                        } else {
                                            break;
                                        }
                                    }
                                    tmp.push(n)
                                }
                                13 => {
                                    if d.get(i + 1) == Some(&10) {
                                        i += 1
                                    }
                                }
                                10 => {}
                                _ => tmp.push(match b {
                                    b'n' => 10,
                                    b'r' => 13,
                                    b'b' => 8,
                                    b'f' => 12,
                                    b't' => 9,
                                    _ => b,
                                }),
                            }
                            start = i + 1;
                        }
                    }
                    i += 1;
                }
                let text = if start == 1 {
                    &d[1..i]
                } else {
                    tmp.extend_from_slice(&d[start..i]);
                    self.arena.alloc_slice_copy(&tmp)
                };
                i += 1;
                T::Str(text)
            }
            b'<' if d.get(1) != Some(&b'<') => {
                let (end, advance) = match memchr(b'>', d) {
                    Some(pos) => (pos, pos + 1),
                    None => (d.len(), d.len()),
                };
                let out = self.arena.alloc_slice_fill_copy(end.div_ceil(2), 0u8);
                let mut n = 0;
                for &b in &d[1..end] {
                    if b > 32 {
                        let Some(v) = digit(b) else {
                            self.data = &d[advance..];
                            return Err("hex digit");
                        };
                        out[n / 2] |= if n % 2 == 0 { v << 4 } else { v };
                        n += 1
                    }
                }
                i = advance;
                T::Str(&out[..n.div_ceil(2)])
            }
            b'<' | b'>' if d.get(1) == Some(&d[0]) => {
                i = 2;
                T::Op(&d[..2])
            }
            b'/' => {
                while i < d.len() && !sep(d[i]) {
                    i += 1
                }
                let name = &d[1..i];
                // Decode PDF name escapes before resource and property lookup.
                if memchr(b'#', name).is_some() {
                    let mut decoded = Vec::with_capacity(name.len());
                    let mut j = 0;
                    while j < name.len() {
                        if name[j] == b'#' {
                            if let (Some(a), Some(b)) = (
                                name.get(j + 1).and_then(|v| digit(*v)),
                                name.get(j + 2).and_then(|v| digit(*v)),
                            ) {
                                decoded.push(a << 4 | b);
                                j += 3;
                                continue;
                            }
                        }
                        decoded.push(name[j]);
                        j += 1;
                    }
                    T::Name(self.arena.alloc_slice_copy(&decoded))
                } else {
                    T::Name(name)
                }
            }
            _ => {
                if !sep(d[0]) {
                    while i < d.len() && !sep(d[i]) {
                        i += 1
                    }
                }
                let w = &d[..i];
                if matches!(d[0], b'0'..=b'9' | b'.' | b'-' | b'+') {
                    let n = decimal(w).or_else(|| {
                        // Recover malformed real-world numbers like "--5" or "1.2.3".
                        let trimmed = if w.starts_with(b"--") || w.starts_with(b"++") {
                            &w[1..]
                        } else if let Some(first_dot) = memchr(b'.', w) {
                            if let Some(rel_second) = memchr(b'.', &w[first_dot + 1..]) {
                                &w[..first_dot + 1 + rel_second]
                            } else {
                                w
                            }
                        } else {
                            w
                        };
                        if trimmed.is_empty() {
                            None
                        } else {
                            decimal(trimmed)
                        }
                    });
                    let Some(n) = n else {
                        self.data = &d[i..];
                        return Err("number");
                    };
                    T::Num(n)
                } else {
                    T::Op(w)
                }
            }
        };
        self.data = &d[i..];
        Ok(Some(v))
    }
}

impl Lexer<'_> {
    /// Skip raw inline image data by exact row size. Do not scan binary data for EI.
    pub fn skip_image(&mut self) -> Result<(), &'static str> {
        let (mut width, mut height, mut bits, mut channels) = (0usize, 0usize, 8usize, 0usize);
        let mut mask = false;
        let mut filtered = false;
        loop {
            let key = match self.next()? {
                Some(T::Op(b"ID")) => break,
                Some(T::Name(key)) => key,
                _ => return Err("inline dictionary"),
            };
            let value = self.next()?.ok_or("inline value")?;
            if matches!(value, T::Op(b"[" | b"<<")) {
                let mut depth = 1usize;
                while depth > 0 {
                    match self.next()?.ok_or("inline array")? {
                        T::Op(b"[" | b"<<") => depth += 1,
                        T::Op(b"]" | b">>") => depth -= 1,
                        _ => {}
                    }
                }
            }
            match key {
                b"W" | b"Width" => width = value.num().ok_or("width")? as usize,
                b"H" | b"Height" => height = value.num().ok_or("height")? as usize,
                b"IM" | b"ImageMask" => mask = matches!(value, T::Op(b"true")),
                b"BPC" | b"BitsPerComponent" => bits = value.num().ok_or("depth")? as usize,
                b"CS" | b"ColorSpace" => {
                    channels = match value {
                        T::Name(b"G" | b"DeviceGray") => 1,
                        T::Name(b"RGB" | b"DeviceRGB") => 3,
                        T::Name(b"CMYK" | b"DeviceCMYK") => 4,
                        _ => 0,
                    }
                }
                b"F" | b"Filter" => filtered = true,
                _ => {}
            }
        }
        if mask {
            channels = 1;
            bits = 1
        }
        if filtered {
            // EI must be delimited on both sides and followed by plausible content.
            for i in memchr::memmem::find_iter(self.data, b"EI") {
                if i > 0
                    && self.data[i - 1] <= 32
                    && self.data.get(i + 2).is_none_or(|c| *c <= 32)
                    && self.data[i + 2..]
                        .iter()
                        .take(8)
                        .all(|b| *b <= 126 && (*b >= 32 || b.is_ascii_whitespace() || *b == 0))
                {
                    self.data = &self.data[i + 2..];
                    return Ok(());
                }
            }
            return Err("inline terminator");
        }
        if width == 0 || height == 0 || channels == 0 || !matches!(bits, 1 | 2 | 4 | 8 | 16) {
            return Err("image size");
        }
        let n = width
            .checked_mul(channels * bits)
            .and_then(|v| v.div_ceil(8).checked_mul(height))
            .ok_or("image overflow")?;
        let pad = if self.data.starts_with(b"\r\n") { 2 } else { 1 };
        self.data = self
            .data
            .get(pad..)
            .and_then(|s| s.get(n..))
            .ok_or("truncated inline image")?;
        if !matches!(self.next()?, Some(T::Op(b"EI"))) {
            return Err("inline terminator");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strings() {
        let bump = Bump::new();
        let mut l = Lexer {
            arena: &bump,
            data: br"(a\050b\051\n(c)) <6f6> [22]",
        };
        assert!(matches!(l.next(), Ok(Some(T::Str(b"a(b)\n(c)")))));
        assert!(matches!(l.next(), Ok(Some(T::Str(b"o`")))));
    }
    #[test]
    fn broken_image() {
        let a = Bump::new();
        let mut l = Lexer {
            arena: &a,
            data: b"/IM true /W 12 /H 9 ID x EI",
        };
        assert!(l.skip_image().is_err());
    }
}

/// PDF comments are trivia, so a comment-only appearance has no painted content.
pub fn blank_stream(data: &[u8]) -> bool {
    let arena = Bump::new();
    matches!(
        (Lexer {
            data,
            arena: &arena
        })
        .next(),
        Ok(None)
    )
}
#[test]
fn empty_appearance() {
    assert!(blank_stream(b" % comment\r\n\t%more"));
    assert!(!blank_stream(b"% header\nBT (signed) Tj ET"));
}

// Up to seven decimal digits, the integer and divisor are exact in f32.
#[inline]
fn decimal(w: &[u8]) -> Option<f32> {
    let neg = w[0] == b'-';
    let digits = if neg || w[0] == b'+' { &w[1..] } else { w };
    if digits.len() <= 7 {
        let mut n = 0u32;
        let mut point = None;
        for (i, &c) in digits.iter().enumerate() {
            if c == b'.' && point.is_none() {
                point = Some(i);
                continue;
            }
            if !c.is_ascii_digit() {
                return slow_number(w);
            }
            n = n * 10 + (c - b'0') as u32;
        }
        if digits.len() <= usize::from(point.is_some()) {
            return None;
        }
        let mut v = if neg { -(n as f32) } else { n as f32 };
        if let Some(i) = point {
            v /= [1., 10., 100., 1000., 10000., 100000., 1000000.][digits.len() - i - 1];
        }
        return Some(v);
    }
    slow_number(w)
}
fn slow_number(w: &[u8]) -> Option<f32> {
    std::str::from_utf8(w)
        .ok()?
        .parse::<f32>()
        .ok()
        .filter(|x| x.is_finite())
}
#[test]
fn decimal_boundary() {
    for s in [
        "-0", "0.01", "-.5", "1000000", "9.99999", "99999999", "1.3.4", ".", "-", "2e3",
    ] {
        assert_eq!(decimal(s.as_bytes()), slow_number(s.as_bytes()));
    }
}
#[test]
fn ascii_inline_filter() {
    let arena = Bump::new();
    let mut lexer = Lexer {
        arena: &arena,
        data: b"/W 1 /H 1 /D [0 1] /F [/AHx] ID FF> EI BT",
    };
    lexer.skip_image().unwrap();
    assert!(matches!(lexer.next(), Ok(Some(T::Op(b"BT")))));
}

#[test]
fn escaped_names() {
    let arena = Bump::new();
    let mut l = Lexer {
        arena: &arena,
        data: b"/F#31 /Actual#54ext /Bad#zz",
    };
    assert!(matches!(l.next(), Ok(Some(T::Name(b"F1")))));
    assert!(matches!(l.next(), Ok(Some(T::Name(b"ActualText")))));
    assert!(matches!(l.next(), Ok(Some(T::Name(b"Bad#zz")))));
}
