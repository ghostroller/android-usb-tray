# Android USB Tray

Android USB Tray 在已授权的 Android 手机通过 USB 接入时启动 scrcpy。Windows 托盘可选择目标设备、控制投屏和双向网络共享、设置登录自启，以及查看日志。Linux 和 macOS 保留前台入口，首版在 Windows 验收。

## 仓库结构

| 目录 | 内容 |
| --- | --- |
| `crates/aut` | Rust 桌面托盘、USB 会话、ADB 和平台适配，构建产物为 `android-usb-tray`。 |
| `crates/relay` | 由桌面端通过工作区路径依赖使用的 Rust 转发库，支持 IPv4 和 IPv6。 |
| `android` | 一个配套 APK，包含反向共享的 VPN 服务和投屏时的暗屏助手。 |

## 构建和运行

Windows x64 的安装版和便携版使用同一套桌面程序与 Android 配套 APK。下载当前版本已上传的包。 [AUT Releases](https://github.com/ghostroller/android-usb-tray/releases)

- **安装版**运行 `*-setup.exe`，按当前用户安装，无需管理员权限。默认安装到 `%LOCALAPPDATA%\Programs\Android USB Tray`，可从开始菜单启动。配置、日志和配套 APK 位于 `%LOCALAPPDATA%\AndroidUSBTray`。升级前安装器会请求已运行的安装版托盘正常退出，配置和登录自启设置继续沿用。Windows 应用列表可卸载，卸载保留配置和日志，并清理指向该安装版的登录自启项。
- **便携版**解压到固定的可写目录，再运行 `Start Android USB Tray.cmd`。它使用同目录的 `config.toml` 和 APK。移动目录后，需重新设置登录自启。

右键托盘图标可开启 **Start at sign-in**，并设置自动投屏、熄屏和网络共享。初次运行须将 ADB 加入 PATH，或在配置中设置 `adb_path`。启用投屏时还需 scrcpy。

1. 安装 Rust、Android SDK Platform-Tools 和 scrcpy，使 `adb` 和 `scrcpy` 可从 PATH 调用。
2. 在手机启用 USB 调试，插线并允许本机调试。运行 `cargo run -- --scan` 查看连接类型、授权状态和 ADB transport。
3. 运行 `cargo run` 启动 Windows 托盘。使用 `cargo run -- --monitor` 可在终端查看状态，按 Ctrl+C 收尾退出。

从仓库根目录运行 Cargo，默认构建桌面端及工作区内的 relay。用 `cargo test --workspace --locked` 运行两个 crate 的测试，用 `cargo build --release --locked` 生成 `target\release\android-usb-tray.exe`。Windows 首次启动在 `%LOCALAPPDATA%\AndroidUSBTray\config.toml` 生成配置，日志也写入该目录。

### 界面语言

AUT 支持简体中文和英文。右键托盘图标，在 **语言 / Language** 中选择 **跟随系统**、**简体中文**或 **English**。选择会写入配置文件，重新打开菜单即可看到新语言。旧配置默认跟随系统，中文系统显示简体中文，其余语言使用英文。也可以直接设置 `language = "auto"`、`"zh-CN"` 或 `"en"`。

命令行的 `--scan` 和 `--monitor` 使用配置语言，`--help` 使用系统语言。日志文件继续使用英文，ADB、scrcpy 和系统返回的诊断详情保留原文。Windows 安装器可独立选择语言，Android VPN 通知随手机系统语言显示，需要安装新版配套 APK。

项目界面文案统一维护在 [i18n](i18n) 下，按 [桌面](i18n/desktop)、[Android](i18n/android/res) 和 [安装器](i18n/installer) 存放。

### 构建配套 APK

在 Windows 上安装 JDK 17、Android SDK Platform 35 和 Build Tools 35.0.0，再从仓库根目录运行。

```powershell
pwsh -File .\android\build-apk.ps1 -Test
```

产物位于 `android/out/android-usb-tray-vpn.apk`。脚本使用 `ANDROID_HOME` 或 `ANDROID_SDK_ROOT`，也可用 `-SdkRoot` 指定 Android SDK。正式发行沿用既有签名。 [APK 构建与签名说明](android/README.md) · [Windows CI](.github/workflows/windows-ci.yml)

默认自动投屏、关闭自动共享、关闭登录自启，并设置已建立的隧道失联后关闭手机 VPN。只接入一台 USB 设备时可自动选中。多台设备接入时在托盘选择序列号。手动停止投屏或共享只对本次接入生效。

其他配置可用 `--config PATH` 指定。下面是常用设置。以路径形式指定的工具位置相对于配置文件解析，单独的可执行文件名从系统查找。Windows 下，如果只指定了 scrcpy 文件名且启动时找不到它，AUT 会按顺序重新查找系统和用户 PATH 中的绝对目录。更新 PATH 后可直接在托盘选择“重新投屏”。APK 的相对路径以配置文件目录为准。

```toml
# device_serial = "手机的 ADB 序列号"
# adb_path = 'D:\Tools\android-platform-tools\adb.exe'
# scrcpy_path = 'D:\Tools\scrcpy\scrcpy.exe'
auto_mirror = true
scrcpy_keyboard = "sdk" # sdk 或 uhid
dark_screen_while_mirroring = false
auto_share = false
sharing_mode = "off" # off、computer_to_phone 或 phone_to_computer
close_vpn_on_disconnect = true
enable_ipv6 = false
poll_interval_ms = 1000
disconnect_grace_ms = 2500
```

将 `scrcpy_keyboard` 设为 `"uhid"` 并重启 AUT，可让 scrcpy 模拟 Android 的物理键盘，适合在手机上通过输入法输入。`"sdk"` 使用 scrcpy 的默认键盘模式。 [scrcpy 键盘模式](https://github.com/Genymobile/scrcpy/blob/master/doc/keyboard.md)

设备识别读取 `adb track-devices --proto-text` 的连接类型。ADB 查询错误暂停自动动作并退避，ADB 暂时离线保留会话，连续观测到 USB transport 缺失后回收资源。若首次重见同一序列号时 transport 已更换，会建立新会话。应用发起的 USB 功能切换有独立的重枚举窗口。轮询仍可能错过两次快照之间发生且未改变 transport 的变化。 [ADB 设备状态协议](https://android.googlesource.com/platform/packages/modules/adb/+/refs/heads/main/proto/adb_host.proto)

### 构建 Windows 安装包和便携包

构建配套 APK 并安装 Inno Setup 6 后，从仓库根目录运行。默认生成文件名带有 debug 的测试包。若 `ISCC.exe` 位置不同，可用 `-InnoSetup` 指定。

```powershell
pwsh -File .\packaging\build-windows.ps1
```

脚本构建 Windows x64 程序，在 `target/windows-packages` 生成安装包、便携 ZIP 和 SHA-256 校验文件。可用 `-ApkPath` 指定其他已签名 APK。正式发行需要传入 `-ReleasePackage` 和 `-ApkPath`，指定用现有 release 密钥签好的 APK。Windows CI 会构建调试签名 APK，运行 Rust、APK 和安装回归测试，再上传测试包。CI 的调试签名每次会变动，适合测试安装，替换已有正式版 APK 时需要先卸载手机端的旧 APK。 [Windows CI](.github/workflows/windows-ci.yml)

## 投屏期间熄屏

默认保持手机屏幕行为。需要熄灭手机物理屏幕并继续投屏时，可勾选托盘的 **Keep phone screen dark while mirroring**，或设置 `dark_screen_while_mirroring = true`。此功能需要 Android USB Tray VPN APK v0.1.2 或更新版本。缺少客户端时 AUT 会使用 `apk_path` 安装，已有旧版时请先升级。单独启用熄屏功能无需连接 VPN。

手机端助手需要支持硬件亮度控制的物理屏幕。它在投屏时暂时调暗屏幕，并在停止投屏、取消该选项或拔掉 USB 时尝试恢复原亮度。此过程不会要求 Android 进入休眠或锁屏。恢复后仍遵循手机本身的屏幕与锁定状态。拔线时由手机独立检测 USB 状态，电脑意外退出时由助手超时恢复。托盘的 **Phone display** 状态和日志会显示助手的启动和恢复结果。

## 网络共享

从托盘的 **Network sharing** 选择共享方向。方向切换会等待应用管理的上一方向清理，本次停止的共享可从同一菜单手动启动。投屏独立，手机 USB 功能切换期间暂缓自动重启投屏。

### 使用电脑网络

工作区中的 Rust relay 随桌面程序构建，在同一进程内按需启动，默认使用 IPv4 TCP/UDP 转发。旧配置中的 `relay_path` 会被忽略。 [Relay 源码与来源](crates/relay)

1. 正式 Windows 安装包和便携包提供正式签名的 APK。源码构建按上面的步骤生成配套的 `android-usb-tray-vpn.apk`。
2. 将 APK 放到配置文件旁，或用 `apk_path` 指定。AUT 会复用已安装的兼容客户端。覆盖升级请使用同签名的 APK；从旧调试签名切换到正式签名时，先卸载旧客户端，再安装新版并重新授权 VPN。
3. 连接手机，选择 **Use computer Internet**。应用会通过 ADB 安装客户端，首次安装和启动时按手机提示确认安装和 VPN 授权。

默认 relay 端口为 `31416`，可通过 `relay_port` 调整。托盘会在 VPN 授权及隧道握手后显示连接成功，在手机在线时可修改断线策略并等待 APK 确认。

将配置改为 `enable_ipv6 = true` 并重启托盘，可为「使用电脑网络」启用双栈。每次新建会话时，应用先确认 APK 支持 IPv6，再尝试从电脑经 IPv6 依次连接 Cloudflare、Google 和阿里云公共 DNS 的公开端点的 TCP 443 端口。任一连接成功即可继续协商 IPv6，每个端点最多等待 750 毫秒。探测只尝试 TCP 连接。[Cloudflare 端点](https://developers.cloudflare.com/1.1.1.1/infrastructure/network-operators/) · [Google 端点](https://developers.google.com/speed/public-dns/docs/using) · [阿里云端点](https://help.aliyun.com/zh/dns/free-service-disclaimer)

旧版 APK、探测失败或电脑 IPv6 套接字不可用时，新会话使用 IPv4，并在托盘和日志显示原因。双栈会话需要 APK 明确确认相应 VPN 设置。单次会话的 relay 重启沿用选定模式，重新插拔后重新判断。双栈转发覆盖普通的单播 TCP/UDP，探测结果用于判断电脑的 IPv6 TCP 上游。

### 使用手机网络

选择 **Use phone Internet** 时，应用读取当前 USB 功能，通过 Android 自带命令请求 RNDIS 共享，并在停止时尝试恢复原 USB 功能。Windows 展示手机切换、网卡出现、IPv4 地址和网关就绪、接口绑定联网探测及系统到探测地址所选路由。系统保留自己的路由优先级。

首版自动启用 RNDIS，依赖手机允许 ADB 切换 USB 功能且 Windows 有可用驱动。NCM 专用机型、IPv6 和其他操作系统的 USB 网卡尚未验收。

[需求文档](docs/requirements.md) · [验证记录](docs/verification.md)
