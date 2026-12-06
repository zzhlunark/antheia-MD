use super::*;

pub(crate) fn is_heading(name: &str) -> bool {
    matches!(name.as_bytes(), [b'h', b'1'..=b'6'])
}

/// 取 HTML 标签 `tag`（尖括号里的内容）中属性 `key` 的值；引号可有可无。
pub(crate) fn attribute(tag: &str, key: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(key) {
        let at = from + i;
        from = at + key.len();
        // 属性名前面必须是空白，后面（跳过空白）必须是 `=`。
        if !lower[..at].ends_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let Some(value) = tag[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let value = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or_default(),
        };
        return Some(decode_entities(value));
    }
    None
}

/// 把 HTML 里的连续空白（包括换行）合成一个空格。
pub(crate) fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

/// 常见的 HTML 命名字符实体 `&name;` 表示的字符；不认识的名字返回 `None`。
///
/// 只收常用于正文排版的一部分（引号、破折号、空格、常用符号），名字依据 HTML 标准的命名
/// 字符引用表。
pub(crate) fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "shy" => '\u{ad}',
        "zwnj" => '\u{200c}',
        "zwj" => '\u{200d}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "lsaquo" => '‹',
        "rsaquo" => '›',
        "middot" => '·',
        "bull" => '•',
        "deg" => '°',
        "times" => '×',
        "divide" => '÷',
        "plusmn" => '±',
        "sect" => '§',
        "para" => '¶',
        "dagger" => '†',
        "Dagger" => '‡',
        "prime" => '′',
        "Prime" => '″',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "iexcl" => '¡',
        "iquest" => '¿',
        "frac12" => '½',
        "frac14" => '¼',
        "frac34" => '¾',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        _ => return None,
    })
}

/// 换掉常见的 HTML 字符实体和数字实体。
pub(crate) fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            let c = match name.strip_prefix('#') {
                None => named_entity(name)?,
                Some(number) => {
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// HTML 标签 `tag` 里是否写了不带值的属性 `name`（如 `<details open>`）。
pub(crate) fn has_flag(tag: &str, name: &str) -> bool {
    tag.split(|c: char| c.is_whitespace() || c == '/')
        .skip(1)
        .any(|word| word.eq_ignore_ascii_case(name))
}

/// 返回 `style` 中写明的宽度、高度（像素）和缩放比例（百分数）。
pub(crate) fn css_size(style: &str) -> (Option<Length>, Option<u32>, Option<u32>) {
    let mut out = (None, None, None);
    for decl in style.split(';') {
        let Some((key, value)) = decl.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "width" => out.0 = length(value),
            "height" => {
                out.1 = pixels(value);
            }
            "zoom" => {
                let percent = match value.strip_suffix('%') {
                    Some(p) => p.trim().parse::<f32>().ok(),
                    None => value.parse::<f32>().ok().map(|z| z * 100.0),
                };
                out.2 = percent.filter(|p| *p > 0.0).map(|p| p.round() as u32);
            }
            _ => {}
        }
    }
    out
}

/// HTML 的宽度属性：像素或百分比。
pub(crate) fn length(value: &str) -> Option<Length> {
    let value = value.trim();
    if let Some(percent) = value.strip_suffix('%') {
        let percent: f32 = percent.trim().parse().ok()?;
        return (percent > 0.0)
            .then(|| Length::Percent((percent.min(100.0) * 100.0).round() as u32));
    }
    pixels(value).map(Length::Px)
}

/// HTML 中写明的宽度、高度的上限（逻辑像素）。
///
/// 数值取自文档，显示时按它分配像素。取自调参：16384 远大于窗口的尺寸，更大的值只会是
/// 笔误或有意构造。
pub(crate) const MAX_PIXELS: f32 = 16_384.0;

/// 以像素写的长度 `value`（可以带 `px`）：不足 1 像素或不是数时返回 `None`，不超过
/// [`MAX_PIXELS`]。
pub(crate) fn pixels(value: &str) -> Option<u32> {
    let px: f32 = value.trim().trim_end_matches("px").trim().parse().ok()?;
    (px >= 1.0).then(|| px.min(MAX_PIXELS).round() as u32)
}
