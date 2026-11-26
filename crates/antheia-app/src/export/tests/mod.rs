//! 导出单元测试：快照成本基准在此，其余按主题分文件。

use super::*;

/// **A4 验证（PERF-04）**：导出三个阶段在 20k 行文档上的实测成本。
///
/// 路线图的假设 A4 是「导出卡顿主要来自 UI 线程全文 doc.text() 与
/// AST 深拷贝」。数字说话：快照（全文 String + AST 深克隆）与生成
/// 都在毫秒级 —— 快照成本远低于一帧预算，**假设不成立**，导出的
/// 卡顿另有原因（若真出现，先看图片解码）。上限断言是回归护栏：
/// 超过 50ms 说明快照或生成路径退化。
#[test]
fn export_snapshot_cost_is_milliseconds() {
    // 确定性 20k 行混合内容（与 gen-long-doc.py 同族的模板）
    let mut src = String::new();
    for i in 0..3000 {
        src.push_str(&format!(
            "# 第 {i} 节

正文段落，中英混排 english 123，足够长以触发折行。

- 列表项
- 任务项

| 列甲 | 列乙 |
| --- | --- |
| 第 {i} 行 | 内容 |

```rust
fn f_{i}() {{}}
```

"
        ));
    }
    let doc = parse(&src);
    let theme = antheia_theme::LIGHT.clone();

    // 阶段一：快照（全文 String + AST 深克隆）
    let t0 = std::time::Instant::now();
    let snapshot = ExportSnapshot {
        source: src.clone(),
        doc: doc.clone(),
        name: "bench.html".into(),
        theme: theme.clone(),
        base_dir: std::path::PathBuf::from("."),
        chrome: PdfChrome::default(),
    };
    let snapshot_us = t0.elapsed().as_micros();

    // 阶段二：HTML 生成（后台线程做的事，这里同步量成本）
    let t1 = std::time::Instant::now();
    let html = html_from_doc(
        &snapshot.doc,
        &snapshot.source,
        &snapshot.name,
        &snapshot.theme,
        std::path::Path::new("."),
    );
    let html_us = t1.elapsed().as_micros();

    assert!(html.contains("<html"));
    assert!(snapshot_us < 50_000, "快照成本 {}µs 超过 50ms 护栏", snapshot_us);
    assert!(html_us < 500_000, "HTML 生成 {}µs 超过 500ms 护栏", html_us);
    eprintln!(
        "[A4 实测] 20k 行：快照 {snapshot_us}µs（String+AST 克隆），HTML 生成 {html_us}µs，输出 {} 字节",
        html.len()
    );
}
use antheia_markdown::parse;

mod html;
mod images;
mod outline;
// 分页测试全部依赖 Windows 系统 CJK 字体。
#[cfg(windows)]
mod paging;
mod toc;
mod chrome;

/// 造一个够长的文档，能把内容推到多页。
fn long_doc(headings: usize, paras_per: usize) -> String {
    let mut s = String::new();
    for h in 0..headings {
        s.push_str(&format!("# 标题 {h}\n\n"));
        for p in 0..paras_per {
            s.push_str(&format!(
                "这是第 {h} 节的第 {p} 段正文，写长一点以便把内容推到下一页去。\
                 重复一些内容让段落占据多行，这样才能测到分页行为。\n\n"
            ));
        }
    }
    s
}

/// 给测试用的字形映射（与 pdf_cjk 内部同一套算法）。
#[cfg(windows)]
fn gid_map_for(font: Vec<u8>, src: &str) -> std::collections::HashMap<char, u16> {
    use ttf_parser::Face;
    let mut map = std::collections::HashMap::new();
    if let Ok(face) = Face::parse(&font, 0) {
        for c in src.chars() {
            let gid = face.glyph_index(c).map(|g| g.0).unwrap_or(0);
            map.insert(c, gid);
        }
    }
    map
}

/// 造一张真实的小 PNG 落到磁盘上（走完整的「读文件 → 解码」路径）。
fn write_test_png(dir: &std::path::Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        // 有图案的图：纯色会在「有没有真的嵌进去」上缺少说服力
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
    });
    let path = dir.join(name);
    img.save(&path).expect("写测试 PNG");
    path
}
