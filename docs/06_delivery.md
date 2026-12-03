# 阶段 6：交付

## 1. 交付物

| 文件 | sha256 | 来源 |
|---|---|---|
| `ouc-v0.1.2.zip`（SukiSU 模块） | `2b3731aec1e2d44c3f2f82247b914984afebfa7bf8bfce07551ce7e321a359c0` | [CI run 47133479227](https://github.com/kazewwk/onyx-universal-charge/actions/runs/47133479227) |
| `ouc.kpm`（已打包在模块里） | `1e90ffd0e3dd75f592aabbe6338887502d2d69d689cbcecf62b0af23c0510e45` | 同上；与第一次上机验证的二进制相同 |

全部由 CI 从源码构建（KernelPatch SDK 固定提交 `1c5b608`），没有本地二进制。

## 2. 维护者手机当前状态（2026-12-03）

- 已安装 OUC v0.1.2：自动优化开、持久化开、最高档位满档、PD / QC3 / QC2 全开、未设电流上限。
- 开机自动加载 KPM 并启动守护进程，已重启验证。
- 第三方模块 `onyxcharge` 已按用户要求删除；删除前的备份在手机上：`/data/local/tmp/ouc/backup/onyxcharge_20261203T225730.tar`（模块目录、待生效更新、状态目录）。
- **没有写任何分区**。阶段 1 的分区备份仍在电脑和手机上，没有用到。

## 3. 能做到 / 做不到

| 充电器 | OUC v0.1.2 |
|---|---|
| 第三方 PD 固定档（无 PPS，9 V） | 按温度分档提高 Buck 默认电流：满档输入 2000 / 电池 3600 mA |
| QC3 A 类 | 输入 1600 → 2000 mA（电池电流原厂已是 3600） |
| QC2 | 输入 / 电池 1200 / 2600 → 1600 / 3600 mA |
| 小米 MiPPS、公版 PPS、QC3 B 类 / QC3.5 | 完全原厂（电荷泵） |

**做不到，也不会做**：
- 12 / 15 / 20 V 固定档。原厂在本机 Buck 通路只请求 5 V / 9 V；目标 9 V 时输入到 10 V 就会触发原厂电感保护，把输入压到 1000 mA（`mca_strategy_buckchg.c:2015-2017`）。红线第 1、3 条都不允许绕过；而且 9 V 时电池电流已到 3.6 A 上限，提电压也不会更快。
- 第三方要更高功率，只能用支持 PPS 的充电器，由原厂电荷泵策略接管。

## 4. 使用

- WebUI：SukiSU 管理器 → 模块 → OUC → 打开。顶部徽标显示「OUC 已介入 · 满档 / 中档」或「原厂策略」，下面一行写原因。
- 命令行（root）：`/data/adb/modules/ouc/bin/ouc-ctl.sh status | enable | disable | restore | set pd|qc2|qc3 0|1 | set tier 2|1 | cap 500–2000|none | persist 0|1 | log`

## 5. 回滚

| 级别 | 操作 | 效果 |
|---|---|---|
| L0 | WebUI「恢复原厂」或 `ouc-ctl.sh restore` | 撤销租约、停守护进程、卸载 KPM，配置回到默认（关闭、不持久化） |
| L0 | 管理器里停用或卸载 OUC 模块，重启 | 彻底不加载 |
| L1 | `ksud kpm unload ouc` | 只卸载内核补丁；守护进程续租会失败，状态显示 KPM 未加载 |
| L2 | SukiSU 安全模式：开机第一屏后连续按放音量下键 ≥ 3 次 | 所有模块不加载 |
| L3 / L4 | 分区回刷 / 完整系统包 | OUC 不写分区，用不到；步骤见 [01_backup_rollback.md](01_backup_rollback.md) |

脚本：`scripts/rollback.sh` / `scripts/rollback.bat`。

恢复 onyxcharge（如果以后想要）：在管理器里重新安装它的原安装包；或者从上面的 tar 备份手动还原到 `/data/adb/modules/`，然后重启。

## 6. 已知限制与后续

- 没有充电实测，提速是估算，见 [05_verification.md](05_verification.md) 第 3、4 节。
- 下一步最有价值的事：插第三方 PD 固定档或 QC3 充电宝，有人看守，用 `tools/chglog.sh` 记录 20 分钟，对比 OUC 开 / 关的输入功率和温度。
- 原厂温控档位 ≥ 1（亮屏、发热）时 OUC 不起作用，这是有意的。
