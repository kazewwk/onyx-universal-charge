# Onyx Universal Charge (OUC)

面向 **Redmi Turbo 4 Pro / POCO F7（代号 onyx，骁龙 8s Gen 4 / SM8735）** 的第三方协议充电优化项目。

> **当前状态：v0.1.2 已在维护者手机上安装运行（开机自启已验证），功能验证全部通过，还没有任何充电实测。** 见 [05_verification.md](docs/05_verification.md)、[06_delivery.md](docs/06_delivery.md)。 所有提速数字都是按源码推算的**估算**。
> 需要 SukiSU（支持 KPM）。不刷任何分区，卸载 KPM 即还原。

## 它做什么

小米 MCA 充电框架给第三方充电器的 Buck 通路默认电流偏保守。OUC 用一个 KPM 热补丁，**只在原厂上限之内**把这几个默认值调高，并按温度自动降档：

| 充电器 | 原厂（输入 / 电池 mA） | OUC 满档 | 预期（估算，温控档位 0，电池 3.9 V） |
|---|---|---|---|
| 第三方 PD 固定档（9 V，无 PPS） | 1600 / 3000 | 2000 / 3600 | 约 13.0 W → 15.6 W |
| QC3 A 类（9 V） | 1600 / 3600 | 2000 / 3600（电池电流不动） | 约 14.4 W → 15.6 W |
| QC2（9 V） | 1200 / 2600 | 1600 / 3600 | 约 10.8 W → 14.4 W |
| 小米 MiPPS、公版 PPS、QC3 B 类 / QC3.5 | — | **不介入**，完全原厂 | — |

温度分档（实际电流还要和原厂温控取较小值）：

| 档 | 条件 |
|---|---|
| 满档 | 电池 15–38 ℃ 且接口 < 42 ℃ |
| 中档（PD 1800 / 3300，QC3 1800，QC2 1400 / 3300） | 电池 38–42 ℃ 或接口 42–50 ℃ |
| 回原厂 | 电池 ≥ 42 ℃、接口 ≥ 50 ℃、电池 < 15 ℃、电量 ≥ 80 % |

降档立即生效；温度回落后稳定 30 秒才升档。
WebUI 的「最高档位」可以选满档或中档（只能往下选），温度高时照样自动降。

**为什么没有 15 / 20 V 固定档**：原厂在这台手机上只用 5 V / 9 V 固定档，Buck 通路也是按这两档设计的，而且 9 V 时电池电流已经到 3.6 A 上限，加高压不会更快。要第三方高功率，请用支持 **PPS** 的 PD 充电器，手机原厂会自动走电荷泵、用高电压。

一句话原则：**去掉不合理的软件限制，不拆任何安全保护。** 原厂温控、JEITA、过压过流、截止电压电流、电量计全部不动。

## 安装与使用

1. 从 [Actions](../../actions) 最新一次成功构建下载 `ouc-v0.1.2.zip`，核对 `SHA256SUMS`。
2. 在 SukiSU 管理器里安装模块，重启。
3. 打开模块的 WebUI：
   - 打开「自动优化」即开始工作。插上充电器后看顶部徽标：「OUC 已介入 · 满档」或「原厂策略」，下面写明原因。
   - 「持久化」默认关闭：不勾选，重启后回到原厂。
   - 「恢复原厂」立即撤销提升并卸载 KPM。
4. 命令行（root）：`/data/adb/modules/ouc/bin/ouc-ctl.sh status | enable | disable | restore`。

已装 `onyxcharge` 等其他充电模块时，建议先停用，避免互相覆盖。

## 回滚

| 级别 | 方法 |
|---|---|
| L0 | WebUI「恢复原厂」，或停用 / 卸载模块 |
| L1 | `ksud kpm unload ouc` |
| L2 | SukiSU 安全模式：开机第一屏后连续按放音量下键 ≥ 3 次 |
| L3 / L4 | OUC 不写分区，用不到；备份与脚本见 [docs/01_backup_rollback.md](docs/01_backup_rollback.md) |

脚本：`scripts/rollback.sh` / `scripts/rollback.bat`。

## 安全红线（摘要）

完整版见 [docs/TASK_PROMPT.md](docs/TASK_PROMPT.md) 第二节。

- 不修改、不绕过、不关闭：电池温控、JEITA、OVP/OCP/UVP、短路保护、电量计/BMS、截止电压与截止电流、USB 口过温/进水检测、电池老化降额、原厂 thermal 服务。
- 不提高任何 SOC/温度下原厂允许的最大电池电流和截止电压。
- 不请求超过充电器宣告的电压/电流；无 5 A e-marker 线时电流 ≤ 3 A；不请求原厂驱动从未在本机使用过的电压档。
- 识别到小米认证适配器（MiPPS）时完全透传，OUC 不介入。
- OUC 自带一层更保守的保护，且只能调严不能调松；守护进程异常时自动回落原厂默认。

## 阶段

| 阶段 | 内容 | 状态 |
|---|---|---|
| 0 | 手机只读体检、充电栈地图、源码匹配 | 完成：[00_recon_report.md](docs/00_recon_report.md)、[00_dt_limits.md](docs/00_dt_limits.md) |
| 1 | 备份与分级回滚基线 | 完成：[01_backup_rollback.md](docs/01_backup_rollback.md) |
| 2 | 改动前基线实测 | 用户决定跳过充电实测：[02_baseline.md](docs/02_baseline.md) |
| 3 | 定位瓶颈、选择技术路线 | 完成，路线 B（KPM）：[03_diagnosis_and_plan.md](docs/03_diagnosis_and_plan.md) |
| 4 | 实现（KPM / 模块 / WebUI） | 代码与电脑端测试完成：[04_implementation.md](docs/04_implementation.md) |
| 5 | 改后验证 | 功能验证完成，没有充电实测：[05_verification.md](docs/05_verification.md) |
| 6 | 交付 | 完成：[06_delivery.md](docs/06_delivery.md) |

## 已知限制

- 没有改前 / 改后实测，收益是估算。
- PD 固定档沿用原厂 9 V；不支持 12 / 15 / 20 V 固定档（原厂从未在本机使用，且目标 9 V 时输入到 10 V 就会触发原厂电感保护）。选档只有「最高档位」满档 / 中档。
- MiPPS、公版 PPS、QC3 B 类 / QC3.5 走电荷泵，全部沿用原厂策略。
- 原厂温控档位 ≥ 1（亮屏、发热）时，温控那一票通常比 OUC 更低，OUC 不起作用。这是有意的。
- 温度、SOC、充电器类型任一不可读时，OUC 不介入。

## 目录

```
kpm/         KPM 源码（GPL-2.0）
module/      SukiSU 模块：守护进程、策略、WebUI
tests/       电脑端测试
scripts/     构建与分级回滚脚本
docs/        任务说明与各阶段报告
tools/       阶段 0–2 的只读采集与记录脚本（手机端只写 /data/local/tmp/ouc/）
recon/       源码核对记录；原始采集数据只保存在本地，不入库
WORKLOG.md   每条命令、目的、结果摘要
```

## 构建

CI（`.github/workflows/build.yml`）会依次运行 `tests/host_check.sh static`、`tests/host_check.sh`、解析器测试，再用固定提交的 KernelPatch SDK 编译 aarch64 `ouc.kpm` 并打包。本地：`scripts/build.sh <SDK 路径>`。

## 许可证与外部来源

GPL-2.0-only（见 [LICENSE](LICENSE)）；脚本标注 GPL-2.0-or-later。KPM SDK 来自 SukiSU-Nova/SukiSU_KernelPatch_patch（GPL-2.0，CI 编译时拉取，不入库）。字段偏移参考 crDroid sm8735 内核树的 MCA 源码（GPL-2.0），没有复制其代码。

## 免责声明

修改手机充电行为有风险。本项目坚持不拆安全保护，但你需要自行承担在自己设备上使用的一切后果。开发期的充电测试必须有人看守，手机放在不可燃台面、不带壳，不做无人值守的过夜测试。
