//! `` ```mermaid `` 代码块的解析：源码转成图的结构，布局和绘制由 `winc-app` 的预览完成。
//!
//! 支持的图：流程图（`graph`、`flowchart`，含 `subgraph`）、状态图（`stateDiagram`）、时序图
//! （`sequenceDiagram`）、饼图（`pie`）、类图（`classDiagram`）、实体关系图（`erDiagram`）、
//! 思维导图（`mindmap`）、Git 提交图（`gitGraph`）和甘特图（`gantt`）。样式设置与点击事件被
//! 忽略，其余种类的图返回 [`Diagram::Unsupported`]。

use std::collections::HashMap;

mod class;
mod er;
mod gantt;
mod git;
mod mindmap;

pub use class::{Class, ClassBox, End, Relation};
pub use er::{Attribute, Card, Entity, Er, Link};
pub use gantt::{Gantt, Task, format_time, month_start};
pub use git::{Commit, CommitKind, Git};
pub use mindmap::{MindNode, MindShape, Mindmap};

/// 一个 mermaid 图的结构。
#[derive(Debug, Clone, PartialEq)]
pub enum Diagram {
    /// 流程图、状态图。
    Flow(Flow),
    /// 时序图。
    Sequence(Sequence),
    /// 饼图。
    Pie(Pie),
    /// 类图。
    Class(Class),
    /// 实体关系图。
    Er(Er),
    /// 思维导图。
    Mindmap(Mindmap),
    /// Git 提交图。
    Git(Git),
    /// 甘特图。
    Gantt(Gantt),
    /// 识别出种类但尚未支持绘制的图，内容为种类名（如 `classDiagram`）。
    Unsupported(String),
}

/// 流程图从起点向终点绘制时的方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    /// 从上往下（`TD`、`TB`）。
    Down,
    /// 从下往上。
    Up,
    /// 从左往右。
    Right,
    /// 从右往左。
    Left,
}

/// 节点的形状，由源码中文字两侧的括号决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// `[文字]`：矩形。
    Rect,
    /// `(文字)`：圆角矩形。
    Round,
    /// `([文字])`：两头是半圆。
    Stadium,
    /// `[[文字]]`：两边多一道竖线。
    Subroutine,
    /// `[(文字)]`：圆柱（数据库）。
    Cylinder,
    /// `((文字))`：圆形。
    Circle,
    /// `(((文字)))`：双层圆形。
    DoubleCircle,
    /// `>文字]`：左边是个缺口的旗子。
    Asym,
    /// `{文字}`：菱形（判断）。
    Diamond,
    /// `{{文字}}`：六边形。
    Hexagon,
    /// `[/文字/]`：平行四边形。
    Lean,
    /// `[\文字\]`。
    LeanLeft,
    /// `[/文字\]`：梯形。
    Trapezoid,
    /// `[\文字/]`：倒梯形。
    TrapezoidDown,
    /// 状态图的开始 `[*]`：实心圆点。
    Start,
    /// 状态图的结束 `[*]`：圆圈里一个实心点。
    End,
    /// 状态图的 `<<fork>>`、`<<join>>`：一道粗横条。
    Bar,
}

/// 流程图的一个节点。
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// 源码中写的节点名。
    pub id: String,
    /// 显示的文字，`\n` 表示换行。
    pub label: String,
    /// 形状。
    pub shape: Shape,
}

/// 连线的线型样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// `---`。
    Solid,
    /// `-.-`。
    Dotted,
    /// `===`。
    Thick,
    /// `~~~`：不绘制，只影响布局。
    Hidden,
}

/// 连线端点的线头形状。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Head {
    /// 没有线头。
    None,
    /// 实心三角箭头。
    Arrow,
    /// `o`：圆圈。
    Circle,
    /// `x`：叉。
    Cross,
}

/// 流程图的一条连线。
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// 起点在 [`Flow::nodes`] 中的序号。
    pub from: usize,
    /// 终点在 [`Flow::nodes`] 中的序号。
    pub to: usize,
    /// 连线上的文字，可以为空。
    pub label: String,
    /// 线型样式。
    pub line: Line,
    /// 终点的线头。
    pub head: Head,
    /// 起点的线头。
    pub tail: Head,
    /// 连线至少跨越的层数：连字符每多一个增加一层（`--->` 为 2，`-->` 为 1）。
    pub span: usize,
}

/// `subgraph` 声明的一组节点及其外框。
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// 外框上的标题。
    pub title: String,
    /// 直接或间接属于该框的节点（[`Flow::nodes`] 的序号）。
    pub members: Vec<usize>,
}

/// 按节点与连线排布的流程图，状态图也排成这种结构。
#[derive(Debug, Clone, PartialEq)]
pub struct Flow {
    /// 绘制方向。
    pub dir: Dir,
    /// 节点，按第一次出现的先后排列。
    pub nodes: Vec<Node>,
    /// 连线，按源码中出现的先后排列。
    pub edges: Vec<Edge>,
    /// `subgraph` 的外框。
    pub groups: Vec<Group>,
}

/// 时序图的参与者。
#[derive(Debug, Clone, PartialEq)]
pub struct Actor {
    /// 源码中写的参与者名。
    pub id: String,
    /// 显示的名字（`participant A as 张三`）。
    pub label: String,
    /// 由 `actor` 声明：绘制成人形图案，而不是方框。
    pub person: bool,
}

/// 时序图消息线端点的箭头样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrow {
    /// `->>`：实心箭头。
    Filled,
    /// `->`：没有箭头。
    Plain,
    /// `-x`：叉形。
    Cross,
    /// `-)`：开口箭头，用于异步消息。
    Open,
}

/// 注释相对参与者的位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// `left of`。
    Left,
    /// `right of`。
    Right,
    /// `over`：覆盖在一个参与者或两个参与者之间。
    Over,
}

/// 时序图中按从上往下顺序排列的事件。
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// 消息：发送方与接收方（[`Sequence::actors`] 的序号）、文字、线型、箭头，以及 `+`、`-`
    /// 标记的激活状态变化。
    Message {
        /// 发送方在 [`Sequence::actors`] 中的序号。
        from: usize,
        /// 接收方在 [`Sequence::actors`] 中的序号。
        to: usize,
        /// 消息的文字。
        text: String,
        /// 是否为虚线（`-->>`，通常表示回复）。
        dotted: bool,
        /// 箭头样式。
        arrow: Arrow,
        /// 是否两端都有箭头（`<<->>`）。
        both: bool,
        /// 激活状态变化：`+` 为 `Some(true)`（激活接收方），`-` 为 `Some(false)`
        /// （取消激活发送方）。
        activate: Option<bool>,
    },
    /// 注释：位置、关联的参与者、文字。
    Note {
        /// 注释位于参与者的哪一侧。
        side: Side,
        /// 关联的两个参与者（[`Sequence::actors`] 的序号），`over` 只写一个时两项相同。
        actors: (usize, usize),
        /// 注释的文字。
        text: String,
    },
    /// 分组框的开始：关键字（`loop`、`alt` 等）和框上的说明。
    Begin(String, String),
    /// 分组框内相邻两段之间的分隔：关键字（`else`、`and`、`option`）和下一段的说明。
    Divide(String),
    /// 分组框的结束关键字 `end`。
    End,
    /// 单独激活或取消激活参与者：序号，`true` 为 `activate`。
    Activate(usize, bool),
}

/// 时序图。
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    /// 参与者，按从左到右的顺序排列。
    pub actors: Vec<Actor>,
    /// 事件，按从上到下的顺序排列。
    pub events: Vec<Event>,
    /// 是否为消息显示序号（`autonumber`）。
    pub numbered: bool,
    /// 图的标题，源码没有给出时为 `None`。
    pub title: Option<String>,
}

/// 饼图的结构。
#[derive(Debug, Clone, PartialEq)]
pub struct Pie {
    /// 图的标题，源码没有给出时为 `None`。
    pub title: Option<String>,
    /// 各扇区的名字和数值，单位为源码中数值本身的单位。
    pub slices: Vec<(String, f64)>,
    /// 是否在图例中同时显示数值（`showData`）。
    pub show_data: bool,
}

/// 解析一段 mermaid 源码，源码中第一个非空、非注释的行决定图的种类。
///
/// 无法识别的图返回 `None`，包括连线数超过上限而拒绝绘制的流程图。
pub fn parse(source: &str) -> Option<Diagram> {
    // 保留行首空白：思维导图按缩进确定层级，其余种类的图使用去掉首尾空白的行。
    let raw: Vec<&str> = source
        .lines()
        .map(strip_comment)
        .filter(|l| !l.trim().is_empty())
        .collect();
    // 开头的 `---` 之间是 front matter，可设置图的标题，内容不参与后续解析。
    let mut at = 0;
    let mut title = None;
    if raw.first()?.trim() == "---" {
        at = 1;
        while let Some(line) = raw.get(at).map(|l| l.trim()) {
            at += 1;
            if line == "---" {
                break;
            }
            if let Some(t) = line.strip_prefix("title:") {
                title = Some(unquote(t.trim()).to_owned());
            }
        }
    }
    let first = raw.get(at)?.trim();
    let raw = &raw[at + 1..];
    let rest: Vec<&str> = raw.iter().map(|l| l.trim()).collect();
    let (kind, args) = first.split_once(char::is_whitespace).unwrap_or((first, ""));
    Some(match kind {
        "gitGraph" | "gitGraph:" => Diagram::Git(git::parse(args, &rest)?),
        "graph" | "flowchart" | "flowchart-elk" => {
            Diagram::Flow(flowchart(direction(args.trim()), &rest)?)
        }
        "stateDiagram" | "stateDiagram-v2" => Diagram::Flow(state(&rest)?),
        "sequenceDiagram" => {
            let mut seq = sequence(&rest);
            seq.title = seq.title.or(title);
            Diagram::Sequence(seq)
        }
        "pie" => {
            let mut pie = pie(args, &rest);
            pie.title = pie.title.or(title);
            Diagram::Pie(pie)
        }
        "classDiagram" | "classDiagram-v2" => Diagram::Class(class::parse(&rest)?),
        "erDiagram" => Diagram::Er(er::parse(&rest)?),
        "mindmap" => Diagram::Mindmap(mindmap::parse(raw)?),
        "gantt" => {
            let mut gantt = gantt::parse(&rest)?;
            gantt.title = gantt.title.or(title);
            Diagram::Gantt(gantt)
        }
        "journey" | "timeline" | "quadrantChart" | "requirementDiagram" | "C4Context"
        | "sankey-beta" | "xychart-beta" | "block-beta" | "packet-beta" | "kanban"
        | "architecture-beta" | "radar-beta" => Diagram::Unsupported(kind.to_owned()),
        _ => return None,
    })
}

/// 返回去掉开头 `%%` 注释后的行内容。
fn strip_comment(line: &str) -> &str {
    if line.trim_start().starts_with("%%") {
        ""
    } else {
        line
    }
}

/// 返回去掉首尾一对双引号后的字符串。
fn unquote(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(s)
}

/// 返回节点或连线上的显示文字：去掉引号和 Markdown 字符串的反引号，把 `<br>` 与实体转成文字。
fn label(raw: &str) -> String {
    let s = unquote(raw.trim());
    let s = s
        .strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .unwrap_or(s);
    let mut out = s
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("\\n", "\n");
    for (entity, c) in [
        ("#quot;", "\""),
        ("#amp;", "&"),
        ("#lt;", "<"),
        ("#gt;", ">"),
    ] {
        out = out.replace(entity, c);
    }
    // 去掉了首尾反引号的 Markdown 字符串里，粗体和斜体记号不参与显示。
    if s.len() != unquote(raw.trim()).len() {
        out = out.replace("**", "").replace('*', "");
    }
    out.trim().to_owned()
}

fn direction(s: &str) -> Dir {
    match s.split_whitespace().next().unwrap_or("") {
        "LR" => Dir::Right,
        "RL" => Dir::Left,
        "BT" => Dir::Up,
        _ => Dir::Down,
    }
}

/// 一张图允许的最大连线数（条），超过时不绘制，按代码块显示原文。
///
/// 依据 mermaid 的 `maxEdges` 默认值。`A & B --> C & D` 会生成两组节点数之积条连线，
/// 数百个节点即可产生数万条，而排版在界面线程上进行。
const MAX_EDGES: usize = 500;

mod flow;
mod others;
use flow::*;
use others::*;

#[cfg(test)]
mod tests;
