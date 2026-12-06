// 移植自 Winc（Apache-2.0），按职责从上级文件拆出。

use super::*;

impl Cx<'_, '_> {
    /// 绘制一行：同一样式连着的字合成一段文字，行内代码铺底色，删除线、链接范围一起记下。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_line(
        &mut self,
        atoms: &[Atom],
        runs: &[RunStyle],
        pen: &mut f32,
        baseline: f32,
        (top, height): (f32, f32),
        inline: &Inline,
        out: &mut Vec<Item>,
    ) {
        let mut i = 0;
        while i < atoms.len() {
            let run = atoms[i].run;
            let st = runs[run];
            let group = out.len();
            let start = *pen;
            let at = baseline - st.rise;
            let mut text = Pending::default();
            let mut j = i;
            while j < atoms.len() && atoms[j].run == run {
                let atom = &atoms[j];
                match &atom.kind {
                    AtomKind::Char(c) => {
                        if !text.text.is_empty() && text.source.is_some() != atom.source.is_some() {
                            flush_text(out, &mut text, at, st);
                        }
                        if text.text.is_empty() {
                            text.x = *pen;
                            text.start = self.chars;
                            text.source = atom.source;
                        } else if let (Some(at), Some(source)) = (text.source, atom.source)
                            && source != text.next
                        {
                            let k = text.advances.len() as u32;
                            text.jumps.push((k, source.saturating_sub(at)));
                        }
                        text.next = atom.source.map_or(text.next, |s| s + c.len_utf8() as u32);
                        text.text.push(*c);
                        text.advances.push(atom.width);
                        self.text.push(*c);
                        self.chars += 1;
                    }
                    AtomKind::Image { path, h } => {
                        flush_text(out, &mut text, at, st);
                        out.push(Item::Image {
                            rect: Rect::new(*pen, baseline - h, atom.width, *h),
                            path: path.clone(),
                            at: atom.source.map(|s| (self.chars, s)),
                        });
                    }
                    AtomKind::Math { b, tex } => {
                        flush_text(out, &mut text, at, st);
                        let x = *pen;
                        out.extend(b.items.iter().map(|item| item.moved(x, baseline, 0)));
                        // 公式中没有可定位的字：点击公式时光标移到公式的原文处。
                        if let Some(source) = atom.source {
                            out.push(Item::Spot {
                                rect: Rect::new(x, baseline - b.asc, atom.width, b.asc + b.desc),
                                at: (self.chars, source),
                            });
                        }
                        self.text.push_str(tex);
                        self.chars += tex.chars().count();
                    }
                    AtomKind::Pad | AtomKind::Newline => flush_text(out, &mut text, at, st),
                }
                *pen += atom.width;
                j += 1;
            }
            flush_text(out, &mut text, at, st);
            // 末尾的空格不算进底色、删除线和链接的范围。
            let trailing: f32 = atoms[i..j]
                .iter()
                .rev()
                .take_while(|a| a.space)
                .map(|a| a.width)
                .sum();
            let end = *pen - trailing;
            if st.flags & Style::CODE != 0 && end > start {
                let m = self.frame.metrics(st.font, st.size);
                let pad = st.size * 0.2;
                let rect = Rect::new(
                    start,
                    baseline - m.ascent - pad,
                    end - start,
                    m.ascent + m.descent + pad * 2.0,
                );
                // 底色画在这一段的文字下面。
                let fill = Item::Fill {
                    rect,
                    color: self.colors.code_inline,
                    radius: 4.0,
                };
                out.insert(group, fill);
            }
            if st.flags & Style::MARK != 0 && end > start {
                let m = self.frame.metrics(st.font, st.size);
                let pad = st.size * 0.1;
                let rect = Rect::new(
                    start,
                    baseline - m.ascent - pad,
                    end - start,
                    m.ascent + m.descent + pad * 2.0,
                );
                // 高亮底色：深色主题用 30% 不透明的暗黄，浅色主题用浅黄。
                let color = if self.dark {
                    Color::hex(0xbb8009).alpha(0.3)
                } else {
                    Color::hex(0xfff8c5)
                };
                out.insert(
                    group,
                    Item::Fill {
                        rect,
                        color,
                        radius: 2.0,
                    },
                );
            }
            if st.flags & Style::UNDERLINE != 0 && end > start {
                let thick = (st.size / 16.0).max(1.0);
                out.push(Item::Fill {
                    rect: Rect::new(start, baseline + st.size * 0.12, end - start, thick),
                    color: st.color,
                    radius: 0.0,
                });
            }
            if st.flags & Style::STRIKE != 0 && end > start {
                let thick = (st.size / 16.0).max(1.0);
                out.push(Item::Fill {
                    rect: Rect::new(start, baseline - st.size * 0.3, end - start, thick),
                    color: st.color,
                    radius: 0.0,
                });
            }
            if st.link != 0
                && let Some(url) = inline.links.get(st.link as usize - 1)
            {
                // 链接下划线：细、半透明，主题把链接色设成与正文相同时也能看出可点。
                if st.flags & Style::UNDERLINE == 0 && end > start {
                    out.push(Item::Fill {
                        rect: Rect::new(start, baseline + st.size * 0.14, end - start, (st.size / 18.0).max(1.0)),
                        color: st.color.alpha(0.45),
                        radius: 0.0,
                    });
                }
                out.push(Item::Link {
                    rect: Rect::new(start, top, (end - start).max(1.0), height),
                    url: url.as_str().into(),
                });
            }
            i = j;
        }
    }

    /// 返回一段行内文字的测量结果：最长的不能断开的一段有多宽、整段不换行有多宽（逻辑像素），
    /// 表格按它分列宽。
    pub(crate) fn measure_raw(&mut self, inline: &Inline, para: Para) -> (f32, f32) {
        let (atoms, _) = self.atoms(inline, para, f32::INFINITY);
        let (mut longest_word, mut word, mut line, mut longest_line) = (0f32, 0f32, 0f32, 0f32);
        for atom in &atoms {
            if matches!(atom.kind, AtomKind::Newline) {
                longest_line = longest_line.max(line);
                line = 0.0;
                word = 0.0;
                continue;
            }
            if atom.brk {
                word = 0.0;
            }
            if !atom.space {
                word += atom.width;
            }
            longest_word = longest_word.max(word);
            line += atom.width;
        }
        (longest_word, longest_line.max(line))
    }
}
