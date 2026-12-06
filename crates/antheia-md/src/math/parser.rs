// 移植自 Winc（Apache-2.0），原文件 crates/winc-preview/src/markdown/math.rs。

use super::*;

impl Parser {
    pub(super) fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    pub(super) fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    /// 一格一格、逐行读到 `\end` 或者结尾。
    ///
    /// 末尾 `\\` 留下的空行不保留。
    pub(super) fn rows(&mut self) -> Vec<Vec<Node>> {
        let mut rows: Vec<Vec<Node>> = vec![Vec::new()];
        loop {
            let (cell, end) = self.row(Stop::Cell);
            if let Some(row) = rows.last_mut() {
                row.push(cell);
            }
            match end {
                End::Column => {}
                End::Line => rows.push(Vec::new()),
                End::Done => break,
            }
        }
        if rows.len() > 1
            && rows
                .last()
                .is_some_and(|r| r.len() == 1 && r[0] == Node::empty())
        {
            rows.pop();
        }
        rows
    }

    /// 读一个命令名（`\` 已经读过）：一串字母，或者一个别的字。
    pub(super) fn command(&mut self) -> String {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.at += 1;
        }
        if self.at == start && self.at < self.chars.len() {
            self.at += 1;
        }
        let name: String = self.chars[start..self.at].iter().collect();
        // `\operatorname*` 这类：星号算在名字里。
        if self.peek() == Some('*') && name.chars().all(|c| c.is_ascii_alphabetic()) {
            self.at += 1;
            return name + "*";
        }
        name
    }

    /// 解析一串，到 `stop` 为止，并把结束的记号读掉。
    pub(super) fn row(&mut self, stop: Stop) -> (Node, End) {
        if self.depth >= MAX_DEPTH {
            return (self.rest(), End::Done);
        }
        self.depth += 1;
        let row = self.nodes(stop);
        self.depth -= 1;
        row
    }

    /// 解析 [`Parser::row`] 的内容；调用方已经计入这一层嵌套。
    pub(super) fn nodes(&mut self, stop: Stop) -> (Node, End) {
        let mut nodes: Vec<Node> = Vec::new();
        loop {
            self.skip_space();
            let Some(c) = self.peek() else {
                return (Node::Row(nodes), End::Done);
            };
            self.at += 1;
            match c {
                '}' if stop == Stop::Brace => break,
                ']' if stop == Stop::Bracket => break,
                '&' if stop == Stop::Cell => return (Node::Row(nodes), End::Column),
                '{' => {
                    let (group, _) = self.row(Stop::Brace);
                    nodes.push(group);
                }
                '^' | '_' => {
                    let arg = self.argument();
                    attach(&mut nodes, c == '^', arg);
                }
                '\'' => {
                    // 撇号 ′ 本身画在高处，不再当上标抬高；几个连着的合成一个，接在
                    // 前一个节点后面（`f'(x)`、`f''^2`）。
                    let mut primes = String::from('′');
                    while self.peek() == Some('\'') {
                        self.at += 1;
                        primes.push('′');
                    }
                    let base = nodes.pop().unwrap_or_else(Node::empty);
                    nodes.push(Node::Row(vec![
                        base,
                        Node::Sym(primes, Class::Ord, Font::Roman),
                    ]));
                }
                '\\' => {
                    let name = self.command();
                    match name.as_str() {
                        "\\" if stop == Stop::Cell => {
                            // `\\[2pt]` 这类行距：忽略。
                            if self.peek() == Some('[') {
                                self.skip_to(']');
                            }
                            return (Node::Row(nodes), End::Line);
                        }
                        "end" if stop == Stop::Cell => {
                            self.group_text();
                            return (Node::Row(nodes), End::Done);
                        }
                        "right" if stop == Stop::Right => {
                            self.right = self.delimiter();
                            return (Node::Row(nodes), End::Done);
                        }
                        "displaystyle" | "textstyle" | "scriptstyle" => {
                            let (rest, end) = self.row(stop);
                            nodes.push(Node::Style(name == "displaystyle", Box::new(rest)));
                            return (Node::Row(nodes), end);
                        }
                        "color" => {
                            let color = self.group_text();
                            // 两种写法：`\color{red}{x}`，或者 `\color{red}` 之后的全部内容。
                            self.skip_space();
                            if self.peek() == Some('{') {
                                let arg = self.argument();
                                nodes.push(Node::Color(color, Box::new(arg)));
                            } else {
                                let (rest, end) = self.row(stop);
                                nodes.push(Node::Color(color, Box::new(rest)));
                                return (Node::Row(nodes), end);
                            }
                        }
                        "limits" | "nolimits" => {
                            if let Some(Node::Op(_, _, limits)) = nodes.last_mut() {
                                *limits = Some(name == "limits");
                            }
                        }
                        _ => {
                            let node = self.command_node(&name);
                            nodes.push(node);
                        }
                    }
                }
                c => nodes.push(symbol(c)),
            }
        }
        (Node::Row(nodes), End::Done)
    }

    /// 嵌套超过 [`MAX_DEPTH`] 层时调用：剩余的原文不再解析，原样显示为红色文字。
    pub(super) fn rest(&mut self) -> Node {
        let text = self.chars[self.at..].iter().collect();
        self.at = self.chars.len();
        Node::Error(text)
    }

    /// 跳到 `close` 之后。
    pub(super) fn skip_to(&mut self, close: char) {
        while let Some(c) = self.peek() {
            self.at += 1;
            if c == close {
                break;
            }
        }
    }

    /// `{…}` 里的原文（不解析）；不是 `{` 开头时取一个字。
    pub(super) fn group_text(&mut self) -> String {
        self.skip_space();
        if self.peek() != Some('{') {
            return self
                .peek()
                .map(|c| {
                    self.at += 1;
                    c.to_string()
                })
                .unwrap_or_default();
        }
        self.at += 1;
        let start = self.at;
        let mut depth = 1;
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                '\\' => self.at += 1,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return self.chars[start..self.at - 1].iter().collect();
                    }
                }
                _ => {}
            }
        }
        self.chars[start..].iter().collect()
    }

    /// 一个参数：`{…}` 一组，或者一个符号、一个命令。
    pub(super) fn argument(&mut self) -> Node {
        self.skip_space();
        let Some(c) = self.peek() else {
            return Node::empty();
        };
        // 命令的参数也是命令（`\hat\hat x`）时不经过 `row`，因此在这里计入一层。
        if c == '\\' && self.depth >= MAX_DEPTH {
            return self.rest();
        }
        self.at += 1;
        match c {
            '{' => self.row(Stop::Brace).0,
            '\\' => {
                let name = self.command();
                self.depth += 1;
                let node = self.command_node(&name);
                self.depth -= 1;
                node
            }
            c => symbol(c),
        }
    }

    /// 可选参数 `[…]`。
    pub(super) fn optional(&mut self) -> Option<Node> {
        self.skip_space();
        (self.peek() == Some('[')).then(|| {
            self.at += 1;
            self.row(Stop::Bracket).0
        })
    }

    /// `\left`、`\big` 后面的括号。
    pub(super) fn delimiter(&mut self) -> String {
        self.skip_space();
        let Some(c) = self.peek() else {
            return String::new();
        };
        self.at += 1;
        if c != '\\' {
            return if c == '.' {
                String::new()
            } else {
                c.to_string()
            };
        }
        let name = self.command();
        match name.as_str() {
            "{" | "lbrace" => "{".into(),
            "}" | "rbrace" => "}".into(),
            "|" | "Vert" => "‖".into(),
            "vert" => "|".into(),
            "langle" => "⟨".into(),
            "rangle" => "⟩".into(),
            "lfloor" => "⌊".into(),
            "rfloor" => "⌋".into(),
            "lceil" => "⌈".into(),
            "rceil" => "⌉".into(),
            "backslash" => "\\".into(),
            _ => lookup(&name).map(|(s, _)| s.to_owned()).unwrap_or_default(),
        }
    }

    /// 读完名字的命令 `name`，生成一个节点。
    pub(super) fn command_node(&mut self, name: &str) -> Node {
        let boxed = |n: Node| Box::new(n);
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" | "binom" | "dbinom" | "tbinom" => {
                let num = self.argument();
                let den = self.argument();
                let size = match name {
                    "dfrac" | "cfrac" | "dbinom" => Some(true),
                    "tfrac" | "tbinom" => Some(false),
                    _ => None,
                };
                Node::Frac(boxed(num), boxed(den), !name.ends_with("binom"), size)
            }
            "sqrt" => {
                let index = self.optional().map(Box::new);
                Node::Sqrt(index, boxed(self.argument()))
            }
            "left" => {
                let left = self.delimiter();
                let (body, _) = self.row(Stop::Right);
                Node::Fenced(left, boxed(body), std::mem::take(&mut self.right))
            }
            "right" => Node::Error("\\right".into()),
            "middle" => Node::Big(self.delimiter(), 2, Class::Rel),
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr"
            | "Bigr" | "biggr" | "Biggr" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                let level = match name.trim_end_matches(['l', 'r', 'm']) {
                    "big" => 1,
                    "Big" => 2,
                    "bigg" => 3,
                    _ => 4,
                };
                let class = match name.chars().last() {
                    Some('l') => Class::Open,
                    Some('r') => Class::Close,
                    Some('m') => Class::Rel,
                    _ => Class::Ord,
                };
                Node::Big(self.delimiter(), level, class)
            }
            "text" | "textrm" | "textnormal" | "mbox" | "textup" | "hbox" => {
                Node::Sym(self.group_text().replace('~', " "), Class::Ord, Font::Text)
            }
            "textbf" => Node::Sym(self.group_text(), Class::Ord, Font::Bold),
            "textit" | "emph" => Node::Sym(self.group_text(), Class::Ord, Font::Italic),
            "texttt" => Node::Sym(self.group_text(), Class::Ord, Font::Mono),
            "operatorname" | "operatorname*" => {
                let text = self.group_text();
                // 不带星号的上下标写在右边，带星号的和 `\lim` 一样。
                Node::Op(text, false, (!name.ends_with('*')).then_some(false))
            }
            "mathop" => {
                let arg = self.argument();
                Node::Class(Class::Op, boxed(arg))
            }
            "mathrel" | "mathbin" | "mathord" | "mathopen" | "mathclose" | "mathpunct" => {
                let class = match name {
                    "mathrel" => Class::Rel,
                    "mathbin" => Class::Bin,
                    "mathopen" => Class::Open,
                    "mathclose" => Class::Close,
                    "mathpunct" => Class::Punct,
                    _ => Class::Ord,
                };
                Node::Class(class, boxed(self.argument()))
            }
            "mathrm" | "mathup" | "rm" => restyle(self.argument(), Font::Roman),
            "mathit" | "it" => restyle(self.argument(), Font::Italic),
            "mathbf" | "bf" | "textbf*" => restyle(self.argument(), Font::Bold),
            "boldsymbol" | "bm" | "pmb" | "mathbfit" => restyle(self.argument(), Font::BoldItalic),
            "mathtt" => restyle(self.argument(), Font::Mono),
            "mathsf" => restyle(self.argument(), Font::Text),
            "mathbb" | "Bbb" => alphabet(self.argument(), double_struck),
            "mathcal" | "mathscr" => alphabet(self.argument(), script),
            "mathfrak" => alphabet(self.argument(), fraktur),
            "hat" | "widehat" => Node::Accent(Accent::Hat, boxed(self.argument())),
            "check" | "widecheck" => Node::Accent(Accent::Check, boxed(self.argument())),
            "tilde" | "widetilde" => Node::Accent(Accent::Tilde, boxed(self.argument())),
            "bar" | "overline" => Node::Accent(Accent::Bar, boxed(self.argument())),
            "underline" => Node::Accent(Accent::Underline, boxed(self.argument())),
            "vec" | "overrightarrow" => Node::Accent(Accent::Vec, boxed(self.argument())),
            "overleftarrow" => Node::Accent(Accent::LeftArrow, boxed(self.argument())),
            "dot" => Node::Accent(Accent::Dot, boxed(self.argument())),
            "ddot" => Node::Accent(Accent::DDot, boxed(self.argument())),
            "overbrace" => Node::Accent(Accent::OverBrace, boxed(self.argument())),
            "underbrace" => Node::Accent(Accent::UnderBrace, boxed(self.argument())),
            "overset" | "stackrel" => {
                let over = self.argument();
                let base = self.argument();
                Node::Class(
                    Class::Rel,
                    boxed(Node::Stack(boxed(base), Some(boxed(over)), None)),
                )
            }
            "underset" => {
                let under = self.argument();
                let base = self.argument();
                Node::Stack(boxed(base), None, Some(boxed(under)))
            }
            "boxed" | "fbox" => Node::Boxed(boxed(self.argument())),
            "phantom" | "hphantom" => Node::Phantom(boxed(self.argument())),
            "vphantom" | "label" | "nonumber" | "notag" => {
                if name == "vphantom" || name == "label" {
                    self.argument();
                }
                Node::empty()
            }
            "cancel" | "bcancel" | "xcancel" | "smash" | "mathstrut" | "underleftarrow" => {
                if name == "mathstrut" {
                    Node::empty()
                } else {
                    self.argument()
                }
            }
            "textcolor" => {
                let color = self.group_text();
                Node::Color(color, boxed(self.argument()))
            }
            "tag" | "tag*" => {
                let text = self.group_text();
                let shown = if name == "tag" {
                    format!("({text})")
                } else {
                    text
                };
                Node::Row(vec![
                    Node::Space(36),
                    Node::Sym(shown, Class::Ord, Font::Text),
                ])
            }
            "hspace" | "hspace*" | "kern" | "mkern" | "mskip" | "hskip" => {
                self.group_text();
                Node::Space(6)
            }
            "not" => {
                let next = self.argument();
                match next {
                    Node::Sym(s, class, font) => Node::Sym(negate(&s), class, font),
                    other => Node::Row(vec![
                        other,
                        Node::Sym("\u{338}".into(), Class::Rel, Font::Roman),
                    ]),
                }
            }
            "begin" => self.environment(),
            "end" => {
                self.group_text();
                Node::empty()
            }
            "," | "thinspace" => Node::Space(3),
            ":" | ">" | "medspace" => Node::Space(4),
            ";" | "thickspace" => Node::Space(5),
            "!" | "negthinspace" => Node::Space(0),
            " " | "space" | "nobreakspace" => Node::Space(4),
            "quad" => Node::Space(18),
            "qquad" => Node::Space(36),
            "enspace" => Node::Space(9),
            _ => match lookup(name) {
                Some((text, kind)) => match kind {
                    Kind::Sym(class, font) => Node::Sym(text.to_owned(), class, font),
                    Kind::BigOp(limits) => {
                        Node::Op(text.to_owned(), true, (!limits).then_some(false))
                    }
                    Kind::Func(limits) => {
                        Node::Op(text.to_owned(), false, (!limits).then_some(false))
                    }
                },
                None => Node::Error(format!("\\{name}")),
            },
        }
    }

    /// `\begin{…}` 之后：环境的名字、内容，直到 `\end{…}` 为止。
    pub(super) fn environment(&mut self) -> Node {
        let name = self.group_text();
        let name = name.trim_end_matches('*');
        // `array` 写了列格式 `{lcr}`；`alignat` 写了列数。
        let mut align: Vec<char> = Vec::new();
        if name == "array" || name == "alignat" || name == "subarray" {
            let spec = self.group_text();
            align = spec
                .chars()
                .filter(|c| matches!(c, 'l' | 'c' | 'r'))
                .collect();
        }
        let rows = self.rows();
        let (left, right) = match name {
            "pmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "Bmatrix" => ("{", "}"),
            "vmatrix" => ("|", "|"),
            "Vmatrix" => ("‖", "‖"),
            "cases" | "dcases" => ("{", ""),
            "rcases" => ("", "}"),
            _ => ("", ""),
        };
        let aligned = matches!(
            name,
            "aligned" | "align" | "alignat" | "alignedat" | "split" | "eqnarray" | "flalign"
        );
        if align.is_empty() {
            align = match name {
                "cases" | "dcases" | "rcases" => vec!['l', 'l'],
                _ if aligned => vec!['r', 'l'],
                _ => vec!['c'],
            };
        }
        Node::Grid(Grid {
            rows,
            align,
            left: left.into(),
            right: right.into(),
            gap: !aligned,
            display: aligned || matches!(name, "gather" | "gathered" | "equation" | "dcases"),
        })
    }
}
