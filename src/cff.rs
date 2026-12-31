// CFF1 non-CID font encoding, charset and custom String INDEX.
fn num(b: &mut &[u8], n: usize) -> Option<usize> {
    let (v, r) = b.split_at_checked(n)?;
    *b = r;
    Some(v.iter().fold(0, |x, y| (x << 8) | *y as usize))
}
fn index<'a>(b: &mut &'a [u8]) -> Option<Vec<&'a [u8]>> {
    let count = num(b, 2)?;
    if count == 0 {
        return Some(vec![]);
    }
    let n = num(b, 1)?;
    if !(1..=4).contains(&n) {
        return None;
    }
    let mut offsets = Vec::with_capacity(count + 1);
    for _ in 0..=count {
        offsets.push(num(b, n)?.checked_sub(1)?)
    }
    let (data, r) = b.split_at_checked(*offsets.last()?)?;
    *b = r;
    offsets.windows(2).map(|p| data.get(p[0]..p[1])).collect()
}
pub fn names(data: &[u8]) -> Option<Vec<(u16, &str)>> {
    if data.first() != Some(&1) {
        return None;
    }
    let mut b = data.get(*data.get(2)? as usize..)?;
    index(&mut b)?;
    let mut dict = *index(&mut b)?.first()?;
    let strings = index(&mut b)?;
    let (mut cs, mut enc, mut val) = (0, 0, 0);
    while !dict.is_empty() {
        let k = num(&mut dict, 1)?;
        match k {
            12 => {
                num(&mut dict, 1)?;
            }
            15 => cs = val,
            16 => enc = val,
            28 => val = num(&mut dict, 2)?,
            29 => val = num(&mut dict, 4)?,
            30 => loop {
                let x = num(&mut dict, 1)?;
                if x & 15 == 15 || x >> 4 == 15 {
                    break;
                }
            },
            32..=246 => val = k.wrapping_sub(139),
            247..=250 => val = (k - 247) * 256 + num(&mut dict, 1)? + 108,
            251..=254 => {
                num(&mut dict, 1)?;
                val = 0
            }
            _ => {}
        }
    }
    if enc < 2 || cs < 3 {
        return None;
    }
    let mut e = data.get(enc..)?;
    let mut c = data.get(cs..)?;
    let fmt = num(&mut e, 1)?;
    let kind = num(&mut c, 1)?;
    if fmt & 127 > 1 || kind > 2 {
        return None;
    }
    let mut codes = vec![];
    for _ in 0..num(&mut e, 1)? {
        let start = num(&mut e, 1)?;
        let count = if fmt & 1 == 0 { 0 } else { num(&mut e, 1)? };
        if start + count > 255 || codes.len() + count >= 256 {
            return None;
        }
        codes.extend(start..=start + count);
    }
    let std: Vec<_> = include_str!("sids.txt").lines().collect();
    let name = |sid: usize| {
        if sid < std.len() {
            std.get(sid).copied()
        } else {
            std::str::from_utf8(strings.get(sid - std.len())?).ok()
        }
    };
    let mut out = vec![];
    let (mut sid, mut left) = (0, 0);
    for code in codes {
        if left == 0 {
            sid = num(&mut c, 2)?;
            left = 1 + num(&mut c, kind)?;
        }
        out.push((code as u16, name(sid)?));
        sid += 1;
        left -= 1;
    }
    if fmt & 128 != 0 {
        for _ in 0..num(&mut e, 1)? {
            out.push((num(&mut e, 1)? as u16, name(num(&mut e, 2)?)?))
        }
    }
    Some(out)
}
