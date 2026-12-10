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
- 当前 Redmi 的 ADB 安装返回 `INSTALL_FAILED_USER_RESTRICTED`。尝试从手机的 Download 文件夹安装后，ADB 仍查询不到包名，客户端握手也未收到响应。VPN 授权、隧道联网、在线修改策略以及实际失联和快速重插仍需在手机成功安装后验收。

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

以上检查全部通过，共 15 项单元测试。
