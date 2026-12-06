// 移植自 Winc（Apache-2.0），原文件 crates/winc-preview/src/markdown/mermaid.rs；按职责拆分。

use super::*;

/// 解析流程图的正文；连线超过 `MAX_EDGES` 条时返回 `None`。
pub(super) fn flowchart(dir: Dir, lines: &[&str]) -> Option<Flow> {
    let mut b = FlowBuilder {
        flow: Flow {
            dir,
            nodes: Vec::new(),
            edges: Vec::new(),
            groups: Vec::new(),
        },
        open: Vec::new(),
        ids: HashMap::new(),
    };
    for line in lines {
        for statement in line.split(';') {
            b.statement(statement.trim());
        }
    }
    b.finish()
}

pub(super) struct FlowBuilder {
    pub(super) flow: Flow,
    /// 尚未遇到 `end` 的 `subgraph`，内容为 [`Flow::groups`] 的序号，用于确定嵌套层级。
    pub(super) open: Vec<usize>,
    /// 节点名到 [`Flow::nodes`] 中序号的对应关系。
    ///
    pub(super) ids: HashMap<String, usize>,
}

impl FlowBuilder {
    /// 整理子图成员并返回流程图；连线超过 `MAX_EDGES` 条时返回 `None`。
    pub(super) fn finish(mut self) -> Option<Flow> {
        if self.flow.edges.len() > MAX_EDGES {
            return None;
        }
        // 子图的成员也算进外面的子图。
        let groups = &mut self.flow.groups;
        for g in groups.iter_mut() {
            g.members.sort_unstable();
            g.members.dedup();
        }
        self.flow.groups.retain(|g| !g.members.is_empty());
        Some(self.flow)
    }

    /// 名字是 `id` 的节点，没有时新建一个（形状、文字先按名字）。
    pub(super) fn node(&mut self, id: &str) -> usize {
        let i = match self.ids.get(id) {
            Some(&i) => i,
            None => {
                self.flow.nodes.push(Node {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    shape: Shape::Rect,
                });
                let i = self.flow.nodes.len() - 1;
                self.ids.insert(id.to_owned(), i);
                i
            }
        };
        for &g in &self.open {
            self.flow.groups[g].members.push(i);
        }
        i
    }

    pub(super) fn statement(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let word = s.split_whitespace().next().unwrap_or("");
        match word {
            "subgraph" => {
                let rest = s["subgraph".len()..].trim();
                // `subgraph id [标题]`、`subgraph id["标题"]`、`subgraph 标题`。
                let title = match rest.find('[') {
                    Some(i) if rest.ends_with(']') => label(&rest[i + 1..rest.len() - 1]),
                    _ => label(rest),
                };
                self.flow.groups.push(Group {
                    title,
                    members: Vec::new(),
                });
                self.open.push(self.flow.groups.len() - 1);
                return;
            }
            "end" => {
                self.open.pop();
                return;
            }
            "classDef" | "class" | "style" | "linkStyle" | "click" | "direction" | "accTitle"
            | "accDescr" => return,
            _ => {}
        }
        // 一串：节点组 (连线 节点组)*。
        let mut rest = s;
        let Some((mut prev, after)) = self.nodes(rest) else {
            return;
        };
        rest = after;
        while let Some((spec, after)) = edge(rest) {
            let Some((next, after)) = self.nodes(after) else {
                break;
            };
            for &from in &prev {
                for &to in &next {
                    // 已经超过上限，整张图不画（见 [`FlowBuilder::finish`]），不必再生成。
                    if self.flow.edges.len() > MAX_EDGES {
                        return;
                    }
                    self.flow.edges.push(Edge {
                        from,
                        to,
                        ..spec.clone()
                    });
                }
            }
            prev = next;
            rest = after;
        }
    }

    /// `A & B[文字] & C` 这样的一组节点，返回序号和后面剩下的。
    pub(super) fn nodes<'s>(&mut self, s: &'s str) -> Option<(Vec<usize>, &'s str)> {
        let mut out = Vec::new();
        let mut rest = s.trim_start();
        loop {
            let (i, after) = self.one_node(rest)?;
            out.push(i);
            rest = after.trim_start();
            match rest.strip_prefix('&') {
                Some(after) => rest = after.trim_start(),
                None => return Some((out, rest)),
            }
        }
    }

    /// 一个节点：名字，后面可以跟形状括号和文字、`:::类名`。
    pub(super) fn one_node<'s>(&mut self, s: &'s str) -> Option<(usize, &'s str)> {
        let end = id_end(s);
        if end == 0 {
            return None;
        }
        let id = &s[..end];
        let mut rest = &s[end..];
        let i = self.node(id);
        if let Some((shape, text, after)) = shape(rest) {
            let node = &mut self.flow.nodes[i];
            node.shape = shape;
            node.label = label(text);
            rest = after;
        }
        if let Some(after) = rest.strip_prefix(":::") {
            rest = &after[id_end(after)..];
        }
        Some((i, rest))
    }
}

/// 节点名字到哪里为止：字母、数字、`_`、非 ASCII 的字；`-` 后面接字母数字时也算（`my-node`），
/// 接 `-`、`.`、`>` 是连线。
pub(super) fn id_end(s: &str) -> usize {
    let mut end = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|&(_, n)| n);
        let ok = c.is_alphanumeric()
            || c == '_'
            || (c == '-' && i > 0 && next.is_some_and(|n| n.is_alphanumeric() || n == '_'))
            || (c == '.' && i > 0 && next.is_some_and(char::is_alphanumeric));
        if !ok {
            break;
        }
        end = i + c.len_utf8();
    }
    end
}

/// 节点名字后面的形状括号：形状、里面的文字、后面剩下的。
pub(super) fn shape(s: &str) -> Option<(Shape, &str, &str)> {
    // 长的开头先认。
    const SHAPES: &[(&str, &str, Shape)] = &[
        ("(((", ")))", Shape::DoubleCircle),
        ("((", "))", Shape::Circle),
        ("([", "])", Shape::Stadium),
        ("[[", "]]", Shape::Subroutine),
        ("[(", ")]", Shape::Cylinder),
        ("{{", "}}", Shape::Hexagon),
        ("[/", "/]", Shape::Lean),
        ("[/", "\\]", Shape::Trapezoid),
        ("[\\", "\\]", Shape::LeanLeft),
        ("[\\", "/]", Shape::TrapezoidDown),
        ("{", "}", Shape::Diamond),
        ("(", ")", Shape::Round),
        ("[", "]", Shape::Rect),
        (">", "]", Shape::Asym),
    ];
    for &(open, close, shape) in SHAPES {
        let Some(after) = s.strip_prefix(open) else {
            continue;
        };
        // 文字里有引号时，引号里的括号不算。
        let text_end = if after.trim_start().starts_with('"') {
            let start = after.find('"')? + 1;
            start + after[start..].find('"')? + 1
        } else {
            0
        };
        let Some(i) = after[text_end..].find(close).map(|i| i + text_end) else {
            continue;
        };
        // `[/文字/]` 和 `[/文字\]` 开头一样：找到的收尾里面不能再有另一种收尾。
        if (open == "[/" || open == "[\\") && after[..i].contains(['/', '\\']) && text_end == 0 {
            let other = if close.starts_with('/') { "\\]" } else { "/]" };
            if after.find(other).is_some_and(|j| j < i) {
                continue;
            }
        }
        return Some((shape, &after[..i], &after[i + close.len()..]));
    }
    None
}

/// 一条连线（及上面的文字）：样子和后面剩下的。
pub(super) fn edge(s: &str) -> Option<(Edge, &str)> {
    let s = s.trim_start();
    let mut rest = s;
    let mut tail = Head::None;
    for (mark, head) in [('<', Head::Arrow), ('o', Head::Circle), ('x', Head::Cross)] {
        if let Some(after) = rest.strip_prefix(mark)
            && after.starts_with(['-', '=', '.'])
        {
            tail = head;
            rest = after;
            break;
        }
    }
    let body_len = rest
        .find(|c: char| !matches!(c, '-' | '=' | '.' | '~'))
        .unwrap_or(rest.len());
    if body_len < 2 && !rest.starts_with("-.") {
        return None;
    }
    let mut body = rest[..body_len].to_owned();
    rest = &rest[body_len..];
    let mut head = arrow_head(&mut rest);
    let mut text = String::new();
    // `-- 文字 -->`、`== 文字 ==>`、`-. 文字 .->`：开头没有箭头，后面是空白和文字。
    if head == Head::None
        && matches!(body.as_str(), "--" | "==" | "-.")
        && rest.starts_with(char::is_whitespace)
        && let Some((label_end, close_start, close_len)) = closing(rest)
    {
        text = label(&rest[..label_end]);
        body.push_str(&rest[close_start..close_start + close_len]);
        rest = &rest[close_start + close_len..];
        head = arrow_head(&mut rest);
    }
    // `-->|文字|`。
    let trimmed = rest.trim_start();
    if let Some(after) = trimmed.strip_prefix('|')
        && let Some(end) = after.find('|')
    {
        text = label(&after[..end]);
        rest = &after[end + 1..];
    }
    let line = if body.contains('~') {
        Line::Hidden
    } else if body.contains('.') {
        Line::Dotted
    } else if body.contains('=') {
        Line::Thick
    } else {
        Line::Solid
    };
    let dashes = body.chars().filter(|&c| c == '-' || c == '=').count();
    Some((
        Edge {
            from: 0,
            to: 0,
            label: text,
            line,
            head,
            tail,
            span: dashes.saturating_sub(2).max(1),
        },
        rest,
    ))
}

/// 连线末尾的线头：`>`、`o`、`x`（后面是空白或节点时才算）。
pub(super) fn arrow_head(rest: &mut &str) -> Head {
    if let Some(after) = rest.strip_prefix('>') {
        *rest = after;
        return Head::Arrow;
    }
    for (mark, head) in [('o', Head::Circle), ('x', Head::Cross)] {
        if let Some(after) = rest.strip_prefix(mark)
            && after.starts_with(char::is_whitespace)
        {
            *rest = after;
            return head;
        }
    }
    Head::None
}

/// `-- 文字 -->` 里文字后面的收尾：返回（文字的长度，收尾的开头、长度）。
pub(super) fn closing(s: &str) -> Option<(usize, usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        let c = bytes[i];
        if matches!(c, b'-' | b'=' | b'.') && matches!(bytes[i + 1], b'-' | b'=' | b'.' | b'>') {
            let len = s[i..]
                .find(|c: char| !matches!(c, '-' | '=' | '.'))
                .unwrap_or(s.len() - i);
            return Some((i, i, len));
        }
        i += 1;
    }
    None
}
