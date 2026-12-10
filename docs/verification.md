# Windows 首版验证记录

真机测试于 2026 年 12 月 10 日进行。电脑使用 Windows 10 Pro 22H2（19045），手机为 Redmi 2407FRK8EC（Android 15、API 35），桌面工具使用 Platform-Tools 36.0.0 和 scrcpy 5.0.1。手机已授权 USB 调试，测试前 USB 功能为充电加 ADB。

## USB 识别和投屏

- 项目的 `--scan` 将真机识别为 USB、ADB 在线。Windows ADB 未给这台手机提供总线地址，仍可通过明确的 USB transport 类型识别。
- 实际 Windows 托盘读取目标序列号并启动 scrcpy。scrcpy 打开了 2407FRK8EC 窗口，日志记录 Direct3D 11 解码及 1232×2720 的画面。关闭托盘后，本次启动的 scrcpy 进程退出。
- 发布版托盘用模拟 ADB 子进程验证了完整生命周期。未授权时保持等待，查询失败与 offline 保留同一投屏 PID，确认拔线后回收进程，重插后分配新会话和新 PID。另有单元测试覆盖应用发起的预期重枚举。物理拔插仍需真机操作。

## 手机给电脑供网

- 通过 Rust 会话模块发起 RNDIS，手机接受功能切换并重新枚举。ADB 约 3 秒恢复，Windows USB 网卡取得了 IPv4 地址和网关。
- 约 6 秒后，绑定 USB 网卡的 HTTP 联网探测成功。Windows 到同一探测地址的常规路由仍使用以太网，本次测试的路由度量为 USB 75、以太网 25。
- 启用和停止时，手机均在 ADB shell 命令返回前重枚举。停止后确认恢复充电加 ADB，Windows 的 USB 网卡和该默认路由消失，原以太网路由仍可用。
- 发布版托盘随后又跑通完整流程。它启用 RNDIS，把 ADB transport 6 → 7 识别为同一次会话，重新启动了 scrcpy 并通过绑定 USB 的 HTTP 联网探测。退出托盘后日志确认共享资源已回收，手机重新报告 `sys.usb.state=adb`。

## 电脑给手机供网

- 官方 gnirehtet Rust 2.5.1 relay 在 Windows 启动了监听，并完成本地握手测试。配合模拟 ADB 验证了保留策略下 relay 异常退出后沿用原 token 和映射重试，以及关闭策略下的映射清理和端口重绑。
- 定制 APK 用 Android Platform 35 和 Build-Tools 35.0.0 编译，调试签名通过 `apksigner verify`。
- 定制 APK 已在当前 Redmi 真机通过 ADB 安装，Android 客户端应答了桌面协议探测。VPN 授权、网络转发和实际断线的结果见下节。

### IPv4 USB 实拔实插复验

- 先使用 AUT 首版和官方 gnirehtet 2.5.1 Rust CLI。手机确认系统 VPN 后，浏览器通过 USB 隧道访问电脑上的 IPv4 HTTP 测试页。分别物理拔线验证关闭和保留 VPN 两种策略。手机状态符合选择，Windows 的 31416 监听均释放，重新插线后两种策略都恢复了 HTTP 请求。
- 保持同一个已授权 APK，替换为 gnirehtet-dualstack 的本地改版 CLI，继续以 IPv4 模式运行。首次 HTTP 转发和拔线清理通过。一次重插时，HyperOS 的 Greezer 拒绝了缓存进程的控制广播，导致原路径误发起安装。日志可见 `Greezer Denial`，失败发生在 APK 握手阶段。
- AUT 改用前台控制广播。已装 APK 暂无应答时，先打开不带会话参数的客户端入口并重试握手。只有查不到包时才尝试安装。
- 修复后再次实拔实插，旧会话释放桌面资源，新 USB transport 自动建立会话。手机 IPv4 HTTP 请求成功，APK 安装时间未变化。浏览器对公网 IPv4 地址的 HTTPS 探测也成功，Windows 在改版 relay 进程上观察到相应的 TCP 外连。验收后测试 VPN、专属 reverse 映射和监听均已回收。
- 测试用独立临时配置，避免重复启动已有的 scrcpy，本轮集中验证反向共享与会话清理。改版 relay 通过外置 CLI 执行，IPv6 与进程内嵌入另行验收。
- APK 源码已迁至 gnirehtet-dualstack。GitHub Actions 构建、验证并上传了调试签名的 APK，下载可校验。本机验收沿用此前已授权的 APK。 [APK 构建记录](https://github.com/ghostroller/gnirehtet-dualstack/actions/runs/48462041723)

### 内嵌 relay 的 IPv4 实拔实插

- AUT 通过 Cargo 固定公开 fork 的 Rust relay 提交。手机通过旧版已授权 APK 访问了电脑的 IPv4 HTTP 测试页和公网 IPv4 HTTPS 地址。Windows 的 31416 监听和上述公网连接均归属 AUT 进程。 [relay 提交](https://github.com/ghostroller/gnirehtet-dualstack/commit/bc45b18b4863e9802e9eb35ccc059a1c4dbffaa7)
- 关闭 VPN 策略下，用户拔线时看到 VPN 标志消失，Windows 的监听同时释放。重插后 ADB transport 13 切换为 14，同一 AUT 进程重新监听，手机浏览器发出的新 IPv4 HTTP 请求到达测试页。

### 双栈 APK、IPv6 转发和回退

- 保持原包名和测试签名，在同一台 Redmi 上通过 ADB 升级至 APK 版本 2。旧 VPN 授权沿用，能力握手返回 `usb-tray-v1|0|ipv6|0`。Actions 通过了 JVM 分帧测试并上传 APK。 [APK 构建记录](https://github.com/ghostroller/gnirehtet-dualstack/actions/runs/48467795206)
- 电脑没有公网 IPv6 默认路由。AUT 配置 `enable_ipv6 = true` 时记录了宿主 IPv6 TCP 探测失败，自动用 IPv4 建立共享。通过手机浏览器复验了 IPv4 HTTP，手机 VPN 没有添加 IPv6 地址。
- 在独立的双栈测试 relay 上，真机 APK 确认 `prepared_ipv6` 并完成 USB 隧道握手。手机 TUN 获得 `fd00::2/128` 及 IPv4、IPv6 默认路由。此会话的 IPv4 HTTP 通过，停止 relay 后手机关闭 VPN 并移除 TUN 地址。
- Windows Rust 测试覆盖 IPv6 TCP/UDP 转发。另一项测试通过真实 USB 的临时 ADB reverse 映射发送合成 IPv6 UDP 帧，Windows IPv6 回环返回了相同载荷，回复校验和通过。公网 IPv6 的后续验收见下节。

### 公网 IPv6 端到端验收

- Windows 原有以太网已启用 IPv6 路由器发现，当时只取得链路本地地址。通过 ADB 临时启用同一台 Redmi 的 RNDIS USB 共享，维持 `rndis,adb`，Windows USB 网卡取得可用的公网 IPv6 地址和 `::/0` 路由。Redmi 的 USB 共享上游显示为蜂窝接口 `ccmni3`。
- Windows 直连阿里云公共 DNS 的 IPv6 TCP 443 和 UDP 53 均成功，Cloudflare 和 Google 的 IPv6 TCP 443 探测均超时。AUT 将 `2400:3200::1` 加入探测列表，在该出口成功协商双栈。 [阿里云公共 DNS 地址](https://help.aliyun.com/zh/dns/free-service-disclaimer)
- TCP 测试在 Redmi 上通过已授权 VPN 向固定公网 IPv6 地址发起带主机名校验的 HTTPS 请求，收到 TLS 1.3 的 `HTTP/1.1 200 OK`。Windows 观察到同一 IPv6 目的地址的连接由 AUT 进程持有。 [HTTPS 测试端点](https://t.bt.cn/ipv6/)
- UDP 测试在 Redmi 上向 `[2400:3200::1]:53` 发送 DNS 查询并收到有效应答。Windows 在 RNDIS 出口捕获了匹配的请求和回复，DNS 事务 ID 与 Redmi 一致，Windows UDP 源端口归属同一 AUT 进程。
- 测试路径为 Redmi 应用 → VPN → USB → Windows AUT → RNDIS → Redmi 蜂窝网。结束后移除了测试 VPN、ADB reverse、临时探针和监听，手机恢复充电加 ADB。

### ADB 安装对照

- 官方 Windows Rust CLI 执行 `gnirehtet install <serial>` 返回 `Success`，手机已存在的官方 2.5.1 同版本完成覆盖，包更新时间刷新。上游安装命令为 `adb -s <serial> install -r <apk>`。 [gnirehtet v2.5.1 安装实现](https://github.com/Genymobile/gnirehtet/blob/v2.5.1/relay-rust/src/main.rs#L470-L500)
- 同一 CLI 用 `GNIREHTET_APK` 指向定制 APK，流式首次安装返回 `INSTALL_FAILED_USER_RESTRICTED`。改用 `adb install --no-streaming -r` 后收到同样的结果。
- 两次失败都伴随 HyperOS 安全中心的 `AdbInstallActivity` 因 `Unknown authority guard` 崩溃，安装验证随后超时。系统仍登记了提供该 authority 的小米组件 `com.miui.guardprovider`，机主用户的活动包状态为 `installed=false`。官方覆盖结果仅验证了已存在的官方 APK 更新路径。
- 为机主用户恢复手机内已有的 GuardProvider 后，项目使用的 `adb -t <transport> install -r <apk>` 正常显示 HyperOS 安装确认窗口。用户在手机上确认后，流式首次安装返回 `Success`。`pm path` 查到定制包，客户端对有序 HELLO 广播确认 `usb-tray-v1|0|protocol1|0`。

## 投屏暗屏与拔线恢复

- 此前电脑上的 `--turn-screen-off` 来自旧版 `easy-scrcpy-rs` 守护程序。当时 AUT 启动 scrcpy 只指定设备。新实现由 AUT 启动手机端助手，根据 USB 端口物理状态控制屏幕亮度。测试使用 Android 15 的 Redmi 和同调试签名升级的 0.1.1 APK。
- 原型先验证了单独恢复物理面板电源、再验证了系统睡眠后唤醒。前者在本机未实际亮屏，后者会给 Android 机会锁屏。最终实现只控制物理屏亮度，并在拔线时续期仍处于交互状态的显示空闲计时。
- AUT 集成测试沿用真实 Redmi、USB 连接和配套 APK。为保留用户已有的 scrcpy 进程，AUT 另用模拟投屏子进程验证启动和会话生命周期。AUT 确认手机进入暗屏。实际拔线后用户直接回到原界面，手机端从检测到拔线到报告亮度恢复用时约 118 毫秒，`mLastSleepTime` 未变化，锁屏状态为未显示。重插后 ADB transport 7 切换为 8，AUT 创建了新会话。
- 保持 USB 连接时，明确停止助手和桌面停止续租两种场景均恢复了亮度。测试结束后已回收临时的桌面与手机助手。

## Windows 托盘和启动

- Explorer 可见托盘图标。重复启动同一程序时只有原实例继续运行。模拟 Explorer 托盘重建消息后图标可查询，窗口关闭后图标和进程均已退出。
- 用当前用户注册表验证了登录项写入、查询和取消，测试后恢复原状态。实际注销后重新登录、自启时的设备授权、休眠和唤醒仍需验收。

## 自动检查

```powershell
cargo fmt --all -- --check
cargo build --offline --locked --release
cargo test --offline --locked
cargo clippy --offline --locked --all-targets -- -D warnings
```

首轮通过 15 项单元测试。完成 APK 迁移及 HyperOS 重连修复后，自动检查再次通过，共 16 项测试。 内嵌 relay 后通过 18 项测试，接入双栈 APK 协议后通过 21 项测试。 接入独立手机屏幕控制后通过 27 项桌面测试。

## 单仓库迁移验证

- 桌面端与 relay 分别组成 `crates/aut` 和 `crates/relay`，共同使用根目录的 `Cargo.lock`。桌面端通过工作区内的路径解析 relay。从根目录离线构建 Windows 发布版并执行 `--scan`，成功识别已连接的 Redmi。
- 从根目录运行 `cargo test --workspace --all-targets --locked --offline`，桌面端 27 项、relay 单元及集成测试 43 项通过。原 relay 的 1 项基准测试仍标记为忽略。格式检查和仅针对桌面 crate 的严格 Clippy 检查通过，迁入的 relay 保留原有 lint。
- `android` 目录包含同一个配套 APK 的 VPN、暗屏和拔线恢复实现。迁移的 Java 源码逐字节一致。本机执行 `android/build-apk.ps1 -Test`，报文测试、签名和 ZIP 对齐通过。包名为 `io.github.ghostroller.androidusbtray.vpn`，版本为 `0.1.1`，`versionCode` 为 3。本机产物使用此前真机测试的签名。
