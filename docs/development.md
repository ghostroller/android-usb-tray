# Android USB Tray 开发与构建

以下命令在 Windows x64 上用 PowerShell 7 从仓库根目录运行。直接使用发布包请看[安装与首次投屏](../README.md)。

## 仓库结构

| 目录 | 职责 |
| --- | --- |
| [crates/aut](../crates/aut) | 桌面托盘、USB 会话、ADB 调用、投屏和网络共享。 |
| [crates/relay](../crates/relay) | 通过 Cargo 路径依赖链接到桌面程序的 Rust 转发库，支持 IPv4 和 IPv6。 |
| [android](../android) | 配套 APK，包含 VPN 服务和投屏暗屏助手。 |
| [i18n](../i18n) | [桌面](../i18n/desktop)、[Android](../i18n/android/res) 和[安装器](../i18n/installer)的中英文资源。 |
| [packaging](../packaging) | Windows 打包脚本、Inno Setup 安装脚本和安装回归测试。 |

## 构建和运行桌面端

安装支持 Rust 2024 版的稳定工具链、Cargo 和 MSVC C++ 构建工具。工作区默认构建 `android-usb-tray`，同时编译它依赖的 relay。

```powershell
cargo test --workspace --locked
cargo build --release --locked
```

默认 Windows x64 主机构建输出为 `target\release\android-usb-tray.exe`。要连接真机，须先按[安装说明](../README.md)安装 ADB 和 scrcpy，将两者的目录加入 PATH，并在手机上授权 USB 调试。

| 命令 | 用途 |
| --- | --- |
| `cargo run -- --scan` | 列出连接类型、授权状态和 ADB transport ID，然后退出。 |
| `cargo run` | 启动 Windows 托盘。首次启动在 `%LOCALAPPDATA%\AndroidUSBTray` 生成 `config.toml`，日志也写入该目录。 |
| `cargo run -- --monitor` | 在前台运行并打印状态，按 Ctrl+C 退出。 |

托盘和前台模式共享单实例锁。调试前先退出正在运行的托盘，避免新命令仅唤起旧实例。要隔离测试配置，可先创建一个空的 TOML 文件，再运行 `cargo run -- --config .\target\test.toml`，将示例路径换成该文件的路径。

## 构建配套 APK

安装 JDK 17、Android SDK Platform 35 和 Build Tools 35.0.0。设置 `JAVA_HOME` 和 `ANDROID_HOME`，也可用 `-JavaHome` 和 `-SdkRoot` 指定实际目录。未设置 `ANDROID_HOME` 时脚本会读取 `ANDROID_SDK_ROOT`。

```powershell
pwsh -File .\android\build-apk.ps1 -Test
```

`-Test` 会比较中英文资源键，并在电脑上运行 IP 数据包分帧测试。脚本默认生成并复用 `android/out/debug.keystore`，验证签名后输出 `android/out/android-usb-tray-vpn.apk`。测试网络共享或暗屏时，把 APK 放在配置文件旁，或用 `apk_path` 指向它。普通 USB 投屏无需此 APK。

## 构建 Windows 安装包和便携包

先构建 APK，再安装 Inno Setup 6 或 7。打包脚本优先从 PATH 查找 `ISCC.exe`，随后检查 Inno Setup 6 的默认目录，也可用 `-InnoSetup` 传入编译器完整路径。双语安装器需要 Inno Setup 的 `Languages\ChineseSimplified.isl`。缺少该文件时安装器仅显示英文，桌面托盘仍支持中英文。

```powershell
pwsh -File .\packaging\build-windows.ps1
```

[打包脚本](../packaging/build-windows.ps1)读取桌面 crate 的版本号，为 `x86_64-pc-windows-msvc` 构建 release 版 EXE，将它与 APK、许可证和第三方声明一起打包。默认在 `target/windows-packages` 输出 `*-debug-setup.exe`、`*-debug-portable.zip` 和 `*-debug-sha256.txt`。可用 `-OutputDir` 更换输出目录。

## 正式签名与打包

Windows v0.1.1 随附的 Android APK 为 v0.1.2（`versionCode = 4`），从该发行包起启用新的正式签名密钥。后续 APK 升级应保持同一包名和签名身份，并递增 [AndroidManifest.xml](../android/AndroidManifest.xml) 中的 `versionCode`。

1. 在本地签名机上使用仓库之外的正式密钥库。通过构建环境提供 `ANDROID_TRAY_KEYSTORE_PASSWORD`，密钥密码不同时另设 `ANDROID_TRAY_KEY_PASSWORD`。不要把密钥库、密码或私有路径写进仓库、命令历史或 CI 日志。
2. 依照 [Android 签名说明](../android/README.md)设置本地变量 `$keystore` 和 `$alias`，分别指向密钥库及其签名别名，然后构建 APK。

   ```powershell
   pwsh -File .\android\build-apk.ps1 -Test -SigningKeystore $keystore -SigningAlias $alias
   ```

3. 确认脚本成功，并将输出的签名证书指纹与正式发行证书核对。调试和正式构建默认写入同一个 APK 路径，打包前请确认文件未被覆盖。

   ```powershell
   pwsh -File .\packaging\build-windows.ps1 -ReleasePackage -ApkPath .\android\out\android-usb-tray-vpn.apk
   ```

`-ReleasePackage` 要求明确传入 `-ApkPath`，并去掉发布文件名中的 `-debug`。APK 签名由前一步完成。手机上如已安装旧签名或调试签名的客户端，需先断开 VPN，卸载旧客户端，再安装新 APK 并重新授权。卸载会清除该客户端的本地数据。

## 持续集成与安装测试

[Windows CI](../.github/workflows/windows-ci.yml) 运行工作区测试、APK 测试和打包，并用[安装回归脚本](../packaging/test-windows-installer.ps1)检查安装、运行中升级、卸载、配置保留及登录自启行为。手动运行该脚本时，使用没有 AUT 数据、快捷方式、登录自启项或运行实例的 Windows 测试账户。

CI 上传 `android-usb-tray-windows-x64-debug` 和 `android-usb-tray-vpn-debug` 两份测试产物。每次运行生成临时调试密钥，同一次运行中的安装包和便携包使用同一份 APK。真机验收步骤和结果见[验证记录](verification.md)。

## USB 设备识别

[ADB 读取逻辑](../crates/aut/src/process.rs)通过 `adb track-devices --proto-text` 获取首帧设备快照。[会话管理](../crates/aut/src/session.rs)按序列号、连接类型和 transport ID 判断设备是否仍在同一会话中。

- 默认每 1 秒轮询。查询失败时暂停自动动作并退避重试。ADB 暂时离线时保留会话，USB 设备持续缺失时按 `disconnect_grace_ms` 确认断开，默认宽限 2.5 秒。
- 同一序列号的 transport ID 变化通常触发新会话。AUT 主动切换 USB 功能时，最多保留 20 秒供设备重新枚举。两次快照之间短暂断开且 transport ID 未变化时，轮询可能无法察觉。

## 双栈转发

选择“使用电脑网络”时，[桌面端](../crates/aut/src/network/reverse.rs)在进程内启动 relay，默认端口为 `31416`，通过 `adb reverse` 连接手机的 VPN 客户端。默认只转发 IPv4。旧配置的 `relay_path` 已不再使用。

启用 `enable_ipv6 = true` 并重启后，每次新建会话都会检查 APK 的 IPv6 能力。若客户端支持，电脑依次尝试连接 Cloudflare、Google 和阿里云公共 DNS 地址的 IPv6 TCP 443 端口，每个地址最多等待 750 毫秒，任一成功即停止探测。探测只建立 TCP 连接，用于判断电脑的 IPv6 出口是否可用。

客户端不支持、探测失败或主机不支持 IPv6 套接字时，会话回退到 IPv4，托盘和日志会显示原因。双栈模式支持单播 TCP 和 UDP。会话内重启 relay 会沿用已选模式，重新接入后重新协商。
