//! 勾选框里那个对勾的形状。
//! 三点之间的相对走势，跟字号无关。所以全部在「方框边长 `d` 归一化」
//! 的坐标系里断言，换字号时这些性质必须仍然成立。

use super::*;

/// 取 d = 100，方便把归一化坐标直接读成百分数。
        /// → 转折内凹(收笔边) → 转折内凹(起笔边) → 起笔-n。
fn pts() -> [(f32, f32); 7] {
    check_path(0.0, 0.0, 100.0).map(|p| (f32::from(p.x), f32::from(p.y)))
}

/// 七个点全部落在方框里面。
    /// 越界的话方框边缘会把对勾切掉一截，看着像「没画完」。
#[test]
fn the_mark_stays_inside_the_box() {
    for (x, y) in pts() {
        assert!((0.0..=100.0).contains(&x), "x 出界: {x}");
        assert!((0.0..=100.0).contains(&y), "y 出界: {y}");
    }
}

/// 起笔、转折、收笔三点构成「先下后上」的走势。
    /// 这是对勾与那个「⌐」形的根本区别：两条横条的三点 y 相等。
/// 只要出现「转折比起笔低、收笔比转折高」，就说明倾斜了。
#[test]
fn the_mark_dips_then_rises() {
    let p = pts();
    // p[0] 起笔、p[1] 转折、p[2] 收笔，都是 +n 侧
    let (start, turn, end) = (p[0], p[1], p[2]);
    assert!(
        turn.1 > start.1 + 2.0,
        "转折点没比起笔低：起笔 {start:?} 转折 {turn:?}"
    );
    assert!(
        end.1 < turn.1 - 20.0,
        "收笔点没明显高过转折：转折 {turn:?} 收笔 {end:?}"
    );
}

/// 第二段（转折→收笔）比第一段（起笔→转折）长。
    /// 对勾是一撇短、一挑长；等长的话像「V」，两段都短的话像「∨」。
#[test]
fn the_long_stroke_is_the_rising_one() {
    let p = pts();
    let seg =
        |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let short = seg(p[0], p[1]);
    let long = seg(p[1], p[2]);
    assert!(long > short * 1.3, "两段长度太接近：短 {short} 长 {long}");
}

/// 多边形不自交：绕一圈时每个顶点的转向一致。
    /// 自交的话 nonzero 填充会在交叠处挖空，画出来中间有个洞。
        /// 转向翻转。
#[test]
fn the_polygon_does_not_self_intersect() {
    let p = pts();
    let cross = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    let mut signs = Vec::new();
    for i in 0..7 {
        let a = p[i];
        let b = p[(i + 1) % 7];
        let c = p[(i + 2) % 7];
        let z = cross(a, b, c);
        if z.abs() > 1e-3 {
            signs.push(z > 0.0);
        }
    }
    assert!(signs.len() >= 5, "退化太严重");
    assert!(
        signs.iter().all(|s| *s == signs[0]),
        "顶点绕行方向不一致，多边形自交：{signs:?}"
    );
}

// 线宽随字号缩放、被夹在 1.6~2.6px —— 这个夹取直接内联在
// `check_path` 里（`(d * 0.14).clamp(1.6, 2.6)`），不值得为它单测。
