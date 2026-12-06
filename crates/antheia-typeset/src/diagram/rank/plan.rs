//! 分层布局的结果。

use antheia_md::mermaid::Dir;

/// 流程图排好的位置，坐标在「从上往下」的方向里：`cross` 是横的（同一层里的先后），
/// `along` 是竖的（层）。
pub(crate) struct Plan {
    /// 各节点的中心。
    pub(crate) centers: Vec<(f32, f32)>,
    /// 各连线经过的点（中心到中心）和文字的位置；连到自己的为空的路线。
    pub(crate) routes: Vec<Option<Route>>,
    /// 各子图的框（左、上、右、下），和 [`Flow::groups`] 一一对应。
    pub(crate) boxes: Vec<[f32; 4]>,
    /// 各层占据的纵向范围和层间留给连线的范围（逻辑像素），从第 0 层起。
    pub(crate) rows: Vec<Row>,
    /// 横向总宽（逻辑像素，同一层里各点的跨度）。
    pub(crate) cross: f32,
    /// 纵向总长（逻辑像素，各层叠起来的高度）。
    pub(crate) along: f32,
}

/// 一层在纵向上的位置（逻辑像素，坐标系同 [`Plan`]）。
#[derive(Clone, Copy)]
pub(crate) struct Row {
    /// 层的中心，各点的纵坐标。
    pub(crate) center: f32,
    /// 层中最高的一项的上边和下边。
    pub(crate) top: f32,
    pub(crate) bottom: f32,
    /// 层的上方、下方为子图的边距和标题留出的高度。
    pub(crate) clear: (f32, f32),
}

/// 一条连线排好的路线：经过的点和文字的位置（逻辑像素，坐标系同 [`Plan`]）。
pub(crate) struct Route {
    /// 从起点到终点依次经过的点；连到自己的线为空。
    pub(crate) points: Vec<(f32, f32)>,
    /// 连线文字的中心；没有文字时为 `None`。
    pub(crate) label: Option<(f32, f32)>,
    /// 连线文字所在的最内层子图，决定文字底色；没有文字时取两端共同的最内层子图；不在任何子图
    /// 中时为 `None`。
    pub(crate) group: Option<usize>,
    /// 回头的线绕到图的侧面（见 `around`）：`points` 已是从侧面进出的直角折线。
    pub(crate) around: bool,
}

impl Plan {
    /// 按图的方向换成屏幕坐标。
    pub(crate) fn place(&self, (c, a): (f32, f32), dir: Dir) -> (f32, f32) {
        match dir {
            Dir::Down => (c, a),
            Dir::Up => (c, self.along - a),
            Dir::Right => (a, c),
            Dir::Left => (self.along - a, c),
        }
    }
}
