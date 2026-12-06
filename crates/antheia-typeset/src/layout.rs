// 移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），原文件 crates/winc-typeset/src/lib.rs；按职责拆分。

use super::*;

/// 块里文字继承的样式：颜色和嵌套深度。
#[derive(Clone, Copy)]
pub struct Env {
    /// 文字颜色，标题、链接会另外覆盖。
    pub color: Color,
    /// 嵌套深度（列表、引用各算一层），决定项目符号的形状和块引用里外边距是否紧凑。
    pub depth: usize,
}

/// 一段行内文字的样式。
#[derive(Clone, Copy)]
pub(crate) struct Para {
    /// 字号（逻辑像素）。
    pub(crate) size: f32,
    /// 是否加粗（行内代码不加粗）。
    pub(crate) bold: bool,
    pub(crate) color: Color,
    /// 行高与字号之比。
    pub(crate) line: f32,
    pub(crate) align: Align,
}

/// 代码块里一行的排法。
#[derive(Clone, Copy)]
pub(crate) struct Row {
    /// 一行最宽多少（逻辑像素），再宽就折。
    pub(crate) room: f32,
    /// 字号（逻辑像素）。
    pub(crate) size: f32,
    /// 行高（逻辑像素）。
    pub(crate) line_h: f32,
    /// 基线以上的高度（逻辑像素）。
    pub(crate) ascent: f32,
    /// 基线以下的深度（逻辑像素）。
    pub(crate) descent: f32,
}

/// 排一段行内文字的结果。
#[derive(Clone, Copy)]
pub struct Flow {
    /// 占用的高度（逻辑像素）。
    pub height: f32,
    /// 第一行的基线（逻辑像素，相对 `y`）；没有文字时为 `None`。
    pub(crate) first_baseline: Option<f32>,
}

impl Cx<'_, '_> {
    /// 排一串块，相邻两块的间距取两者外边距的较大值（上下外边距合并），第一块上面、最后
    /// 一块下面不留空。
    pub(crate) fn blocks(
        &mut self,
        blocks: &[Block],
        x: f32,
        y: f32,
        width: f32,
        env: Env,
        out: &mut Out,
    ) -> Flow {
        let mut top = y;
        let mut first_baseline = None;
        let mut below: Option<f32> = None;
        for block in blocks {
            let (margin_top, margin_bottom) = margins(block, self.base, env.depth > 0);
            if let Some(below) = below {
                top += below.max(margin_top);
            }
            let laid = self.block(block, x, top, width, env, out);
            if first_baseline.is_none() {
                first_baseline = laid.first_baseline;
            }
            top += laid.height;
            below = Some(margin_bottom);
        }
        Flow {
            height: top - y,
            first_baseline,
        }
    }

    /// 排一个块，左上角在 `(x, y)`、宽 `width`（逻辑像素），要画的项追加到 `out`。
    ///
    /// 返回块的高度和第一行的基线（相对 `y`）。
    pub fn block(
        &mut self,
        block: &Block,
        x: f32,
        y: f32,
        width: f32,
        env: Env,
        out: &mut Out,
    ) -> Flow {
        let base = self.base;
        match self.raw_state(block) {
            RawState::Laid => {}
            RawState::Show => return self.raw_with_preview(block, x, y, width, env, out),
            RawState::Reveal(revealed, blanks) => {
                let raw = self.raw.take();
                let mut flow = self.block(&revealed, x, y, width, env, out);
                self.raw = raw;
                flow.height += self.blank_lines(&blanks, x, y + flow.height, width, out);
                return flow;
            }
            RawState::After(blanks) => {
                let raw = self.raw.take();
                let mut flow = self.block(block, x, y, width, env, out);
                self.raw = raw;
                flow.height += self.blank_lines(&blanks, x, y + flow.height, width, out);
                return flow;
            }
            RawState::Skip => {
                return Flow {
                    height: 0.0,
                    first_baseline: None,
                };
            }
            RawState::Rule => return self.raw_rule(x, y, width, out),
        }
        let para = self.body_para(env);
        // 叶子块按解析结果排出，原文位置换算到当前文字中；容器中的各块在各自排版时换算，表格
        // 逐格换算（光标所在的单元格按当前文字排出）。
        let drift = match block {
            Block::Quote(..)
            | Block::List(..)
            | Block::Table(..)
            | Block::Footnote(..)
            | Block::Details { .. } => Drift::NONE,
            _ => self.drift(),
        };
        let first_item = out.items.len();
        if let Block::Paragraph(inline) | Block::Heading(_, inline) = block {
            out.anchors
                .extend(inline.ids.iter().map(|id| (id.clone(), y)));
        }
        let flow = match block {
            Block::Paragraph(inline) => self.flow(inline, x, y, width, para, &mut out.items),
            Block::Heading(level, inline) => self.heading(*level, inline, x, y, width, env, out),
            Block::Code { lang, text, map } => {
                let diagram = (lang == "mermaid")
                    .then(|| self.diagram(text, x, y, width, env, &mut out.items))
                    .flatten();
                match diagram {
                    // 点图就进入编辑：光标移到图的源码开头。
                    Some(flow) => {
                        if let Some(source) = map.source(0).and_then(|s| u32::try_from(s).ok()) {
                            out.items.push(Item::Spot { rect: Rect::new(x, y, width, flow.height), at: (self.chars, source) });
                        }
                        flow
                    }
                    None => self.code(lang, text, map, x, y, width, &mut out.items),
                }
            }
            Block::Quote(alert, blocks) => self.quote(*alert, blocks, x, y, width, env, out),
            Block::List(start, items) => self.list(*start, items, x, y, width, env, out),
            Block::Table(aligns, rows, head) => self.table(
                aligns,
                rows,
                *head,
                x,
                y,
                width,
                env,
                &mut out.items,
                &mut out.scrolls,
            ),
            Block::Math(tex, source) => self.math_block(tex, *source, x, y, width, env, out),
            Block::Rule(at) => {
                let h = rule_height(base);
                out.items.push(Item::Fill {
                    rect: Rect::new(x, y, width, h),
                    color: self.colors.border,
                    radius: 0.0,
                });
                // 分隔线上没有文字：点击分隔线及其上下各半个外边距时，光标移到它的原文处。
                if let Some(at) = at.and_then(|a| u32::try_from(a).ok()) {
                    let reach = base * 0.75;
                    out.items.push(Item::Spot {
                        rect: Rect::new(x, y - reach, width, h + reach * 2.0),
                        at: (self.chars, at),
                    });
                }
                Flow {
                    height: h,
                    first_baseline: None,
                }
            }
            Block::Footnote(label, blocks) => {
                let env = Env {
                    color: self.colors.muted,
                    ..env
                };
                let indent = base * 2.0;
                // 正文里的编号链到这里（见 `winc_preview::markdown` 的脚注引用）。
                out.anchors.push((format!("fn-{label}"), y));
                // 列比缩进还窄时宽度不能为负：其中的图表按宽度缩放字号。
                let width = (width - indent).max(1.0);
                let flow = self.blocks(blocks, x + indent, y, width, env, out);
                let marker = format!("{label}.");
                self.marker(
                    &marker,
                    x + indent,
                    y,
                    flow.first_baseline,
                    env.color,
                    &mut out.items,
                );
                flow
            }
            Block::Details {
                open,
                summary,
                blocks,
            } => {
                let id = self.toggle_id(details_id(block));
                self.details(id, *open, summary, blocks, x, y, width, env, out)
            }
        };
        if drift != Drift::NONE {
            for item in &mut out.items[first_item..] {
                item.shift_source(drift);
            }
        }
        flow
    }

    /// 块文字（[`Cx::text`]）里一段（段落、单元格、代码的一行）结束：接一个换行。
    pub fn end_paragraph(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
            self.chars += 1;
        }
    }

    /// 在内容左边 `content_x` 前面画列表的记号（右对齐），基线和内容第一行对齐。
    pub(crate) fn marker(
        &mut self,
        marker: &str,
        content_x: f32,
        y: f32,
        baseline: Option<f32>,
        color: Color,
        out: &mut Vec<Item>,
    ) {
        let size = self.base;
        let baseline = baseline.unwrap_or_else(|| {
            let m = self.frame.metrics(FontKind::Prose, size);
            y + (size * 1.5 - m.ascent - m.descent) / 2.0 + m.ascent
        });
        let w = self.frame.measure(FontKind::Prose, size, marker);
        out.push(Item::Text {
            x: content_x - size * 0.4 - w,
            baseline,
            text: marker.into(),
            font: FontKind::Prose,
            faux: Faux::default(),
            size,
            color,
            span: None,
        });
    }

    /// 画无序列表项的记号：第一层实心圆点，第二层空心圆圈，更深的层实心方块。
    ///
    /// 记号画成图形而不是文字：符号字形的大小、位置随字体变化，中文字体中的 `•` 常常偏小、
    /// 偏低。记号的中心与该项第一行文字的中部对齐，位于缩进的中间偏右。
    pub(crate) fn bullet(
        &mut self,
        content_x: f32,
        top: f32,
        baseline: Option<f32>,
        env: Env,
        out: &mut Vec<Item>,
    ) {
        let base = self.base;
        let mid = baseline.map_or(top + base * 0.75, |b| b - base * 0.35);
        let cx = content_x - base * 0.75;
        let color = env.color;
        match env.depth {
            0 => {
                let r = base * 0.17;
                out.push(Item::Fill {
                    rect: Rect::new(cx - r, mid - r, r * 2.0, r * 2.0),
                    color,
                    radius: r,
                });
            }
            1 => {
                let r = base * 0.16;
                out.push(Item::path(
                    vec![Stroke::Circle(cx, mid, r)],
                    (base * 0.08).max(1.0),
                    color,
                ));
            }
            _ => {
                let side = base * 0.3;
                out.push(Item::Fill {
                    rect: Rect::new(cx - side / 2.0, mid - side / 2.0, side, side),
                    color,
                    radius: 1.0,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn list(
        &mut self,
        start: Option<u64>,
        items: &[ListItem],
        x: f32,
        y: f32,
        width: f32,
        env: Env,
        out: &mut Out,
    ) -> Flow {
        let base = self.base;
        let indent = base * 2.0;
        let content_x = x + indent;
        let room = (width - indent).max(1.0);
        let inner = Env {
            depth: env.depth + 1,
            ..env
        };
        let mut top = y;
        let mut first_baseline = None;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                top += base * LIST_GAP;
            }
            // 记号之后没有空格的空项：记号按文字排在列表的左边缘，不画圆点和序号。
            let (item_x, item_room) = if item.bare {
                (x, width)
            } else {
                (content_x, room)
            };
            let flow = self.blocks(&item.blocks, item_x, top, item_room, inner, out);
            first_baseline = first_baseline.or(flow.first_baseline);
            let baseline = flow.first_baseline;
            match (item.task, start) {
                _ if item.bare => {}
                (Some(checked), _) => {
                    let size = (base * 0.85).round();
                    let line_mid = baseline.map_or(top + base * 0.75, |b| b - base * 0.35);
                    out.items.push(Item::Check {
                        rect: Rect::new(
                            content_x - size - base * 0.45,
                            line_mid - size / 2.0,
                            size,
                            size,
                        ),
                        checked,
                        source: u32::try_from(self.drift().moved(item.task_source))
                            .unwrap_or(u32::MAX),
                    });
                }
                (None, Some(start)) => {
                    let marker = format!("{}.", start + i as u64);
                    self.marker(&marker, content_x, top, baseline, env.color, &mut out.items);
                }
                (None, None) => self.bullet(content_x, top, baseline, env, &mut out.items),
            }
            // 空的一项也占一行。
            top += flow.height.max(if item.blocks.is_empty() {
                base * 1.5
            } else {
                0.0
            });
        }
        Flow {
            height: top - y,
            first_baseline,
        }
    }

    /// 为光标所在的空行排一行，返回排出的总高度；`blanks` 是段落之后直到光标所在行的各空行
    /// （原文起点，相对顶层块）。
    ///
    /// 光标所在的行高度等于正文的行高，之前的空行合计占一个段落间距：该行的位置与在此输入
    /// 文字后新段落的位置相同，输入第一个字时内容不移动。
    pub(crate) fn blank_lines(&mut self, blanks: &[usize], x: f32, y: f32, width: f32, out: &mut Out) -> f32 {
        let size = self.base;
        let m = self.frame.metrics(FontKind::Prose, size);
        let row = Row {
            room: width.max(size),
            size,
            line_h: (size * 1.5).round(),
            ascent: m.ascent,
            descent: m.descent,
        };
        let language = winc_syntax::find("markdown");
        let mut state = winc_syntax::LineState::default();
        let Some((&source, before)) = blanks.split_last() else {
            return 0.0;
        };
        let gap = if before.is_empty() { 0.0 } else { size };
        let source = u32::try_from(source).unwrap_or(0);
        let piece = self.code_piece("", source, "markdown", language, &mut state, row);
        self.paste(&piece, x, y + gap, source, &mut out.items);
        gap + piece.height
    }
}
