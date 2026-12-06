// 移植自 Winc（Apache-2.0），原文件 crates/winc-preview/src/markdown/mermaid.rs；按职责拆分。

use super::*;

/// 解析状态图的正文，排成流程图：状态是圆角框，`[*]` 是开始、结束的圆点，`state X { … }`
/// 是外面的框；连线超过 [`MAX_EDGES`] 条时返回 `None`。
pub(super) fn state(lines: &[&str]) -> Option<Flow> {
    let mut b = FlowBuilder {
        flow: Flow {
            dir: Dir::Down,
            nodes: Vec::new(),
            edges: Vec::new(),
            groups: Vec::new(),
        },
        open: Vec::new(),
        ids: HashMap::new(),
    };
    // `[*]` 在每层框里各是一对开始、结束。
    let mut scope = String::new();
    let state_node = |b: &mut FlowBuilder, name: &str, scope: &str, start: bool| -> usize {
        if name == "[*]" {
            let id = format!("[*]{}{scope}", if start { "start" } else { "end" });
            let i = b.node(&id);
            let node = &mut b.flow.nodes[i];
            node.shape = if start { Shape::Start } else { Shape::End };
            node.label = String::new();
            i
        } else {
            let i = b.node(name);
            let node = &mut b.flow.nodes[i];
            if node.shape == Shape::Rect {
                node.shape = Shape::Round;
            }
            i
        }
    };
    let mut scopes: Vec<String> = Vec::new();
    for line in lines {
        let line = line.trim();
        if let Some(dir) = line.strip_prefix("direction ") {
            if scopes.is_empty() {
                b.flow.dir = direction(dir);
            }
            continue;
        }
        if line == "}" {
            b.open.pop();
            scope = scopes.pop().unwrap_or_default();
            continue;
        }
        if line == "--"
            || line.starts_with("note ")
            || line.starts_with("classDef ")
            || line.starts_with("class ")
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("state ") {
            let rest = rest.trim();
            // `state "说明" as S`、`state S <<choice>>`、`state S {`。
            if let Some(name) = rest.strip_suffix('{') {
                let name = name.trim();
                let (title, id) = match name.split_once(" as ") {
                    Some((t, id)) => (label(t), id.trim().to_owned()),
                    None => (label(name), name.to_owned()),
                };
                let i = state_node(&mut b, &id, &scope, false);
                b.flow.groups.push(Group {
                    title,
                    members: vec![i],
                });
                b.open.push(b.flow.groups.len() - 1);
                scopes.push(std::mem::replace(&mut scope, format!("@{id}")));
                continue;
            }
            if let Some((t, id)) = rest.split_once(" as ") {
                let i = state_node(&mut b, id.trim(), &scope, false);
                b.flow.nodes[i].label = label(t);
                continue;
            }
            let (id, kind) = rest.split_once("<<").unwrap_or((rest, ""));
            let i = state_node(&mut b, id.trim(), &scope, false);
            let node = &mut b.flow.nodes[i];
            if kind.starts_with("choice") {
                node.shape = Shape::Diamond;
                node.label = String::new();
            } else if kind.starts_with("fork") || kind.starts_with("join") {
                node.shape = Shape::Bar;
                node.label = String::new();
            }
            continue;
        }
        // `A --> B : 文字`。
        if let Some((from, rest)) = line.split_once("-->") {
            let (to, text) = rest.split_once(':').unwrap_or((rest, ""));
            let from = state_node(&mut b, from.trim(), &scope, true);
            let to = state_node(&mut b, to.trim(), &scope, false);
            b.flow.edges.push(Edge {
                from,
                to,
                label: label(text),
                line: Line::Solid,
                head: Head::Arrow,
                tail: Head::None,
                span: 1,
            });
            continue;
        }
        // `S : 说明`：说明另起一行接在名字后面。
        if let Some((id, text)) = line.split_once(':') {
            let i = state_node(&mut b, id.trim(), &scope, false);
            let node = &mut b.flow.nodes[i];
            let text = label(text);
            if node.label == node.id {
                node.label = text;
            } else {
                node.label = format!("{}\n{text}", node.label);
            }
            continue;
        }
        if id_end(line) == line.len() {
            state_node(&mut b, line, &scope, false);
        }
    }
    b.finish()
}

/// 解析时序图的正文。
pub(super) fn sequence(lines: &[&str]) -> Sequence {
    let mut seq = Sequence {
        actors: Vec::new(),
        events: Vec::new(),
        numbered: false,
        title: None,
    };
    pub(super) fn actor(seq: &mut Sequence, id: &str) -> usize {
        let id = id.trim();
        match seq.actors.iter().position(|a| a.id == id) {
            Some(i) => i,
            None => {
                seq.actors.push(Actor {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    person: false,
                });
                seq.actors.len() - 1
            }
        }
    }
    for line in lines {
        let line = line.trim();
        let (word, rest) = line
            .split_once(char::is_whitespace)
            .map_or((line, ""), |(w, r)| (w, r.trim()));
        match word {
            "participant" | "actor" => {
                let (id, name) = rest.split_once(" as ").unwrap_or((rest, rest));
                let i = actor(&mut seq, id);
                seq.actors[i].label = label(name);
                seq.actors[i].person = word == "actor";
                continue;
            }
            "autonumber" => {
                seq.numbered = true;
                continue;
            }
            "title" => {
                seq.title = Some(label(rest.trim_start_matches(':')));
                continue;
            }
            "activate" | "deactivate" => {
                let i = actor(&mut seq, rest);
                seq.events.push(Event::Activate(i, word == "activate"));
                continue;
            }
            "loop" | "alt" | "opt" | "par" | "critical" | "break" | "rect" => {
                seq.events.push(Event::Begin(word.to_owned(), label(rest)));
                continue;
            }
            "else" | "and" | "option" => {
                seq.events.push(Event::Divide(label(rest)));
                continue;
            }
            "end" => {
                seq.events.push(Event::End);
                continue;
            }
            "box" | "create" | "destroy" | "links" | "link" | "properties" | "details" => continue,
            _ => {}
        }
        if word.eq_ignore_ascii_case("note") {
            let (place, text) = rest.split_once(':').unwrap_or((rest, ""));
            let place = place.trim();
            // 方位关键字不区分大小写，参与者的名字保持原样。
            let after = |prefix: &str| {
                place
                    .get(..prefix.len())
                    .filter(|p| p.eq_ignore_ascii_case(prefix))
                    .map(|_| &place[prefix.len()..])
            };
            let (side, who) = if let Some(w) = after("left of") {
                (Side::Left, w)
            } else if let Some(w) = after("right of") {
                (Side::Right, w)
            } else {
                (Side::Over, after("over").unwrap_or(place))
            };
            let (a, b) = who.split_once(',').unwrap_or((who, who));
            let a = actor(&mut seq, a);
            let b = actor(&mut seq, b);
            seq.events.push(Event::Note {
                side,
                actors: (a, b),
                text: label(text),
            });
            continue;
        }
        if let Some(event) = message(&mut seq, line, actor) {
            seq.events.push(event);
        }
    }
    seq
}

/// 一条消息 `A->>+B: 文字`。
pub(super) fn message(
    seq: &mut Sequence,
    line: &str,
    actor: fn(&mut Sequence, &str) -> usize,
) -> Option<Event> {
    // 长的箭头先认。
    const ARROWS: &[(&str, bool, Arrow, bool)] = &[
        ("<<-->>", true, Arrow::Filled, true),
        ("<<->>", false, Arrow::Filled, true),
        ("-->>", true, Arrow::Filled, false),
        ("->>", false, Arrow::Filled, false),
        ("--x", true, Arrow::Cross, false),
        ("-x", false, Arrow::Cross, false),
        ("--)", true, Arrow::Open, false),
        ("-)", false, Arrow::Open, false),
        ("-->", true, Arrow::Plain, false),
        ("->", false, Arrow::Plain, false),
    ];
    let (head, text) = line.split_once(':').unwrap_or((line, ""));
    let (at, &(mark, dotted, arrow, both)) = ARROWS
        .iter()
        .filter_map(|a| head.find(a.0).map(|i| (i, a)))
        .min_by_key(|&(i, a)| (i, std::cmp::Reverse(a.0.len())))?;
    let from = head[..at].trim();
    let mut to = head[at + mark.len()..].trim();
    let mut activate = None;
    if let Some(t) = to.strip_prefix('+') {
        activate = Some(true);
        to = t.trim();
    } else if let Some(t) = to.strip_prefix('-') {
        activate = Some(false);
        to = t.trim();
    }
    if from.is_empty() || to.is_empty() {
        return None;
    }
    let from = actor(seq, from);
    let to = actor(seq, to);
    Some(Event::Message {
        from,
        to,
        text: label(text),
        dotted,
        arrow,
        both,
        activate,
    })
}

/// 解析饼图：`pie showData`、`title …`、`"名字" : 数`。
pub(super) fn pie(args: &str, lines: &[&str]) -> Pie {
    let mut pie = Pie {
        title: None,
        slices: Vec::new(),
        show_data: args.contains("showData"),
    };
    if let Some(t) = args
        .trim()
        .strip_prefix("showData")
        .unwrap_or(args)
        .trim()
        .strip_prefix("title")
    {
        pie.title = Some(label(t));
    }
    for line in lines {
        if let Some(t) = line.strip_prefix("title") {
            pie.title = Some(label(t));
            continue;
        }
        if *line == "showData" {
            pie.show_data = true;
            continue;
        }
        if let Some((name, value)) = line.rsplit_once(':')
            && let Ok(value) = value.trim().parse::<f64>()
            && value >= 0.0
        {
            pie.slices.push((label(name), value));
        }
    }
    pie
}
