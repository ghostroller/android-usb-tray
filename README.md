# Android USB Tray

在 Windows 上插入已授权的 Android 手机，自动启动 [scrcpy](https://github.com/Genymobile/scrcpy) 投屏。右键托盘图标即可切换设备、控制投屏，或让手机和电脑通过 USB 共享网络。

本项目在 [Genymobile/gnirehtet](https://github.com/Genymobile/gnirehtet) 的基础上开发，沿用其 Rust 网络转发核心和 Android 数据包处理代码，增加了托盘控制、USB 自动连接和双向网络共享。

[下载 Windows x64 版](https://github.com/ghostroller/android-usb-tray/releases/latest) · [常用操作](#常用操作) · [常见问题](#常见问题) · [开发文档](docs/development.md)

## 安装与首次投屏

> **必须先安装 ADB 和 scrcpy，并将两个工具所在的目录都加入 Windows 的 `PATH`。** 安装版和便携版都不附带这两个工具。普通投屏无需安装手机端 APK。

### 1. 下载并解压两个工具

| 工具 | 官方下载 | 解压后的文件示例 |
| --- | --- | --- |
| ADB | [Android SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools?hl=zh-cn) 的 Windows 版 | `C:\Tools\platform-tools\adb.exe` |
| scrcpy | [scrcpy Windows 版](https://github.com/Genymobile/scrcpy/blob/master/doc/windows.md) 的 `scrcpy-win64-v*.zip` | `C:\Tools\scrcpy\scrcpy.exe` |

完整解压两个 ZIP，保留 DLL 和 `scrcpy-server` 等文件。如果已有 Platform-Tools，可以直接使用现有目录。

### 2. 配置并验证 PATH

1. 按 **Win + R**，输入 `sysdm.cpl` 并回车，打开 **高级 → 环境变量**。
2. 在 **用户变量** 中选中 **Path → 编辑 → 新建**，分别添加 `C:\Tools\platform-tools` 和 `C:\Tools\scrcpy`。按实际位置填写，每行一个目录，保留已有条目。
3. scrcpy 可能自带另一份 `adb.exe`。建议把 `platform-tools` 排在 `scrcpy` 前面。逐个点击 **确定** 保存。
4. 从开始菜单重新打开 PowerShell，运行以下命令。

```powershell
where.exe adb
where.exe scrcpy
adb version
scrcpy --version
```

前两条应列出 EXE 的完整路径，后两条应显示版本号。若 `where.exe adb` 列出多份，检查第一条是否指向你要使用的 ADB。

### 3. 连接并授权手机

1. 在手机 **设置 → 关于手机** 中连续点按 **版本号** 7 次，进入[开发者选项](https://developer.android.com/studio/debug/dev-options?hl=zh-cn)，开启 **USB 调试**。
2. 用支持数据传输的 USB 线连接电脑，解锁手机，运行 `adb devices -l`。
3. 在手机上允许这台电脑调试，再运行一次命令。序列号后显示 `device` 即表示授权成功。

### 4. 启动 Android USB Tray

打开[发布页](https://github.com/ghostroller/android-usb-tray/releases/latest)，在 **Assets** 中任选一种 Windows x64 包。

| 版本 | 启动方法 | 配置和日志位置 |
| --- | --- | --- |
| 安装版 `*-setup.exe` | 运行安装向导，从开始菜单启动 | `%LOCALAPPDATA%\AndroidUSBTray` |
| 便携版 `*-portable.zip` | 完整解压到可写目录，双击 **`Start Android USB Tray.cmd`** | 解压目录 |

启动后，在任务栏右下角找到托盘图标。默认开启自动投屏，连接一台已授权的手机后就会显示画面。便携版请使用启动脚本，直接双击 EXE 会跳过同目录的配置。

## 常用操作

右键托盘图标即可操作。连接多台手机时，先在 **目标设备** 中选择要使用的手机。

| 想做什么 | 托盘菜单 |
| --- | --- |
| 重新连接或暂停投屏 | **重新投屏** 或 **停止投屏**。手动停止只影响本次连接。 |
| 投屏时调暗手机屏幕 | 勾选 **投屏时保持手机暗屏**。需要配套 APK 和兼容的手机。 |
| 手机使用电脑网络 | **网络共享 → 使用电脑网络**。首次按手机提示安装配套 APK 并允许 VPN。 |
| 电脑使用手机流量 | **网络共享 → 使用手机网络**。需要手机支持 USB 共享和 Windows 对应的网卡驱动。 |
| 登录 Windows 后自动运行 | 勾选 **登录时自动启动**。便携版移动目录后需重新设置。 |
| 切换中英文 | **语言 / Language** → 跟随系统、简体中文或 English。 |

自动共享网络默认关闭。需要每次插线自动共享时，先选择共享方向，再勾选 **自动共享网络**。

## 从旧版升级

- **电脑端**升级前先退出托盘。安装版运行新版安装程序。便携版解压到临时目录后复制到原目录，保留自己的 `config.toml`。
- **手机端**升级时请注意签名变化。Windows v0.1.1 随附的 Android USB Tray VPN v0.1.2 已更换签名。安装新版 APK 前，请先断开 VPN，卸载旧签名的同名应用，再安装新版并重新授权。卸载会清除该应用的本地数据。仅使用普通投屏可跳过这一步。

## 常见问题

| 现象 | 处理方法 |
| --- | --- |
| 提示 `program not found` | 检查 PATH 中是否填入了直接包含 EXE 的目录。在新终端验证版本后，点击 **重新投屏**。若改动了 ADB 路径，请退出并重启托盘。 |
| `adb devices -l` 显示 `unauthorized` | 解锁手机并允许 USB 调试。未弹窗时重新插拔数据线。 |
| 设备列表为空或显示 `offline` | 检查 USB 调试、数据线和端口。必要时安装手机厂商的 [USB 驱动](https://developer.android.com/studio/run/oem-usb?hl=zh-cn)。 |
| ADB 已连接但没有画面 | 检查 **目标设备** 和 **自动投屏**。通过 **打开日志** 查看 `android-usb-tray.log` 中的错误。 |

[配置文件与高级选项](docs/configuration.md) · [源码构建与打包](docs/development.md) · [验证记录](docs/verification.md) · [项目需求](docs/requirements.md)

## 开源许可

Android USB Tray 采用 [Apache-2.0](LICENSE) 许可证。第三方代码保留各自的许可和版权声明。详见 [NOTICE](NOTICE)、[gnirehtet 转发核心](crates/relay/README.md) 和 [Android 配套应用](android/README.md)。
