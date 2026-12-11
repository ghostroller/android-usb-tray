catalog! {
    pub enum DeviceMessage {
        CompanionApkMissing => (
            "Download the Android USB Tray VPN APK and configure its path ({0})",
            "请下载 Android USB 托盘 VPN APK 并配置它的路径（{0}）"
        ),
        CompanionApkInstallFailed => ("Cannot install VPN APK: {0}", "无法安装 VPN APK：{0}"),
        WaitingForAdb => ("Waiting for ADB", "正在等待 ADB 连接"),
        ScrcpyStopFailed => ("Could not stop scrcpy: {0}", "无法停止 scrcpy：{0}"),
        ScrcpyExited => ("scrcpy exited with {0}", "scrcpy 已退出（{0}）"),
        ScrcpyExitedWaitingUsb => (
            "scrcpy exited with {0}; waiting for USB",
            "scrcpy 已退出（{0}），正在等待 USB 连接"
        ),
        ScrcpyStatusFailed => ("Could not read scrcpy status: {0}", "无法读取 scrcpy 状态：{0}"),
        ScrcpyRunning => ("scrcpy running (PID {0})", "scrcpy 正在运行（PID {0}）"),
        ScrcpyStartFailed => ("Could not start {0}: {1}", "无法启动 {0}：{1}"),
        ScrcpyRetry => ("{0}; retry in {1} s", "{0}，将在 {1} 秒后重试"),
        ScreenGuardDisconnected => (
            "USB unavailable; Android will attempt to restore its display",
            "USB 连接不可用，Android 将尝试恢复屏幕"
        ),
        ScreenGuardWaitingForScrcpy => ("Waiting for scrcpy to start", "正在等待 scrcpy 启动"),
        ScreenGuardPreparing => ("Preparing Android screen guard", "正在准备 Android 暗屏助手"),
        ScreenGuardUpgradeNeeded => (
            "Install Android USB Tray VPN APK {0} or newer, then reconnect mirroring",
            "请安装 Android USB 托盘 VPN APK {0} 或更新版本，然后重新投屏"
        ),
        ScreenGuardPrepareFailed => ("Could not prepare screen guard: {0}", "无法准备暗屏助手：{0}"),
        ScreenGuardStarting => ("Starting Android screen guard", "正在启动 Android 暗屏助手"),
        ScreenGuardLaunchUnconfirmed => ("Screen guard launch unconfirmed: {0}", "尚未确认暗屏助手已启动：{0}"),
        PhoneDisplayRestored => ("Phone display restored", "手机屏幕已恢复"),
        ScreenGuardBusy => (
            "Another screen guard owns the phone display; waiting for it to exit",
            "另一个暗屏助手正在控制手机屏幕，正在等待它退出"
        ),
        ScreenGuardEnded => ("Android screen guard ended: {0}", "Android 暗屏助手已结束：{0}"),
        ScreenGuardDirectoryMissing => ("Android screen guard directory missing", "找不到 Android 暗屏助手的工作目录"),
        ScreenGuardLeasePending => ("Waiting for previous screen guard lease to expire", "正在等待之前的暗屏助手租约到期"),
        ScreenGuardStartupUnconfirmed => (
            "Android did not confirm screen guard startup",
            "Android 未确认暗屏助手已启动"
        ),
        ScreenGuardRestoring => ("Waiting for Android to restore its display", "正在等待 Android 恢复屏幕"),
        PhoneDisplayDark => ("Phone display dark", "手机屏幕已调暗"),
        ScreenGuardContactFailed => ("Could not contact Android screen guard: {0}", "无法联系 Android 暗屏助手：{0}"),
        InstalledCompanionNotListed => (
            "Android did not list the newly installed companion APK",
            "Android 未列出刚安装的配套 APK"
        ),
        InvalidVersionCode => (
            "Android did not report a valid companion version code",
            "Android 未返回有效的配套应用版本号"
        ),
        MultipleCompanionVersions => (
            "Android reported multiple installed companion versions",
            "Android 报告安装了多个配套应用版本"
        ),
        CompanionApkPathMissing => (
            "Android did not return a companion base APK path",
            "Android 未返回配套应用的基础 APK 路径"
        ),
        CompanionApkPathInvalid => (
            "Android returned an ambiguous or unsupported companion APK path",
            "Android 返回的配套 APK 路径不明确或不受支持"
        ),
        ScreenGuardLeaseFailed => ("Cannot create a unique screen guard lease: {0}", "无法创建唯一的暗屏助手租约：{0}"),
        ScreenGuardStatusMissing => ("Android returned no screen guard status", "Android 未返回暗屏助手状态"),
        ScreenGuardStatusInvalid => ("Android returned an invalid screen guard status", "Android 返回的暗屏助手状态无效"),
    }
}
