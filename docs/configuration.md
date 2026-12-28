# Android USB Tray 配置

日常使用可直接从[托盘菜单](../README.md#常用操作)修改设置。手动编辑 `config.toml` 前先退出托盘，保存文件后重新启动。保留已有设置，只修改需要调整的行，避免重复定义同一个键。

## 文件位置

| 启动方式 | 配置文件 |
| --- | --- |
| 开始菜单或直接运行 EXE | `%LOCALAPPDATA%\AndroidUSBTray\config.toml` |
| 便携版 `Start Android USB Tray.cmd` | 启动脚本所在目录的 `config.toml` |
| `android-usb-tray.exe --config PATH` | 指定的已有 TOML 文件 |

日志 `android-usb-tray.log` 和默认的配套 APK 位于配置文件旁。工具和 APK 的相对路径从配置文件所在目录解析。

## 常用设置

```toml
language = "auto"
# device_serial = "手机的 ADB 序列号"
adb_path = "adb"
scrcpy_path = "scrcpy"
apk_path = "android-usb-tray-vpn.apk"
auto_mirror = true
scrcpy_keyboard = "sdk"
dark_screen_while_mirroring = false
auto_share = false
sharing_mode = "off"
close_vpn_on_disconnect = true
enable_ipv6 = false
relay_port = 31416
poll_interval_ms = 1000
disconnect_grace_ms = 2500
```

- **语言**可选 `"auto"`、`"zh-CN"` 或 `"en"`。托盘切换语言后，重新打开菜单生效。日志使用英文。
- **多台手机**可通过 `adb devices -l` 查看序列号，用 `device_serial` 固定目标。删除该行即可恢复自动选择。
- **工具版本**可用完整路径固定，例如 `adb_path = 'C:\Tools\platform-tools\adb.exe'` 和 `scrcpy_path = 'C:\Tools\scrcpy\scrcpy.exe'`。只填文件名时，AUT 使用进程的 PATH。Windows 版 v0.1.1 起，找不到 scrcpy 时还会重新读取系统和用户 PATH 中的绝对目录。
- **键盘输入**默认用 `"sdk"`。设置 `scrcpy_keyboard = "uhid"` 可模拟物理键盘，便于使用手机输入法。详见 [scrcpy 键盘模式](https://github.com/Genymobile/scrcpy/blob/master/doc/keyboard.md)。
- **连接检测**的轮询间隔为 200–10000 毫秒，确认拔线前的宽限期为 200–30000 毫秒。

## 投屏暗屏与网络共享

`dark_screen_while_mirroring = true` 会在投屏期间调暗手机物理屏幕。需要支持亮度控制的设备和 Android USB Tray VPN v0.1.2 或更新版，单独使用暗屏无需开启 VPN。停止投屏或拔线后，助手会尝试恢复亮度。暗屏不会主动锁屏。

将 `auto_share` 设为 `true` 后，用 `sharing_mode` 指定自动共享方向。

| 值 | 效果 |
| --- | --- |
| `"off"` | 关闭共享。 |
| `"computer_to_phone"` | 手机通过 USB VPN 使用电脑网络。默认在隧道失联时关闭手机 VPN，设 `close_vpn_on_disconnect = false` 可让 VPN 等待重连。 |
| `"phone_to_computer"` | 电脑通过手机的 USB 网络共享上网。AUT 请求启用 RNDIS，停止时尝试恢复原 USB 功能。Windows 决定默认路由。 |

手机使用电脑网络时默认使用 IPv4。如电脑有可用 IPv6 出口，可设置 `enable_ipv6 = true`。探测失败或客户端不兼容时自动回退到 IPv4。详见[双栈转发](development.md#双栈转发)。
