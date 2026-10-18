//! Emoji 短码：`:smile:` → 😄
//!
//! ## 为什么不用 Unicode 直输
//!
//! 中文用户切到 Emoji 面板能直接选，但**写英文技术文档的人**更记得住
//! `:+1:` 而不是去找那个拇指。GitHub / Slack / GitLab / Typora 都认这套
//! 短码，是事实标准。
//!
//! ## 表的选择
//!
//! 全量 Emoji 有 1800+ 个。这里放**常用的约 120 个** —— 覆盖写作、
//! 代码 review、日常聊天的绝大多数场景。查不到的短码原样显示 `:name:`，
//! 那正好是「用户想知道这个短码存不存在」的反馈。
//!
//! ## 为什么不在 markdown crate 里做
//!
//! 它不改变解析结果（`Paragraph` 还是 `Paragraph`），只影响**显示**。
//! 放在 app 层的显示侧，解析层仍然只认 CommonMark/GFM —— 这样
//! `crates/antheia-markdown` 保持「标准实现」的纯粹性，
//! 而 `:smile:` 是本编辑器的**显示增强**。
//!
//! 代价：光标定位时 `:smile:` 仍是 7 个字节（源码保真），
//! 删除与移动光标都正确，只是「看到的是 1 个字符宽的格子」。这与
//! 本项目所有其他显示裁饰（`**`、`[^`）一致。

/// 常用 Emoji 短码表。
///
/// 命名沿用 GitHub 的 shortcode（也就是 `node-emoji` 那套），
/// 因为它是生态里最广的一套。
pub fn lookup(name: &str) -> Option<&'static str> {
    Some(match name {
        // ── 表情 ──────────────────────────────
        "smile" | "smiley" => "😄",
        "grin" => "😁",
        "laughing" | "satisfied" => "😆",
        "sweat_smile" => "😅",
        "rofl" => "🤣",
        "joy" => "😂",
        "slightly_smiling_face" => "🙂",
        "wink" => "😉",
        "blush" => "😊",
        "innocent" => "😇",
        "smiling_face_with_three_hearts" => "🥰",
        "heart_eyes" => "😍",
        "star_struck" => "🤩",
        "thinking" => "🤔",
        "neutral_face" => "😐",
        "expressionless" => "😑",
        "no_mouth" => "😶",
        "smirk" => "😏",
        "unamused" => "😒",
        "roll_eyes" => "🙄",
        "grimacing" => "😬",
        "lying_face" => "🤥",
        "relieved" => "😌",
        "pensive" => "😔",
        "confused" => "😕",
        "slightly_frowning_face" => "🙁",
        "frowning_face" => "☹️",
        "persevere" => "😣",
        "confounded" => "😖",
        "tired_face" => "😫",
        "pleading_face" => "🥺",
        "cry" => "😢",
        "sob" => "😭",
        "angry" => "😠",
        "rage" => "😡",
        "sunglasses" | "cool" => "😎",
        "nerd_face" => "🤓",
        "flushed" => "😳",
        "scream" => "😱",
        "fearful" => "😨",
        "cold_sweat" => "😰",
        "disappointed_relieved" => "😥",
        "sweat" => "😓",
        "hugs" => "🤗",
        "money_mouth_face" => "🤑",
        "astonished" => "😲",
        "open_mouth" => "😮",
        "dizzy_face" => "😵",
        "sleeping" => "😴",
        "sleepy" => "😪",
        "mask" => "😷",
        "face_with_thermometer" => "🤒",
        "injured" => "🤕",
        "nauseated_face" => "🤢",
        "sneezing_face" => "🤧",
        "clown_face" => "🤡",
        "poop" => "💩",
        "ghost" => "👻",
        "skull" => "💀",
        "alien" => "👽",
        "robot" => "🤖",
        // ── 手势 ──────────────────────────────
        "+1" | "thumbsup" => "👍",
        "-1" | "thumbsdown" => "👎",
        "ok_hand" => "👌",
        "clap" => "👏",
        "wave" => "👋",
        "pray" => "🙏",
        "muscle" => "💪",
        "point_up" => "☝️",
        "point_down" => "👇",
        "point_left" => "👈",
        "point_right" => "👉",
        "raised_hands" => "🙌",
        "handshake" => "🤝",
        "writing_hand" => "✍️",
        "eyes" => "👀",
        // ── 心与符号 ────────────────────────────
        "heart" => "❤️",
        "orange_heart" => "🧡",
        "yellow_heart" => "💛",
        "green_heart" => "💚",
        "blue_heart" => "💙",
        "purple_heart" => "💜",
        "black_heart" => "🖤",
        "white_heart" => "🤍",
        "broken_heart" => "💔",
        "sparkles" => "✨",
        "star" => "⭐",
        "star2" => "🌟",
        "zap" => "⚡",
        "fire" => "🔥",
        "boom" => "💥",
        "tada" => "🎉",
        "confetti_ball" => "🎊",
        "gift" => "🎁",
        "bell" => "🔔",
        "bookmark" => "🔖",
        // ── 对错与状态 ──────────────────────────
        "white_check_mark" => "✅",
        "heavy_check_mark" => "✔️",
        "x" => "❌",
        "negative_squared_cross_mark" => "❎",
        "warning" => "⚠️",
        "question" => "❓",
        "exclamation" | "heavy_exclamation_mark" => "❗",
        "bangbang" => "‼️",
        "bulb" => "💡",
        "pushpin" => "📌",
        "paperclip" => "📎",
        "memo" | "pencil" => "📝",
        "book" => "📖",
        "books" => "📚",
        "mag" => "🔍",
        "lock" => "🔒",
        "unlock" => "🔓",
        "key" => "🔑",
        "hammer" => "🔨",
        "wrench" => "🔧",
        "gear" | "cog" => "⚙️",
        "bug" => "🐛",
        "computer" => "💻",
        "iphone" => "📱",
        "email" | "envelope" => "✉️",
        "inbox_tray" => "📥",
        "outbox_tray" => "📤",
        "calendar" => "📅",
        "clipboard" => "📋",
        "chart_with_upwards_trend" => "📈",
        "chart_with_downwards_trend" => "📉",
        "rocket" => "🚀",
        "construction" => "🚧",
        "checkered_flag" => "🏁",
        "trophy" => "🏆",
        "coffee" => "☕",
        "beer" => "🍺",
        "pizza" => "🍕",
        "apple" => "🍎",
        // ── 表情符号里的动物（挑最常用的） ────────
        "dog" => "🐶",
        "cat" => "🐱",
        "mouse" => "🐭",
        "rabbit" => "🐰",
        "fox_face" => "🦊",
        "bear" => "🐻",
        "panda_face" => "🐼",
        "bird" => "🐦",
        "bee" | "honeybee" => "🐝",
        "snake" => "🐍",
        "turtle" => "🐢",
        "whale" => "🐳",
        "dolphin" => "🐬",
        "fish" => "🐟",
        _ => return None,
    })
}

/// 一段文本里所有可替换的短码，按出现顺序。
///
/// 每条记录:
/// - 0: `:name:` 短码在文本中的起点
/// - 1: 短码的总字节数
/// - 2: 替换成的 emoji
///
/// 找不到返回空 `Vec`。**空结果不分配**：绝大多数中文段落没有 `:`，
/// 调用方先做一次 `contains(':')` 快筛。
pub fn spans(text: &str) -> Vec<(usize, usize, &'static str)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b':' {
            i += 1;
            continue;
        }
        // 从 `:` 往后找配对的 `:`，名字只允许字母数字下划连字符
        let rest = &text[i + 1..];
        let close = match rest.find(':') {
            Some(k) => k,
            None => break,
        };
        let name = &rest[..close];
        if name.is_empty() || name.len() > 40 {
            // ⚠️ 只前进 **1**，不是 `close + 2`。
            //
            // `::+1::` 的第一个 `:` 名字为空（close=0），若按空短码跳过
            // 两个字节，位置 1 的那个 `:` 就再也扫不到 —— 中间的 `+1`
            // 于是替换不掉。`::` 是 Emoji 里合法的「紧邻」写法，
            // 这条边界不能错。
            i += 1;
            continue;
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'+' || b == b'-')
        {
            i += 1;
            continue;
        }
        if let Some(emoji) = lookup(name) {
            out.push((i, close + 2, emoji));
            // 跳过整个短码，避免 `::` 之类被重复匹配
            i += close + 2;
            continue;
        }
        i += 1;
    }
    out
}

/// 把短码替换成 emoji。找不到时返回 `None`（调用方省一次分配）。
///
/// 只做**显示替换**：源码里的 `:smile:` 原样保留，光标定位、保存、
/// 撤销都不受影响。
pub fn replace(text: &str) -> Option<String> {
    if !text.contains(':') {
        return None;
    }
    let hits = spans(text);
    if hits.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    for (start, len, emoji) in hits {
        out.push_str(&text[at..start]);
        out.push_str(emoji);
        at = start + len;
    }
    out.push_str(&text[at..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_a_shortcode() {
        assert_eq!(replace("干得好 :+1:").as_deref(), Some("干得好 👍"));
        assert_eq!(replace(":smile:").as_deref(), Some("😄"));
    }

    #[test]
    fn replaces_several() {
        assert_eq!(replace(":fire: 星期 :tada:").as_deref(), Some("🔥 星期 🎉"));
    }

    /// 中文文本里很常见的时间分隔 `:` 不该触发任何替换，也不能崩。
    #[test]
    fn colons_in_prose_are_left_alone() {
        assert_eq!(replace("时间 12:30 开始"), None);
        assert_eq!(replace("key: value"), None);
        assert_eq!(replace(":::::"), None);
    }

    /// 表里没有的短码原样留着 —— 这就是「用户想知道它存不存在」的反馈。
    #[test]
    fn unknown_shortcodes_survive() {
        assert_eq!(replace(":not_a_real_emoji:"), None);
    }

    /// 空名字（`::`）不能进表，否则 `contains(':')` 会把它当短码。
    #[test]
    fn empty_name_is_rejected() {
        assert_eq!(replace("::"), None);
        assert_eq!(spans("::"), vec![]);
    }

    /// 短码里只允许 ASCII 名字：`:中文:` 不是短码。
    #[test]
    fn names_must_be_ascii() {
        assert_eq!(replace(":中文:"), None);
    }

    /// 短码必须能拼回原文（长度信息正确）。
    #[test]
    fn spans_cover_exactly_the_shortcode() {
        let text = "x :smile: y";
        let hits = spans(text);
        assert_eq!(hits.len(), 1);
        let (s, l, e) = hits[0];
        assert_eq!(&text[s..s + l], ":smile:");
        assert_eq!(e, "😄");
    }

    /// `::+1::`：外层两个冒号是分隔，中间的 `+1` 仍要替换。
    /// 这条锁的是「跳过短码后不能漏掉下一个起点」。
    #[test]
    fn adjacent_colons_do_not_eat_each_other() {
        assert_eq!(replace("::+1::").as_deref(), Some(":👍:"));
    }

    /// 相邻的两个不同短码都要替换到。
    #[test]
    fn two_shortcodes_back_to_back() {
        assert_eq!(replace(":fire::tada:").as_deref(), Some("🔥🎉"));
    }

    /// 高频短码必须查得到（防回归：改表时别把常用的删了）。
    #[test]
    fn common_shortcodes_resolve() {
        for name in ["+1", "smile", "fire", "tada", "warning", "rocket", "bug"] {
            assert!(lookup(name).is_some(), "{name} 应当在表里");
        }
    }
}
