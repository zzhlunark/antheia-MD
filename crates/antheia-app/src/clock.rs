//! 本地时间的显示：从系统时区取得指定时间对应的偏移。

/// 给定 Unix 秒数时，本地时间相对 UTC 的偏移。
pub fn offset_secs(seconds: i64) -> i64 {
    #[cfg(not(unix))]
    let _ = seconds;
    #[cfg(windows)]
    {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tz = TIME_ZONE_INFORMATION::default();
        let id = unsafe { GetTimeZoneInformation(&mut tz) };
        let bias = tz.Bias + if id == 2 { tz.DaylightBias } else { tz.StandardBias };
        -(bias as i64) * 60
    }
    #[cfg(unix)]
    {
        let timestamp = seconds as libc::time_t;
        let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
        // SAFETY: 两个指针都指向有效局部变量，localtime_r 只写入 local，且可并发调用。
        if unsafe { libc::localtime_r(&timestamp, local.as_mut_ptr()) }.is_null() {
            return 0;
        }
        // SAFETY: localtime_r 返回非空时，已初始化整个 tm。
        unsafe { local.assume_init() }.tm_gmtoff as i64
    }
    #[cfg(not(any(windows, unix)))]
    {
        8 * 3600
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// 本地的 (年, 月, 日, 时, 分)。
pub fn local(ms: u64) -> (i64, u32, u32, u32, u32) {
    let utc = (ms / 1000) as i64;
    let secs = utc + offset_secs(utc);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // 由天数求公历日期（Howard Hinnant 的算法）。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rem / 3600) as u32, (rem % 3600 / 60) as u32)
}

/// 「3 分钟前」「昨天 14:32」「12月1日 09:05」这样的说法。
pub fn describe(ms: u64, now: u64) -> String {
    let ago = now.saturating_sub(ms) / 1000;
    let (y, m, d, h, min) = local(ms);
    let (ny, nm, nd, ..) = local(now);
    let (_, ym, yd, ..) = local(now.saturating_sub(86_400_000));
    match ago {
        0..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", ago / 60),
        _ if (y, m, d) == (ny, nm, nd) => format!("今天 {h:02}:{min:02}"),
        _ if (m, d) == (ym, yd) => format!("昨天 {h:02}:{min:02}"),
        _ if y == ny => format!("{m}月{d}日 {h:02}:{min:02}"),
        _ => format!("{y}年{m}月{d}日 {h:02}:{min:02}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn civil_date() {
        // 2026-12-03 00:00 UTC
        let utc = 1_796_256_000i64;
        let local_midnight = utc - super::offset_secs(utc);
        let (y, m, d, ..) = super::local((local_midnight * 1000) as u64);
        assert_eq!((y, m, d), (2026, 12, 3));
    }
}
