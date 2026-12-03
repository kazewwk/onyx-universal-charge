# WORKLOG — Onyx Universal Charge

格式：时间（PC 本地）｜命令｜目的｜结果摘要。只读阶段（0–2）手机侧只允许写 `/data/local/tmp/ouc/`。

## 2026-12-03 阶段 0 准备

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 01:08 | 安装 Google platform-tools 37.0.3 到 `%LOCALAPPDATA%\Android\platform-tools` | adb/fastboot | adb.exe 签名 Google LLC，有效 |
| 01:13 | `pnputil /add-driver android_winusb.inf /install`（Google USB Driver r13） | 让 adb 识别经 RDP USB 重定向的手机（VID_18D1&PID_4E11） | oem2.inf 安装成功，adb devices 显示设备状态 `device`（序列号不公开） |
| 01:20 | `adb shell getprop …`（无 root） | 开工前确认 | Android 17 / SDK 37；ro.mi.os.* 为空；verifiedbootstate=green、flash.locked=1（与「已解锁」矛盾，待核实）；内核 6.6.142-4k-gd0881fd79058；管理器包名 com.sukisu.nova |
| 01:22 | `codex exec -m gpt-6.2-sol -c model_reasoning_effort="max"` 冒烟测试 | 确认 Codex 协作可用 | 正常返回 |
| 01:25 | `adb shell su -c id` | 确认 root | uid=0 context=u:r:ksu:s0；toybox 有 timeout/find/zcat/modinfo；/data/adb 下有 完整性伪装类组件、onyxcharge-state 等 |
| 01:26 | `ksud -V`、`ksud --help` 及子命令 `--help` | 按「不要猜」规则确认只读子命令 | ksud 3.0.0 (uapi 6)；只读可用：module list、kpm num/list/version/info、feature list、boot-info *、debug version/info |

## 约定

- 用户说明：shell 已常驻 root；不用无线调试，走 USB 线；无 USB-C 测试仪；需要插充电器的测试本阶段跳过。
- 发往手机的每条命令由 Claude 审核后执行；Codex 只写代码，不直接操作手机。
