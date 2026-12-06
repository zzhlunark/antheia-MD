use antheia_markdown::{parse, parse_incremental, Doc};

/// 差分测试：对每个候选字符、每种上下文，验证
/// **增量重解析的结果 == 全量重解析的结果**。
///
/// 这是回答「黑名单到底该禁什么」的唯一可靠办法 —— 不靠猜。
/// 判据不是「看起来对」，而是逐字段对拍两份 `Doc`。
///
/// 上下文选了**与增量构造相关的**几类：行首、段中、段尾、紧贴已有标记。
/// 只测段中的话，`-` 开头的字符在段首会改变块类型，就漏掉了。

fn same(a: &Doc, b: &Doc) -> bool {
    // 结构：块数 + 每块的类型与区间
    if a.blocks.len() != b.blocks.len() {
        return false;
    }
    for (x, y) in a.blocks.iter().zip(b.blocks.iter()) {
        if x.kind != y.kind || x.src != y.src {
            return false;
        }
        // 行内：条数 + 每条的类型与区间
        if x.inlines.len() != y.inlines.len() {
            return false;
        }
        for (i, j) in x.inlines.iter().zip(y.inlines.iter()) {
            if i.style != j.style || i.src != j.src {
                return false;
            }
        }
    }
    true
}

fn check(base: &str, at: usize, ch: &str) -> bool {
    // 构造新文本
    let mut new = String::with_capacity(base.len() + ch.len());
    new.push_str(&base[..at]);
    new.push_str(ch);
    new.push_str(&base[at..]);

    let edit = antheia_markdown::Edit {
        start: at,
        old_end: at,
        new_end: at + ch.len(),
    };

    let prev = parse(base);
    // 直接用生产路径：字符白名单已删、只剩结构自检，
    // 差分要回答的正是「生产路径对每个字符都正确」。
    let ok = parse_incremental(&new, prev, &edit, &edit.prev_from(base));
    match ok {
        None => true, // 别的判据挡住：仍然正确
        Some((inc, _)) => same(&inc, &parse(&new)),
    }
}

/// 在 `s` 里第 `n` 个字符**之后**的字节偏移（保证落在字符边界上）。
fn after(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map(|(i, c)| i + c.len_utf8()).unwrap_or(s.len())
}

fn main() {
    // 上下文要足够「坏」：既要覆盖跨行构造的开启（前文有未闭合标记），
    // 也要覆盖块边界的扰动（行首、紧贴已有标记）。只测段中的话，
    // 这份差分永远是全绿，等于没测。
    let bases: &[(&str, usize, &str)] = &[
        // 1. 段中
        ("普通的一段正文。\n\n后文。\n", after("普通", 1), "段中"),
        // 2. 段尾（`。` 之前）
        ("普通的一段正文。\n\n后文。\n", after("普通的一段正文", 1), "段尾"),
        // 3. 第二行行首 —— 可能改变块类型
        ("普通的一段正文。\n\n后文。\n", "普通的一段正文。\n\n".len(), "行首"),
        // 4. 紧跟已有星号之后（可能补全成 `**`）
        ("一句话 *粗* 结尾。\n\n后文。\n", "一句话 *".len(), "跟星号后"),
        // 5. 段落里已有**未闭合**反引号 —— 最危险的一类
        ("一句话 `代码 在这里。\n\n后文。\n", "一句话 ".len(), "未闭合反引号段"),
        // 6. 已有未闭合 `**`
        ("一句话 **粗体 在这里。\n\n后文。\n", "一句话 ".len(), "未闭合星号段"),
        // 7. 行内公式未闭合
        ("一句话 $公式 在这里。\n\n后文。\n", "一句话 ".len(), "未闭合公式段"),
        // 8. 列表项中间（容器块的懒续行）
        ("- 列表项内容\n  续行内容\n\n后文。\n", "- 列表".len(), "列表项中间"),
        // 9. 引用块中间
        ("> 引用内容\n> 续行内容\n\n后文。\n", "> 引用".len(), "引用中间"),
        // 10. 紧贴一个已有方括号之后（可能补成链接）
        ("一句话 [链接 在这里。\n\n后文。\n", "一句话 ".len(), "跟方括号后"),
    ];

    // **先证明这份差分不是空转**：probe 返回 None 的次数必须远少于总数，
    // 否则「全绿」什么都不能说明。
    let mut took_incremental = 0usize;
    let mut fell_back = 0usize;
    for (base, at, label) in bases {
        let mut new = String::with_capacity(base.len() + 3);
        new.push_str(&base[..*at]);
        new.push('字');
        new.push_str(&base[*at..]);
        let edit = antheia_markdown::Edit {
            start: *at,
            old_end: *at,
            new_end: *at + 3,
        };
        let prev = parse(base);
        let r = parse_incremental(&new, prev, &edit, &edit.prev_from(base));
        if r.is_some() {
            took_incremental += 1;
        } else {
            fell_back += 1;
            println!("  [退回全量] {label}");
        }
    }
    println!(
        "probe 通道：{} 次走增量 / {} 次退回全量",
        took_incremental, fell_back
    );
    println!();
    assert!(
        took_incremental > 0,
        "差分空转：probe 全都返回 None，测了等于没测"
    );

    // 候选字符：常用中文标点 + 英文标点 + 有行内语义的字符
    let candidates = [
        "！", "？", "；", "：", "、", "。", "，", "“", "”", "‘", "’", "（", "）", "《", "》", "—",
        "…", "·", "「", "」", "『", "』", "～", "!", "?", ";", ":", "(", ")", "[", "]", "{", "}", "<",
        ">", "#", "*", "_", "`", "$", "\\", "|", "~", "-", "+", "=", "/", "&", "%", "^", "@", "\"",
        "'", ".", ",",
    ];

    let mut unsafe_chars: Vec<String> = Vec::new();
    let mut safe_chars: Vec<String> = Vec::new();

    for ch in candidates {
        let mut bad: Vec<String> = Vec::new();
        for (base, at, label) in bases {
            if !check(base, *at, ch) {
                bad.push((*label).to_string());
            }
        }
        let rec = if bad.is_empty() {
            safe_chars.push(ch.to_string());
            ch.to_string()
        } else {
            let rec = format!("{ch}  ← 危险上下文: {}", bad.join(", "));
            unsafe_chars.push(rec.clone());
            rec
        };
        println!("{rec}");
    }

    println!();
    println!("=== 可以进黑名单之外（增量安全）的字符 ===");
    println!("{}", safe_chars.join(" "));
    println!();
    println!("=== 必须禁用的字符 {} 个 ===", unsafe_chars.len());
    for u in &unsafe_chars {
        println!("  {u}");
    }
}
