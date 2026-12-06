//! 媒体渲染与来源路由的单元测试（公式 / Mermaid 栅格化、远程地址分流）。

use super::*;

#[test]
fn block_source_routes_remote_and_rejects_other_schemes() {
    let block = antheia_markdown::Block::new(0..0, BlockKind::Paragraph);
    let base = std::path::Path::new(".");
    let src = |text: &str| block_source(&block, text, base);

    // http/https 认成 RemoteUrl
    assert_eq!(
        src("![图](https://example.com/a.png)"),
        Some(Source::RemoteUrl("https://example.com/a.png".into()))
    );
    assert_eq!(
        src("![图](http://example.com/a.png)"),
        Some(Source::RemoteUrl("http://example.com/a.png".into()))
    );
    // 其余 scheme / data: 一律不认（不崩、也不当本地路径去读盘）
    assert_eq!(src("![图](ftp://example.com/a.png)"), None);
    assert_eq!(src("![图](file:///etc/passwd)"), None);
    assert_eq!(src("![图](data:image/png;base64,iVBOR)"), None);
    // 本地路径照旧
    assert!(matches!(
        src("![图](local.png)"),
        Some(Source::Image(_))
    ));
    assert!(matches!(src("![图](vec.svg)"), Some(Source::Svg(_))));
}

#[test]
fn math_raster_is_nonblank_and_bounded() {
    let key = Key {
        source: Source::Math(r"\frac{a}{b}+x^2".into()),
        width: 600,
        font_size: 16.0f32.to_bits(),
        color: [230, 220, 210],
        dark: true,
    };
    let bitmap = render(&key).unwrap();
    assert!(bitmap.width > 10.0 && bitmap.height > 10.0);
    assert!(
        bitmap
            .image
            .as_bytes(0)
            .unwrap()
            .chunks_exact(4)
            .any(|p| p[3] != 0)
    );
    assert!(bitmap.bytes <= MAX_SIDE as usize * MAX_SIDE as usize * 4);
}
#[cfg(feature = "mermaid")]
#[test]
fn mermaid_raster_contains_real_pixels() {
    let key = Key {
        source: Source::Mermaid("flowchart LR\nA[Start] --> B[Done]".into()),
        width: 600,
        font_size: 16.0f32.to_bits(),
        color: [0, 0, 0],
        dark: false,
    };
    let bitmap = render(&key).unwrap();
    assert!(
        bitmap
            .image
            .as_bytes(0)
            .unwrap()
            .chunks_exact(4)
            .any(|p| p[3] != 0)
    );
}

/// F-09：常用 Mermaid 图表类型覆盖。
///
/// 按使用频率排的八类（Mermaid 官方文档的排序基本就是使用频率）。
/// 每类要求：渲染成功且产出**非空**像素 —— 空图（解析成空白画布）
/// 比报错更隐蔽，用户看到的是「图没了」。
#[cfg(feature = "mermaid")]
#[test]
fn common_mermaid_diagram_types_render_with_real_pixels() {
    let pie = "pie title 占比\n\"甲\" : 40\n\"乙\" : 60";
    let cases: [(&str, String); 8] = [
        (
            "流程图",
            "flowchart TD\nA[开始] --> B{判断}\nB -->|是| C[结束]\nB -->|否| A".into(),
        ),
        (
            "时序图",
            "sequenceDiagram\nparticipant U as 用户\nparticipant S as 服务器\nU->>S: 请求\nS-->>U: 响应".into(),
        ),
        (
            "类图",
            "classDiagram\nclass Animal {\n  +String name\n  +speak()\n}".into(),
        ),
        (
            "状态图",
            "stateDiagram-v2\n[*] --> 空闲\n空闲 --> 运行: 启动\n运行 --> [*]".into(),
        ),
        (
            "ER 图",
            "erDiagram\nUSER ||--o{ ORDER : places\nORDER ||--|{ LINE : contains".into(),
        ),
        ("饼图", pie.into()),
        (
            "甘特图",
            "gantt\ntitle 计划\nsection 一\n任务1 :a1, 2024-01-01, 3d\n任务2 :after a1, 2d".into(),
        ),
        (
            "git 图",
            "gitGraph\ncommit\nbranch dev\ncommit\ncheckout main\nmerge dev".into(),
        ),
    ];
    let mut failed: Vec<String> = Vec::new();
    for (label, src) in cases {
        let key = Key {
            source: Source::Mermaid(src),
            width: 600,
            font_size: 16.0f32.to_bits(),
            color: [0, 0, 0],
            dark: false,
        };
        match render(&key) {
            Ok(bitmap) => {
                let has_pixels = bitmap
                    .image
                    .as_bytes(0)
                    .unwrap()
                    .chunks_exact(4)
                    .any(|p| p[3] != 0);
                assert!(has_pixels, "[{label}] 渲染出了空白图（解析成空画布）");
            }
            Err(e) => failed.push(format!("{label}: {e}")),
        }
    }
    assert!(
        failed.is_empty(),
        "常用图表类型渲染失败：\n{}",
        failed.join("\n")
    );
}

/// F-09：非法 Mermaid 源码**不能 panic**，只能报错（错误由上层画
/// 成降级提示，编辑器不受影响）。
#[cfg(feature = "mermaid")]
#[test]
fn broken_mermaid_fails_gracefully() {
    let key = Key {
        source: Source::Mermaid("flowchart TD\nA -->[[[ 这不是合法语法".into()),
        width: 600,
        font_size: 16.0f32.to_bits(),
        color: [0, 0, 0],
        dark: false,
    };
    // 结果无非两种：Err（好），或渲染出空白图（也算可接受——
    // merman 对未知语法可能产出空画布）。唯独不能 panic。
    let _ = render(&key);
}
