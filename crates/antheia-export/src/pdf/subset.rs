//! TrueType 子集：只留下文档用到的字形轮廓，字形号不变（没用到的字形留空），
//! 一个十几 MB 的中文字体嵌进 PDF 后通常只剩几十 KB。

use std::collections::BTreeSet;

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?]))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*d.get(at)?, *d.get(at + 1)?, *d.get(at + 2)?, *d.get(at + 3)?]))
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut b = [0u8; 4];
        b[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(b))
    })
}

/// 只保留 `used` 里的字形（及组合字形引用的部件）；字体不是单个 TrueType（如 TTC、CFF）时
/// 返回 `None`，调用方照原样嵌入。
pub(crate) fn subset(font: &[u8], used: &[u16]) -> Option<Vec<u8>> {
    if u32_at(font, 0)? != 0x0001_0000 {
        return None;
    }
    let n = usize::from(u16_at(font, 4)?);
    let mut tables = Vec::with_capacity(n);
    for i in 0..n {
        let rec = 12 + i * 16;
        let tag: [u8; 4] = font.get(rec..rec + 4)?.try_into().ok()?;
        let (off, len) = (u32_at(font, rec + 8)? as usize, u32_at(font, rec + 12)? as usize);
        tables.push((tag, font.get(off..off + len)?));
    }
    let find = |t: &[u8; 4]| tables.iter().find(|(tag, _)| tag == t).map(|(_, d)| *d);
    let head = find(b"head")?;
    let long = u16_at(head, 50)? == 1;
    let (loca, glyf) = (find(b"loca")?, find(b"glyf")?);
    let count = usize::from(u16_at(find(b"maxp")?, 4)?);
    let at = |g: usize| -> Option<usize> { if long { u32_at(loca, g * 4).map(|v| v as usize) } else { u16_at(loca, g * 2).map(|v| v as usize * 2) } };

    // 用到的字形，加上组合字形引用的部件。
    let mut keep: BTreeSet<usize> = used.iter().map(|&g| usize::from(g)).filter(|&g| g < count).collect();
    keep.insert(0);
    let mut todo: Vec<usize> = keep.iter().copied().collect();
    while let Some(g) = todo.pop() {
        let (s, e) = (at(g)?, at(g + 1)?);
        let data = glyf.get(s..e)?;
        if data.len() < 10 || (u16_at(data, 0)? as i16) >= 0 {
            continue;
        }
        let mut p = 10;
        loop {
            let flags = u16_at(data, p)?;
            let part = usize::from(u16_at(data, p + 2)?);
            if keep.insert(part) {
                todo.push(part);
            }
            p += 4 + if flags & 1 != 0 { 4 } else { 2 };
            p += if flags & 8 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 };
            if flags & 0x20 == 0 {
                break;
            }
        }
    }

    let mut new_glyf = Vec::new();
    let mut new_loca = Vec::with_capacity((count + 1) * 4);
    for g in 0..count {
        new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
        if keep.contains(&g) {
            new_glyf.extend_from_slice(glyf.get(at(g)?..at(g + 1)?)?);
            while new_glyf.len() % 4 != 0 {
                new_glyf.push(0);
            }
        }
    }
    new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
    let mut new_head = head.to_vec();
    new_head[50..52].copy_from_slice(&1u16.to_be_bytes());
    new_head[8..12].fill(0);

    // PDF 只用得到这些表；名字、排版特性、点阵等都不要。
    let wanted: [&[u8; 4]; 10] = [b"cmap", b"cvt ", b"fpgm", b"glyf", b"head", b"hhea", b"hmtx", b"loca", b"maxp", b"prep"];
    let mut out_tables: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    for t in wanted {
        let data = match t {
            b"glyf" => new_glyf.clone(),
            b"loca" => new_loca.clone(),
            b"head" => new_head.clone(),
            _ => match find(t) {
                Some(d) => d.to_vec(),
                None => continue,
            },
        };
        out_tables.push((*t, data));
    }
    let n = out_tables.len();
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    let pow = (n as f32).log2().floor() as u32;
    let range = 16u16 << pow;
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&range.to_be_bytes());
    out.extend_from_slice(&(pow as u16).to_be_bytes());
    out.extend_from_slice(&((n as u16) * 16 - range).to_be_bytes());
    let mut off = 12 + n * 16;
    let mut body = Vec::new();
    for (tag, data) in &out_tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(off as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        off = 12 + n * 16 + body.len();
    }
    out.extend_from_slice(&body);
    // head 里的整体校验：0xB1B0AFBA 减去整个文件的校验和。
    let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
    if let Some(pos) = out_tables.iter().position(|(t, _)| t == b"head") {
        let mut start = 12 + n * 16;
        for (_, d) in &out_tables[..pos] {
            start += d.len().div_ceil(4) * 4;
        }
        out[start + 8..start + 12].copy_from_slice(&adjust.to_be_bytes());
    }
    Some(out)
}
