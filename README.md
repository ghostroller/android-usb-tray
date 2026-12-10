# Android USB Tray

Android USB Tray 在已授权的 Android 手机通过 USB 接入时启动 scrcpy。Windows 托盘可选择目标设备、控制投屏和双向网络共享、设置登录自启，以及查看日志。Linux 和 macOS 保留前台入口，首版在 Windows 验收。

## 构建和运行

1. 安装 Rust、Android SDK Platform-Tools 和 scrcpy，使 `adb` 和 `scrcpy` 可从 PATH 调用。
2. 在手机启用 USB 调试，插线并允许本机调试。运行 `cargo run -- --scan` 查看连接类型、授权状态和 ADB transport。
3. 运行 `cargo run` 启动 Windows 托盘。使用 `cargo run -- --monitor` 可在终端查看状态，按 Ctrl+C 收尾退出。

Windows 首次启动在 `%LOCALAPPDATA%\AndroidUSBTray\config.toml` 生成配置，日志写到同目录的 `android-usb-tray.log`。发布构建使用 `cargo build --release`，可直接启动 `target\release\android-usb-tray.exe`。

默认自动投屏、关闭自动共享、关闭登录自启，并设置已建立的隧道失联后关闭手机 VPN。只接入一台 USB 设备时可自动选中。多台设备接入时在托盘选择序列号。手动停止投屏或共享只对本次接入生效。

其他配置可用 `--config PATH` 指定。下面是常用设置。以路径形式指定的工具位置相对于配置文件解析，单独的可执行文件名从系统查找。APK 的相对路径以配置文件目录为准。

```toml
# device_serial = "手机的 ADB 序列号"
# adb_path = 'D:\Tools\android-platform-tools\adb.exe'
# scrcpy_path = 'D:\Tools\scrcpy\scrcpy.exe'
auto_mirror = true
auto_share = false
sharing_mode = "off" # off、computer_to_phone 或 phone_to_computer
close_vpn_on_disconnect = true
poll_interval_ms = 1000
disconnect_grace_ms = 2500
```

设备识别读取 `adb track-devices --proto-text` 的连接类型。ADB 查询错误暂停自动动作并退避，ADB 暂时离线保留会话，连续观测到 USB transport 缺失后回收资源。若首次重见同一序列号时 transport 已更换，会建立新会话。应用发起的 USB 功能切换有独立的重枚举窗口。轮询仍可能错过两次快照之间发生且未改变 transport 的变化。 [ADB 设备状态协议](https://android.googlesource.com/platform/packages/modules/adb/+/refs/heads/main/proto/adb_host.proto)

## 网络共享

从托盘的 **Network sharing** 选择共享方向。方向切换会等待应用管理的上一方向清理，本次停止的共享可从同一菜单手动启动。投屏独立，手机 USB 功能切换期间暂缓自动重启投屏。

### 使用电脑网络

1. 解压官方 gnirehtet 的 Windows Rust 版本，在配置中设置 `relay_path`，或将 `gnirehtet.exe` 加入 PATH。 [gnirehtet v2.5.1](https://github.com/Genymobile/gnirehtet/releases/tag/v2.5.1)
2. 从 [gnirehtet-dualstack 的 GitHub Actions](https://github.com/ghostroller/gnirehtet-dualstack/actions/workflows/android-usb-tray-vpn.yml) 打开成功的构建，在 **Artifacts** 中下载并解压 `android-usb-tray-vpn-debug`。APK 源码与自定义签名构建方式见[客户端构建说明](https://github.com/ghostroller/gnirehtet-dualstack/tree/master/android-usb-tray-vpn)。
3. 将 `android-usb-tray-vpn.apk` 放到配置文件旁，或设置 `apk_path` 指向该文件。Actions 的调试产物每次使用临时签名。已安装 APK 的覆盖升级要求沿用原有签名。
4. 连接手机，选择 **Use computer Internet**。应用会通过 ADB 安装客户端，首次安装和启动时按手机提示确认安装和 VPN 授权。

默认 relay 端口为 `31416`，可通过 `relay_port` 调整。托盘会在 VPN 授权及隧道握手后显示连接成功，在手机在线时可修改断线策略并等待 APK 确认。

### 使用手机网络

选择 **Use phone Internet** 时，应用读取当前 USB 功能，通过 Android 自带命令请求 RNDIS 共享，并在停止时尝试恢复原 USB 功能。Windows 展示手机切换、网卡出现、IPv4 地址和网关就绪、接口绑定联网探测及系统到探测地址所选路由。系统保留自己的路由优先级。

首版自动启用 RNDIS，依赖手机允许 ADB 切换 USB 功能且 Windows 有可用驱动。NCM 专用机型、IPv6 和其他操作系统的 USB 网卡尚未验收。

[需求文档](docs/requirements.md) · [验证记录](docs/verification.md)
