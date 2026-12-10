# Android USB Tray 需求

本文定义桌面托盘应用 Android USB Tray 的产品行为和验收条件。桌面端使用 Rust，项目目录名为 `android-usb-tray`。`easy-scrcpy-rs` 仅作为设备检测、投屏和进程管理的参考，后续实现归入新项目。

## 目标与范围

用户把已授权的 Android 手机插到电脑后，应用可以自动拉起 scrcpy，并按用户保存的选项启用一种 USB 网络共享。拔线后，应用结束该次会话并回收电脑端的网络资源。手机端的清理由共享方向和已下发的 VPN 断线策略决定。用户可在托盘查看设备、投屏和网络状态，并在连线期间切换或停止共享。

| 功能 | 方向与数据通道 |
| --- | --- |
| 投屏 | 通过 ADB 启动和管理 scrcpy。 |
| 使用电脑网络 | 电脑 → 手机。gnirehtet 通过 Android VPN 和 ADB reverse 转发。 |
| 使用手机网络 | 手机 → 电脑。请求启用 Android 系统 USB 共享，电脑从系统 USB 网卡接入。 |

本项目负责托盘交互、设备识别、进程管理、模式切换和断线清理。投屏沿用 scrcpy，反向共享沿用 gnirehtet 的转发实现，正向共享沿用 Android 和桌面系统的 USB 网络栈。自研转发协议、驱动及无线共享属于后续评估范围。 [scrcpy 连接方式](https://github.com/Genymobile/scrcpy/blob/master/doc/connection.md) · [gnirehtet 原理](https://github.com/Genymobile/gnirehtet/blob/v2.5.1/DEVELOP.md#overview) · [Android 系统共享](https://support.google.com/android/answer/9059108)

## 会话约定

- 设备连接以本次 USB 接入为单位。同一设备拔插后重新确认连接，旧会话的清理结果只归属旧会话。
- 共享状态以实际网络资源为准。反向共享需观察到 VPN 加入及隧道建立。正向共享需观察到系统网卡及可用链路。
- 用户设置记录设备选择和下次自动动作。当前连接、进程和临时网卡状态在运行时重新检测。

## 已确定的功能需求

### 启动、设备识别和投屏

- 支持手动启动和托盘常驻。用户可注册或取消随系统登录启动，同一用户会话重复启动时复用现有实例。
- 通过同一套 ADB 连接检测设备、启动 scrcpy 和控制手机的 USB 功能。按设备标识绑定会话，只有进入 ADB 在线且已授权状态的 USB 设备才触发自动操作。
- 用户可以分别配置自动投屏、自动共享及共享方向。设备可用后，按设置启动投屏与共享。投屏失败和网络失败各自显示状态并独立恢复。
- 物理断线后结束该设备的投屏会话。重新插入后，按当前设置建立新会话。ADB 查询失败、临时离线和确认拔线应有各自的处理。
- 插入多台手机时，应用应明确显示将操作的目标。设备选择和同一设备的快速重连处理见首版建议。 [ADB 用户指南](https://developer.android.com/tools/adb) · [scrcpy 连接与设备选择](https://github.com/Genymobile/scrcpy/blob/master/doc/connection.md#selection)

### 两种网络模式

- 用户可选择关闭共享、使用电脑网络或使用手机网络。同一设备一次只运行一个由本应用管理的共享方向，投屏可以同时运行。
- 从一种方向切换到另一种时，先完成上一会话的清理，再启动新方向。切换期间显示进度。失败时回到可识别状态，让用户知道旧会话和新会话分别是否仍在运行。
- 用户主动停止共享后，本次插线会话保持停止。重新插线按保存设置执行，用户也可手动再次启动。
- 自动启动和模式切换遵循 Android 的 USB 调试授权、VPN 同意、系统限制与运营商共享权限。权限等待应显示具体操作。 [Android USB 调试](https://developer.android.com/tools/adb#Enabling) · [Android 共享使用说明](https://support.google.com/android/answer/9059108)

### 使用电脑网络

- 电脑启动本会话的 gnirehtet relay，确认监听就绪后建立该设备的 ADB reverse 映射并启动 Android 客户端。首次运行时，手机需要接受系统 VPN 授权。
- 托盘可配置「隧道断开时关闭 VPN」。电脑须在 USB 在线时将策略传给定制 APK。开启时，APK 在已建立的隧道失联后主动关闭 VPN 服务和 TUN，Android 可回到可用的网络。关闭时，APK 保留 VPN 等待重连。两种模式下，电脑都回收本会话的 relay 和监听，重新插线时按保存的设置重建隧道。
- 首版以已建立的隧道失联为触发条件，正常拔线、ADB 断开和 relay 退出都可能触发。首次连接超时单独处理，快速重插时旧会话的断线回调不得关闭新 VPN。
- 设备在线时，主动停止共享要通知 Android 停止本项目的 VPN，再清理本会话的 reverse 映射和 relay。设备已拔线时，桌面回收本地资源，手机按此前接收的策略处理。只清理应用拥有的资源，共用的 ADB 服务继续运行。端口冲突时报告占用情况。
- 建议在线修改策略时立即下发并等待 APK 确认。离线修改保存为下次连接时的设置。通过独立的更新指令控制已运行的 VPN，因为上游会忽略重复的 START。首版沿用上游 Rust relay 的转发逻辑，改动集中在 APK 的 VPN 生命周期和桌面会话管理。 [gnirehtet 断线选项 PR](https://github.com/Genymobile/gnirehtet/pull/399/files) · [gnirehtet 启动逻辑](https://github.com/Genymobile/gnirehtet/blob/v2.5.1/app/src/main/java/com/genymobile/gnirehtet/GnirehtetService.java#L81-L98) · [Android VPN 生命周期](https://developer.android.com/develop/connectivity/vpn)

### 使用手机网络

- 电脑版通过已授权的 USB ADB 请求 Android 启用系统 USB 共享。流量由 Android 系统共享和电脑的 USB 网卡转发。手机端仅需系统自带的 USB 网络共享功能和已授权的 ADB。
- 手机切换 USB 功能时，电脑端允许 ADB 短暂下线和同一设备重新枚举。切换期间暂缓被这次操作触发的自动动作，重新在线后恢复投屏。
- 区分手机已接受请求、电脑网卡已就绪、通过该网卡探测联网成功、系统选用该网卡作为业务路由四种状态。
- 在线主动停止时，仅结束本应用开启的共享并尝试恢复先前 USB 功能。物理拔线后，Android 与电脑系统结束 USB 网络链路，应用清理本地会话状态。
- 遇到权限限制、驱动缺失或系统未提供网卡时，说明失败阶段。若该组合支持在系统设置手动启用，可在托盘提示用户操作。 [AOSP USB 功能命令](https://android.googlesource.com/platform/tools/test/connectivity/+/refs/heads/main/acts_tests/tests/google/usb/UsbTetheringFunctionsTest.py) · [AOSP USB 重枚举](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/services/usb/java/com/android/server/usb/UsbDeviceManager.java#2129) · [AOSP 断线停止共享](https://android.googlesource.com/platform/packages/modules/Connectivity/+/75cd08977dce9f5a9bb24846743860e1ed8f0b01/Tethering/src/com/android/networkstack/tethering/Tethering.java)

### 托盘与诊断

- 托盘提供设备状态、重新连接或停止投屏、共享方向、停止共享、VPN 断线策略、自动投屏、自动共享、登录自启和退出入口。状态区分等待设备、等待授权、正在切换、已连接、正在重试和失败。
- 托盘可显示最近的操作结果并提供打开日志的入口。日志记录设备选择、进程退出、网络模式切换、回收结果和失败阶段。
- 退出程序时结束由应用启动的投屏和共享会话。窗口关闭后的行为由托盘设置决定。

### 可恢复的异常

| 失败阶段 | 托盘反馈 |
| --- | --- |
| ADB 不可用或设备未授权 | 显示 ADB 路径错误、设备离线或等待手机授权。 |
| 反向共享客户端或 relay 无法启动 | 显示 APK 安装或签名冲突、等待 VPN 授权、端口已占用或 relay 异常退出。 |
| 系统 USB 共享未就绪 | 显示 USB 功能未切换、网卡缺失、地址或网关未就绪、USB 链路联网失败，或系统仍使用其他网卡。 |
| 清理未完成 | 记录待回收资源和当前设备状态，允许在线时重试或提示通过系统界面停止。 |

## 平台范围

| 平台 | 建议交付范围和前提 |
| --- | --- |
| Windows | 首版开发及真机验收平台。根据手机暴露的 USB 功能使用系统 RNDIS 或 CDC‑NCM 驱动。微软列出 Windows 10、11 的 RNDIS 与 Windows 11 的 USB NCM 类驱动。 |
| Linux | 保留桌面入口，按发行版实际提供的 RNDIS/NCM 内核模块、ADB USB 权限、网络管理和托盘支持验证。 |
| macOS | 保留托盘、ADB 投屏和反向共享的适配目标。系统 USB 共享按手机和 macOS 组合单独验证，Google 的通用 Android 帮助将 Mac 列为 USB 共享不支持。 |

各平台各自验收可用功能。托盘是否可运行和手机网络能否通过系统 USB 网卡接入是两个独立的能力。 [Windows USB 类驱动](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/supported-usb-classes) · [Linux USB 网络驱动](https://github.com/torvalds/linux/blob/master/drivers/net/usb/Kconfig) · [Google 平台说明](https://support.google.com/android/answer/9059108)

## 首版实施建议

- 先完成 Windows 上一台已授权手机的完整流程。优先绑定用户明确选定的设备，遇到多台且目标不明确时提示选择。
- 复用现有项目的 ADB 路径配置、投屏子进程管理与退避思路。在新项目中维护同一个设备状态，将投屏、网络状态与托盘展示分别处理。
- 桌面端用一个常驻托盘进程统一管理设备，按需启动 scrcpy 子进程和内嵌的 gnirehtet Rust relay 线程。桌面端与 relay 同在一个 Cargo workspace。一个配套 APK 负责手机端的 VPN 断线策略和暗屏恢复，默认关闭失联的 VPN。APK 源码及打包工作流同在 AUT 仓库。
- Android 系统共享先在支持组合验证 USB 功能切换。开始前读取并保存该连接原功能，保留既有 USB 调试设置。默认沿用电脑系统的网络优先级，托盘区分“USB 可用”和“电脑经 USB 网卡上网”。
- 托盘核心和各平台的托盘、网卡状态检测及登录启动适配独立。Rust 托盘库、部署方式以及 Linux 桌面环境范围待验证后确定。

## 实施顺序建议

1. 在 Windows 真机上确认 ADB、scrcpy、两种方向的数据通路及切换时设备重枚举的表现。
2. 完成会话管理、反向共享的手机端断线策略和 Windows 进程回收。
3. 接入托盘配置、自动启动和异常反馈，完成拔插、休眠、路由与进程退出的验收。
4. 按系统逐项扩充已验证组合，分别记录投屏、反向共享和系统 USB 共享的可用性。

## 验收场景

| 场景 | 通过条件 |
| --- | --- |
| 首次连接与授权 | 未授权设备提示确认 USB 调试。授予权限后按设置启动。首次反向共享正确提示 VPN 同意。 |
| 自动投屏 | 指定设备在线后自动出现投屏。断线后旧子进程退出，再插入可启动新会话。 |
| 使用电脑网络 | 禁用手机的其他上网通道后，目标应用仍能经 USB 访问测试服务，投屏同时可用。 |
| 反向共享拔线 | 分别验证关闭 VPN 和保留 VPN 两项策略。两种情况下电脑 relay 监听都消失，原端口可重新绑定。再插入可按既有授权恢复。 |
| 运行中修改断线策略 | 手机在线时确认已应用新策略。离线修改后，在下次连接时按新策略启动。 |
| Relay 异常退出 | 手机按已确认的断线策略关闭 VPN 或等待恢复，托盘显示失败或重试，投屏可独立运行。 |
| 使用手机网络 | 电脑 USB 网卡取得地址和网关，绑定该接口的请求成功，并能区分电脑实际采用的默认网卡。 |
| USB 模式重枚举 | 开关系统共享后能够识别同一设备重新上线，投屏恢复，且自动化在一次切换中只触发一次。 |
| 正向共享拔线 | 手机停止该 USB 数据共享，电脑 USB 链路失效，无残留的应用会话，原有可用网络按系统路由继续服务。 |
| 双向切换和手动停止 | 前一方向清理后再启动另一方向。手动停止后，在同一次插线中保持停止，除非用户主动启动。 |
| 失败及恢复 | 覆盖 ADB 查询失败、端口冲突、权限拒绝、驱动缺失、快速拔插、锁屏、休眠恢复和自动启动后等待设备。 |
| 登录自启与单实例 | 注册后重新登录能启动托盘，重复启动只保留一个实例。取消后，下次登录不会自动启动。 |
| 退出应用 | 应用管理的投屏进程、relay 监听和当前可控的网络会话被清理，其他程序的 ADB 服务和设备可继续使用。 |

验收记录至少标明电脑系统、Android 版本和机型、ADB 与 scrcpy 版本、USB 模式和网络方向。USB 网卡、系统路由、VPN 和拔插行为须以真机验证为准。

## 待确认

- 默认是否随登录启动，安装后是否默认启用自动投屏和网络共享，以及默认方向。
- 首版实际支持的 Windows 版本、Android 版本和 OEM 机型，Linux/macOS 的首批范围。
- 是否支持多设备同时投屏、分配网络模式和保存每台设备的独立配置。
- VPN 断线策略的默认值、运行中的修改是否必须即时生效，以及是否需要限定为物理拔线。失联等待、重试上限和回收耗时以目标机型的实测结果确定。
- 是否增加“优先使用手机网络”设置，以及调整后如何恢复路由优先级。是否需要区分移动数据和手机当前的其他可共享上游。
- 定制 gnirehtet APK 的包名、签名、发布和旧 APK 迁移方式，桌面工具的随包分发方式。
