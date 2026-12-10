# Android USB Tray VPN

这是「使用电脑网络」的 Android 客户端。桌面端需要 gnirehtet v2.5.1 的 Rust relay 可执行文件。APK 使用独立包名 `io.github.ghostroller.androidusbtray.vpn`，首次使用时需在手机上同意系统 VPN 请求。旧版 gnirehtet 的 APK 可以保留在手机上，其 VPN 授权与本 APK 各自独立。 [gnirehtet v2.5.1](https://github.com/Genymobile/gnirehtet/releases/tag/v2.5.1)

## Windows 构建

安装 JDK 17、Android SDK Platform 35 和 Build-Tools 35.0.0。设置 `ANDROID_HOME`，并将 JDK 17 加到 `PATH`，或在运行脚本时传入 `-SdkRoot` 和 `-JavaHome`。

```powershell
powershell -ExecutionPolicy Bypass -File .\android\build-apk.ps1
```

将桌面配置 `apk_path` 指向 `android/out/android-usb-tray-vpn.apk`。桌面会检查客户端协议，在需要时用已选中的 ADB USB 连接安装。若 OEM 阻止 ADB 安装，请在手机上通过系统安装界面确认。调试 APK 使用 `android/out/debug.keystore` 签名。升级已装的调试 APK 时保留该密钥。

## 会话

- 桌面在启动系统 VPN 同意界面之前，使用受 `WRITE_SECURE_SETTINGS` 保护的显式有序广播提交会话标识与 VPN 断线策略并接收确认。
- 客户端只有在打开 TUN 并收到 Rust relay 的四字节客户端编号后才报告隧道已建立。首次握手未在 20 秒内完成时关闭 VPN 并报告超时。
- 握手成功后，ADB reverse 通道失联会按当前会话的断线策略关闭 TUN 或保留 VPN 等待重连。保留 VPN 时，桌面会在原端口退避重启异常退出的 relay，沿用当前会话的 ADB 映射。策略可在运行中更新并确认。连接、关闭和权限回调均归属相应的会话。
- 连接状态表明 TUN 和 relay 间的握手已经完成。应用实际联网仍需在对应手机、Android 版本和 USB 模式上验证。转发使用 gnirehtet 的 IPv4 协议。

`src/com/genymobile/gnirehtet/` 使用 gnirehtet v2.5.1 的拆包代码，遵循 Apache License 2.0。 [上游源代码](https://github.com/Genymobile/gnirehtet/tree/v2.5.1/app/src/main/java/com/genymobile/gnirehtet) · [许可](LICENSE-gnirehtet)
