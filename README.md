# Android USB Tray

Android USB Tray 在已授权的 Android 手机通过 USB 接入时启动 scrcpy。Windows 托盘可选择目标设备、控制投屏和双向网络共享、设置登录自启，以及查看日志。Linux 和 macOS 保留前台入口，首版在 Windows 验收。

## Windows 安装与首次投屏

**按默认配置使用自动投屏时，必须先安装 ADB 和 scrcpy，并将两者所在的目录加入 Windows 的 `PATH` 环境变量，再启动 Android USB Tray。**

Android USB Tray（AUT）直接调用 ADB 识别手机、管理 USB 连接，再启动 scrcpy 显示手机画面。安装版和便携版都不附带这两个工具。使用发布包无需安装 Rust 或 Android Studio。

### 1. 安装 ADB 和 scrcpy

以下以 Windows x64 为例。目录可以自选，后续步骤请使用实际解压路径。

| 工具 | 下载和安装 | 解压后应能找到 |
| --- | --- | --- |
| ADB | 打开 [Google 官方 Platform-Tools 下载页](https://developer.android.com/tools/releases/platform-tools?hl=zh-cn)，选择 Windows 版，完整解压 ZIP。 | `C:\Tools\platform-tools\adb.exe` |
| scrcpy | 打开 [scrcpy 官方 Windows 安装页](https://github.com/Genymobile/scrcpy/blob/master/doc/windows.md)，下载 `scrcpy-win64-v*.zip`，完整解压，可将解压出的目录改名为 `scrcpy`。 | `C:\Tools\scrcpy\scrcpy.exe` |

请保留两个工具目录中的其他文件，包括 DLL 和 `scrcpy-server`。如果已通过 Android Studio 安装 Platform-Tools，可以直接使用现有的 `platform-tools` 目录。

### 2. 将两个工具目录加入 PATH

1. 按 **Win + R**，输入 `sysdm.cpl` 并回车，打开 **高级 → 环境变量**。
2. 在上方的 **用户变量** 中选中 **Path → 编辑**，点击 **新建**，依次添加 `C:\Tools\platform-tools` 和 `C:\Tools\scrcpy`，每行一个目录，保留已有条目。如果没有 `Path`，新建名为 `Path` 的用户变量，变量值填 `C:\Tools\platform-tools;C:\Tools\scrcpy`。
3. 检查每个目录是否直接包含对应的 EXE。路径末尾不要加 `adb.exe` 或 `scrcpy.exe`。
4. scrcpy 目录中可能也有一份 `adb.exe`。建议将 `platform-tools` 排在 `scrcpy` 前面，逐个点击 **确定** 保存。
5. 关闭旧终端，从开始菜单重新打开 PowerShell，在工具目录以外的位置运行以下命令。

```powershell
where.exe adb
where.exe scrcpy
adb version
scrcpy --version
```

前两条命令应列出对应 EXE 的完整路径，后两条应显示版本号。如果 `where.exe adb` 列出了多份，检查第一条是否指向想用的 ADB。确认两个工具都能运行后再继续。

### 3. 启用 USB 调试并授权电脑

1. 在手机的 **设置 → 关于手机** 中连续点按 **版本号** 7 次，直到提示已启用开发者选项。各品牌的入口可能不同，详见 [Android 开发者选项说明](https://developer.android.com/studio/debug/dev-options?hl=zh-cn)。
2. 在设置中搜索 **开发者选项**，打开 **USB 调试**。用支持数据传输的 USB 线连接电脑，保持手机解锁。
3. 在 PowerShell 中运行以下命令。首次连接时，在手机上核对并允许这台电脑调试，然后再次运行命令。

```powershell
adb devices -l
```

手机序列号后显示 `device` 表示已连接并授权。首次测试建议只接一台手机。可以运行 `scrcpy` 试投屏，看到手机画面后关闭该窗口，再交给 AUT 自动启动。

### 4. 下载并启动 Android USB Tray

打开 [Android USB Tray 发布页](https://github.com/ghostroller/android-usb-tray/releases)，展开对应版本的 **Assets**。Windows x64 从 v0.1.1 起提供以下两种包，任选一种即可。

| 版本 | 安装和启动 | 配置、日志和配套 APK |
| --- | --- | --- |
| 便携版（`*-portable.zip`） | 完整解压到固定的可写目录，双击 **`Start Android USB Tray.cmd`**。直接双击 EXE 会读取默认配置，跳过便携目录中的配置。 | 解压目录 |
| 安装版（`*-setup.exe`） | 运行安装程序，按向导完成当前用户安装，无需管理员权限。安装完成后可从开始菜单启动。 | `%LOCALAPPDATA%\AndroidUSBTray` |

从 v0.1.0 便携版升级时，先退出托盘，解压新包到临时目录。将新版文件复制到原目录，**保留原来的 `config.toml`**，然后用启动脚本重新启动。

启动后，在任务栏右下角的通知区域查找托盘图标，必要时展开隐藏图标。右键打开菜单，确认设备状态为 **ADB 已连接 / ADB online**。默认开启 **自动投屏 / Mirror automatically**，手机画面会在 scrcpy 窗口中显示。连接多台手机时，在 **目标设备 / Target device** 中选择序列号。

需要开机登录后自动运行时，勾选 **登录时自动启动 / Start at sign-in**。移动便携版目录后，请重新设置该选项。

### 安装问题排查

| 现象 | 处理方法 |
| --- | --- |
| PowerShell 找不到 `adb` 或 `scrcpy` | 在资源管理器中找到对应 EXE，核对它所在的目录是否已加入 `Path`。检查解压时是否多套了一层目录，保存后重新打开终端。 |
| `adb devices -l` 显示 `unauthorized` | 解锁手机，确认 USB 调试授权。没有弹窗时重新插拔数据线，再运行命令。 |
| 设备列表为空或显示 `offline` | 检查 USB 调试和数据线，换一个 USB 端口重新连接。Windows 无法识别设备时，按手机品牌安装 [OEM USB 驱动](https://developer.android.com/studio/run/oem-usb?hl=zh-cn)。 |
| 终端能运行工具，托盘仍提示 `program not found` | 右键托盘选择 **退出 Android USB 托盘 / Exit Android USB Tray**，再从开始菜单或便携版启动脚本重新启动。如果配置中写了工具的完整路径，请检查该文件是否仍存在。 |
| ADB 已连接但没有画面 | 检查 **目标设备** 和 **自动投屏**，点击 **重新投屏 / Reconnect mirroring**。仍然失败时，通过 **打开日志 / Open log** 查看 `android-usb-tray.log` 中的 scrcpy 错误。 |

## 使用与配置

默认关闭自动共享和登录自启，已建立的隧道失联后会关闭手机 VPN。手动停止投屏或共享只对本次接入生效。

安装版默认安装到 `%LOCALAPPDATA%\Programs\Android USB Tray`。升级时安装器会请求正在运行的安装版托盘正常退出，保留配置和登录自启设置。从 Windows 应用列表卸载会保留配置和日志，并清理指向该安装版的登录自启项。

### 界面语言

AUT 支持简体中文和英文。右键托盘图标，在 **语言 / Language** 中选择 **跟随系统**、**简体中文**或 **English**。选择会写入配置文件，重新打开菜单即可看到新语言。旧配置默认跟随系统，中文系统显示简体中文，其余语言使用英文。也可以直接设置 `language = "auto"`、`"zh-CN"` 或 `"en"`。

命令行的 `--scan` 和 `--monitor` 使用配置语言，`--help` 使用系统语言。日志文件继续使用英文，ADB、scrcpy 和系统返回的诊断详情保留原文。Windows 安装器可独立选择语言，Android VPN 通知随手机系统语言显示，需要安装新版配套 APK。

### 配置文件

退出托盘后编辑对应版本的 `config.toml`，保存并重新启动。可用 `--config PATH` 指定其他配置文件。工具和 APK 的相对路径以配置文件目录为准。需要固定工具版本时，可在 `adb_path` 和 `scrcpy_path` 中填写 EXE 的完整路径。

从 Windows 版 v0.1.1 起，如果 `scrcpy_path` 只写了文件名且托盘找不到它，AUT 会依次查找系统和用户 PATH 中的绝对目录。此时更新 PATH 后可直接点击 **重新投屏**。更改 ADB 的 PATH 后请退出并重启托盘。

```toml
# device_serial = "手机的 ADB 序列号"
# adb_path = 'C:\Tools\platform-tools\adb.exe'
# scrcpy_path = 'C:\Tools\scrcpy\scrcpy.exe'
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

## 投屏期间熄屏

默认保持手机屏幕行为。需要熄灭手机物理屏幕并继续投屏时，可勾选托盘的 **Keep phone screen dark while mirroring**，或设置 `dark_screen_while_mirroring = true`。此功能需要 Android USB Tray VPN APK v0.1.2 或更新版本。缺少客户端时 AUT 会使用 `apk_path` 安装，已有旧版时请先升级。单独启用熄屏功能无需连接 VPN。

手机端助手需要支持硬件亮度控制的物理屏幕。它在投屏时暂时调暗屏幕，并在停止投屏、取消该选项或拔掉 USB 时尝试恢复原亮度。此过程不会要求 Android 进入休眠或锁屏。恢复后仍遵循手机本身的屏幕与锁定状态。拔线时由手机独立检测 USB 状态，电脑意外退出时由助手超时恢复。托盘的 **Phone display** 状态和日志会显示助手的启动和恢复结果。

## 网络共享

从托盘的 **Network sharing** 选择共享方向。方向切换会等待应用管理的上一方向清理，本次停止的共享可从同一菜单手动启动。投屏独立，手机 USB 功能切换期间暂缓自动重启投屏。

### 使用电脑网络

工作区中的 Rust relay 随桌面程序构建，在同一进程内按需启动，默认使用 IPv4 TCP/UDP 转发。旧配置中的 `relay_path` 会被忽略。 [Relay 源码与来源](crates/relay)

1. 正式 Windows 安装包和便携包提供正式签名的 APK。使用源码时请先[构建配套 APK](#构建配套-apk)，生成 `android-usb-tray-vpn.apk`。
2. 将 APK 放到配置文件旁，或用 `apk_path` 指定。AUT 会复用已安装的兼容客户端。覆盖升级请使用同签名的 APK；从旧调试签名切换到正式签名时，先卸载旧客户端，再安装新版并重新授权 VPN。
3. 连接手机，选择 **Use computer Internet**。应用会通过 ADB 安装客户端，首次安装和启动时按手机提示确认安装和 VPN 授权。

默认 relay 端口为 `31416`，可通过 `relay_port` 调整。托盘会在 VPN 授权及隧道握手后显示连接成功，在手机在线时可修改断线策略并等待 APK 确认。

将配置改为 `enable_ipv6 = true` 并重启托盘，可为「使用电脑网络」启用双栈。每次新建会话时，应用先确认 APK 支持 IPv6，再尝试从电脑经 IPv6 依次连接 Cloudflare、Google 和阿里云公共 DNS 的公开端点的 TCP 443 端口。任一连接成功即可继续协商 IPv6，每个端点最多等待 750 毫秒。探测只尝试 TCP 连接。[Cloudflare 端点](https://developers.cloudflare.com/1.1.1.1/infrastructure/network-operators/) · [Google 端点](https://developers.google.com/speed/public-dns/docs/using) · [阿里云端点](https://help.aliyun.com/zh/dns/free-service-disclaimer)

旧版 APK、探测失败或电脑 IPv6 套接字不可用时，新会话使用 IPv4，并在托盘和日志显示原因。双栈会话需要 APK 明确确认相应 VPN 设置。单次会话的 relay 重启沿用选定模式，重新插拔后重新判断。双栈转发覆盖普通的单播 TCP/UDP，探测结果用于判断电脑的 IPv6 TCP 上游。

### 使用手机网络

选择 **Use phone Internet** 时，应用读取当前 USB 功能，通过 Android 自带命令请求 RNDIS 共享，并在停止时尝试恢复原 USB 功能。Windows 展示手机切换、网卡出现、IPv4 地址和网关就绪、接口绑定联网探测及系统到探测地址所选路由。系统保留自己的路由优先级。

首版自动启用 RNDIS，依赖手机允许 ADB 切换 USB 功能且 Windows 有可用驱动。NCM 专用机型、IPv6 和其他操作系统的 USB 网卡尚未验收。

## 从源码构建

### 仓库结构

| 目录 | 内容 |
| --- | --- |
| `crates/aut` | Rust 桌面托盘、USB 会话、ADB 和平台适配，构建产物为 `android-usb-tray`。 |
| `crates/relay` | 由桌面端通过工作区路径依赖使用的 Rust 转发库，支持 IPv4 和 IPv6。 |
| `android` | 一个配套 APK，包含反向共享的 VPN 服务和投屏时的暗屏助手。 |
| [i18n](i18n) | [桌面](i18n/desktop)、[Android](i18n/android/res) 和 [安装器](i18n/installer) 的界面文案。 |

### 构建和运行桌面端

安装 Rust 和 Cargo。运行桌面端前，先按本文开头的步骤安装 ADB 和 scrcpy，配置 PATH 并授权手机。以下命令均在仓库根目录运行。

| 命令 | 用途 |
| --- | --- |
| `cargo run -- --scan` | 查看连接类型、授权状态和 ADB transport。 |
| `cargo run` | 启动 Windows 托盘，首次启动会生成 `%LOCALAPPDATA%\AndroidUSBTray\config.toml`，日志也写入该目录。 |
| `cargo run -- --monitor` | 在终端查看状态，按 Ctrl+C 退出。 |
| `cargo test --workspace --locked` | 运行桌面端和 relay 的测试。 |
| `cargo build --release --locked` | 构建桌面端及工作区内的 relay，在 Windows 上生成 `target\release\android-usb-tray.exe`。 |

### 构建配套 APK

在 Windows 上安装 JDK 17、Android SDK Platform 35 和 Build Tools 35.0.0，再从仓库根目录运行。

```powershell
pwsh -File .\android\build-apk.ps1 -Test
```

产物位于 `android/out/android-usb-tray-vpn.apk`。脚本使用 `ANDROID_HOME` 或 `ANDROID_SDK_ROOT`，也可用 `-SdkRoot` 指定 Android SDK。正式发行沿用既有签名。 [APK 构建与签名说明](android/README.md) · [Windows CI](.github/workflows/windows-ci.yml)

### 构建 Windows 安装包和便携包

构建配套 APK 并安装 Inno Setup 6 或 7 后，从仓库根目录运行。默认生成文件名带有 debug 的测试包。若 `ISCC.exe` 位置不同，可用 `-InnoSetup` 指定。生成双语安装器需要 Inno Setup 的 `Languages\ChineseSimplified.isl`。缺少此文件时安装器仅显示英文，桌面托盘仍支持中英文。

```powershell
pwsh -File .\packaging\build-windows.ps1
```

脚本构建 Windows x64 程序，在 `target/windows-packages` 生成安装包、便携 ZIP 和 SHA-256 校验文件。可用 `-ApkPath` 指定其他已签名 APK。正式发行需要传入 `-ReleasePackage` 和 `-ApkPath`，指定用现有 release 密钥签好的 APK。Windows CI 会构建调试签名 APK，运行 Rust、APK 和安装回归测试，再上传测试包。CI 的调试签名每次会变动，适合测试安装，替换已有正式版 APK 时需要先卸载手机端的旧 APK。 [Windows CI](.github/workflows/windows-ci.yml)

[需求文档](docs/requirements.md) · [验证记录](docs/verification.md)
