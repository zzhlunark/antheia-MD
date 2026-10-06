macro_rules! platforms {
    ($($($platform:expr);* => $module:ident),*) => {
        $(
            #[cfg(any($(target_os = $platform),*))]
            #[cfg_attr(not(any($(target_os = $platform),*)), allow(dead_code))]
            mod $module;

            #[cfg(any($(target_os = $platform),*))]
            pub use self::$module::*;

            // antheia-md 本地补丁（见 vendor/xattr/PATCH.md）：
            // 上游写死 `::libc::ENOATTR`，但 Linux 上 libc 从 0.2.183
            // 起不再导出该常量（它只留给 BSD/macOS，Linux 用 ENODATA），
            // 导致 xattr 0.2.3 在 Linux 上编译不过。
            // xattr 被 zed-async-tar → gpui_http_client → gpui 传递引入，
            // 且版本被 ^0.2.3 锁死（0.2.3 已是 0.2 系列最后一个），
            // 上游不改的话只能在这里补。
            #[cfg(any($(target_os = $platform),*))]
            #[cfg(target_os = "linux")]
            pub const ENOATTR: ::libc::c_int = ::libc::ENODATA;

            #[cfg(any($(target_os = $platform),*))]
            #[cfg(not(target_os = "linux"))]
            pub const ENOATTR: ::libc::c_int = ::libc::ENOATTR;
        )*

        #[cfg(all(feature = "unsupported", not(any($($(target_os = $platform),*),*))))]
        #[cfg_attr(any($($(target_os = $platform),*),*), allow(dead_code))]
        mod unsupported;

        #[cfg(all(feature = "unsupported", not(any($($(target_os = $platform),*),*))))]
        pub use self::unsupported::*;
        #[cfg(all(feature = "unsupported", not(any($($(target_os = $platform),*),*))))]
        pub const ENOATTR: ::libc::c_int = 0;


        /// A constant indicating whether or not the target platform is supported.
        ///
        /// To make programmer's lives easier, this library builds on all platforms.
        /// However, all function calls on unsupported platforms will return
        /// `io::Error`s.
        ///
        /// Note: If you would like compilation to simply fail on unsupported platforms,
        /// turn of the `unsupported` feature.
        pub const SUPPORTED_PLATFORM: bool = cfg!(any($($(target_os = $platform),*),*));
    }
}

platforms! {
    "android"; "linux"; "macos" => linux_macos,
    "freebsd"; "netbsd" => bsd
}
