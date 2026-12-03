# 阶段 4：实现说明（v0.1.0）

> 依据：[03_diagnosis_and_plan.md](03_diagnosis_and_plan.md)（路线 B，KPM 热补丁）。用户指示「按你的想法来」，并补充两条要求：**温度低时提到最高、温度升高自动降**；**QC3 也提高**。
>
> 本文所有功率都是**估算**。KPM 已在手机上做过功能验证（加载、签名、写入路径、卸载），**没有充电实测**。

## 1. 组成

| 路径 | 作用 |
|---|---|
| `kpm/ouc.c`、`kpm/ouc-control.h` | KPM：挂钩 MCA Buck 监控函数，在原厂上限内临时改 5 个默认值 |
| `module/bin/ouc-policy.sh` | 只读采样 + 决策（温度分档、MiPPS 防误判、塌陷冷却） |
| `module/bin/ouc-daemon.sh` | 每 2 s 采样一次，按决策续租或撤销 |
| `module/bin/ouc-common.sh` | 配置读写、`ksud kpm` 串行调用、状态 JSON |
| `module/bin/ouc-ctl.sh`、`ouc-lifecycle.sh` | 命令行与启停（WebUI 也调用它） |
| `module/webroot/` | WebUI |
| `module/service.sh` | 开机：只有「自动优化 + 持久化」都打开才启用 |
| `tests/host_check.sh`、`tests/parse_test.c` | 电脑端测试 |
| `.github/workflows/build.yml` | CI：测试 + 从源码编译 aarch64 KPM + 打包模块 |

## 2. 内核侧（KPM）

### 2.1 挂钩点

- 函数：`mca_strategy_buckchg` 模块的 `strategy_buckchg_monitor_workfunc`（`select_charg_para` 已内联进去）。
- 结构体：通过 `mca_strategy_buckchg:g_buckchg_info` 找到 `struct strategy_buckchg_info`。
- **进入函数前**：租约有效时，按掩码写入提升值。
- **函数返回后**：无条件写回原厂值。函数之外，内核里看到的永远是原厂值。

### 2.2 改动的字段

| 偏移 | 字段 | 原厂值 | KPM 硬上限 | 作用于 |
|---|---|---|---|---|
| 24 | `in_pd` | 1600 | 2000 | PD 固定档 Buck 输入 |
| 60 | `chg_pd` | 3000 | 3600 | PD 固定档 Buck 电池电流 |
| 32 | `in_hvdcp` | 1200 | 1600 | QC2 输入 |
| 68 | `chg_hvdcp` | 2600 | 3600 | QC2 电池电流 |
| 36 | `in_hvdcp3` | 1600 | 2000 | QC3 输入（电池电流 `chg_hvdcp3` 原厂就是 3600，不动） |

- 3600 mA 是原厂 Buck 通路对 QC3 / QC3.5 用过的电池电流，2000 mA 是原厂在同一 Buck 输入投票器上投过的最高值（PPS FFC 加速）。依据见 03 第 2 节。
- **注意**：原厂代码里 PD、PPS、`PD_VERIFY` 共用 `in_pd` / `chg_pd`，`HVDCP_3_B` 也读 `in_hvdcp3`。所以「只对哪种充电器提升」由用户态决定（第 3 节）。KPM 只保证：不在租约内就写原厂值，在租约内也不超过上表上限。
- 温控、JEITA、FFC、电感保护等都是 MCA 投票器里的独立票，MCA 取最小值。OUC 只改「按充电器类型」那一票，所以原厂温控照常把电流往下压。

### 2.3 先核对、再动手

- 偏移 12–100 共 23 个整数，必须和手机设备树的值逐一相等，才允许挂钩（加载时检查）。
- 每次进入监控函数再检查一次。写回时跳过上表 5 个字段（它们此刻可能是提升值），其余 18 个必须仍然相等。
- 任何一次不相等：不写入、计一次 `skips`，原厂值不受影响。

### 2.4 控制命令

经 `ksud kpm control ouc "<命令>"` 发送。ksud 只打印整数返回值，所以状态也编码在返回值里。

| 命令 | 返回值 |
|---|---|
| `lease <ttl_ms> <mask> <pd_in> <pd_chg> <qc2_in> <qc2_chg> <qc3_in>` | 0 = 成功，负数 = 拒绝 |
| `off` | 0：立即撤销租约 |
| `status` | 状态字（见下表） |
| `skips` | 签名不符被跳过的次数 |

- 解析很严格：只接受十进制、单个空格、不允许多余字符；掩码只能是 1（PD）、2（QC2）、4（QC3）的组合。
- 钳位在内核里做：`ttl` 限在 1000–10000 ms，电流下限 500 mA、上限见 2.2 节。请求更高的值会被压回上限，不会照办。

状态字：

| 位 | 含义 |
|---|---|
| 0 | 签名匹配 |
| 1 | 已挂钩且未在卸载中 |
| 2 | 租约有效 |
| 3 / 4 / 5 | 当前租约包含 PD / QC2 / QC3 |
| 8–30 | 实际写入提升值的次数（取低 23 位） |

### 2.5 并发与卸载

- 租约和限值用一把屏蔽 IRQ 的私有自旋锁保护（参照 SDK 的 `kp_spinlock.c` 回退实现）。
- SukiSU 的 `ctl0` 参数缓冲区每个 KPM 只有一份，所以用户态所有 `ksud kpm control` 都用 `flock $OUC_DIR/kpm.lock` 串行。
- 卸载顺序：置「卸载中」→ 等正在执行的监控函数退出 → `hook_unwrap_remove` + `synchronize_rcu_tasks` → `hook_unwrap` → 签名仍匹配时再写一次原厂值。

## 3. 用户态策略

### 3.1 采样（全部只读）

`/sys/class/power_supply/{usb,battery}`、`/sys/class/qcom-battery/{real_type,pd_verifed}`、MCA 的 `mca_strategy_pd_auth/{verify_process,verified,adapter_svid}`、`mca_charge_interface/{input_suspend,iin_limit,ichg_limit}`、`mca_charger_thermal/wired_ctrl_limit`，以及 `conn_therm` / `conn_therm2` 两个接口温度（取较高的；有第二个就要求两个都可读，同名重复视为不可读）。

### 3.2 什么时候介入

依次检查，任何一条不满足就回原厂（撤销租约）：

1. WebUI「自动优化」已打开，有线已连接。
2. 本次插入没有触发 VBUS 塌陷冷却（3.5 节）。
3. 类型不是 `PD_PPS`，且本次插入从未出现过小米充电器信号（3.4 节）。
4. 类型是 `PD`、`HVDCP`（QC2）或 `HVDCP_3`（QC3 A 类）之一，且该协议的开关打开。
5. 电池温度、接口温度、SOC、健康状态、输入暂停、VBUS 都可读；SOC < 80 %，健康状态为 Good，输入未暂停。
6. 温度分档结果不是「原厂」（3.3 节）。
7. 类型已连续稳定：PD 30 秒，QC2 / QC3 20 秒。

### 3.3 温度分档

| 档 | 条件 | PD 输入 / 电池 | QC3 输入 | QC2 输入 / 电池 |
|---|---|---|---|---|
| 满档 | 电池 15–38 ℃ 且接口 < 42 ℃ | 2000 / 3600 | 2000 | 1600 / 3600 |
| 中档 | 电池 38–42 ℃ 或接口 42–50 ℃ | 1800 / 3300 | 1800 | 1400 / 3300 |
| 原厂 | 电池 ≥ 42 ℃、接口 ≥ 50 ℃、电池 < 15 ℃ | 1600 / 3000 | 1600 | 1200 / 2600 |

- 降档立即生效。升档要温度回落到回差值以下（电池 36.5 / 40.5 / 17 ℃，接口 40 / 48 ℃）并保持 30 秒。
- 15 ℃ 下限取自设备树 `ffc_temp_low`。
- 实际电流 = min(OUC 这一票, 原厂温控, JEITA, 充电器能力, …)。原厂温控档位 ≥ 1 时，它那一票通常更低，OUC 的提升自然不起作用。
- WebUI 的「输入电流上限」再往下压所有档的输入电流（500–2000 mA）。
- 「最高档位」（v0.1.1）：用户可选满档或中档，实际档位 = min(温度分档, 用户选择)。配置键 `tier_max=2|1`，命令 `ouc-ctl.sh set tier 2|1`。

### 3.4 MiPPS 防误判

小米充电器在认证完成前，`real_type` 会短暂显示为 `PD`（`adsp_pd_protocol_get_pd_type` 在 `pd_verifed` 置位前返回 PD）。OUC 用三道门避开这个窗口：

1. `PD_PPS` 一律不介入（MiPPS 和公版 PPS 都是这个值）。
2. 本次插入只要出现过 `verify_process`、`verified`、`pd_verifed` 任一大于 0，或 `adapter_svid` 为小米的 `2717`，就锁定「小米充电器」，直到拔线。
3. `PD` 必须连续稳定 30 秒才介入。

### 3.5 VBUS 塌陷冷却

租约有效期间，VBUS 低于 7.6 V 记一次（原厂「不合规 QC」检测用 7.2 V，OUC 更早收手）。60 秒内达到 4 次，本次插入不再提升，拔线后才清除。冷却状态写在 `$OUC_DIR/cooldown`，守护进程重启也不会丢。

### 3.6 租约

- 守护进程每 2 s 采样一次。参数变化时立即续租，否则每 4 s 续一次，每次租约 8 s。
- 状态从「介入」变成「不介入」时立即发送 `off`。
- 守护进程退出时发送 `off`；如果被杀或崩溃，租约最多 8 s 后过期，下一个 MCA 监控周期写回原厂值（红线第 6 条）。

## 4. 开机与启停

- 安装后默认**不启用**：`mode=off`、`persist=0`。
- `service.sh` 只在 `persist=1` 且 `mode=auto` 时加载 KPM、启动守护进程。手动打开但不勾「持久化」，重启后就回原厂。
- KPM 文件放在模块目录（`ouc.kpm`），不放 `/data/adb/kpm`，避免 SukiSU 开机自动加载。
- 停用顺序：`off` → 停守护进程 → `ksud kpm unload ouc`。
- `customize.sh` 安装时检查：机型是 onyx、kallsyms 里有两个目标符号、ksud 支持 kpm；发现已装的 `onyxcharge` 模块会提示可能冲突。

## 5. WebUI

- 顶部徽标：「OUC 已介入 · 满档 / 中档」或「原厂策略」，下面一行写明原因（中文）。
- 「内核补丁」一行显示 KPM 是否加载、签名、挂钩、租约和写入次数。
- 实时读数：VBUS、IBUS、输入功率（估算）、充电器类型、电池电压电流、SOC、电池和接口温度、有线温控档位，以及 `iin_limit` / `ichg_limit` 当前由谁投票。
- 开关：自动优化、PD 固定档、QC3、QC2、输入电流上限（只能往下调）、持久化；按钮：恢复原厂、导出日志。
- 「温度怎么控制」折叠面板列出 3.3 节的分档。

## 6. 测试

| 测试 | 内容 | 结果 |
|---|---|---|
| `tests/host_check.sh static` | shell 语法（sh / dash）、禁止的命令和路径 | 通过 |
| `tests/host_check.sh` | 45 个策略场景（分档、回差、升档延时、小米锁定、PPS、塌陷冷却、SOC、协议开关、电流上限、拔线复位等）+ 配置读写、状态 JSON、KPM 状态字解码、停用顺序 | 45/45 通过 |
| `tests/parse_test.c` | 命令解析与内核侧钳位（`-Wall -Wextra -Werror`） | 通过 |
| CI 编译 | KernelPatch SDK（固定提交）编译 aarch64 `ouc.kpm` | 通过，零警告 |
| 手机上（接电脑口） | 加载、签名、用原厂原值走一遍租约写入、租约到期、卸载 | 通过（见 WORKLOG 阶段 5）；**没有插充电器的实测** |

## 7. 已知限制

- **没有实测**：所有收益都是按源码推算的估算。
- PD 固定档沿用原厂 9 V 选档。12 / 15 / 20 V 固定档、手动选档不在 v0.1.0 范围内。
- MiPPS、公版 PPS、QC3 B 类 / QC3.5 走电荷泵，全部沿用原厂策略。
- `HVDCP_3_B` 与 `HVDCP_3` 共用 `in_hvdcp3`：类型从 A 类变成 B 类时，最多有一个租约周期仍用 2000 mA。B 类充电器能力高于这个值。
- 已装的第三方模块 `onyxcharge` 可能也在改充电参数，同时启用时结果不确定，建议二选一。

## 8. 外部来源与许可证

| 来源 | 用途 | 许可证 |
|---|---|---|
| SukiSU-Nova/SukiSU_KernelPatch_patch `1c5b608` | KPM SDK 头文件，CI 编译时拉取，不入库 | GPL-2.0 |
| crDroid sm8735 内核树 `17.0` `d0881fd79058`（`drivers/power/supply/mca/`） | 只作参考：确认字段偏移和调用关系，没有复制代码 | GPL-2.0 |

OUC 自身：KPM 为 GPL-2.0，脚本和 WebUI 为 GPL-2.0-or-later。
