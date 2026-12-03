# 阶段 1：备份与回滚基线

## 结论先说

- 2026-12-03 已对当前系统做了**只读**分区备份：两个槽位的 6 个启动相关分区，加上当前槽位的 `vendor_dlkm`，一共 13 个镜像，约 482 MB。电脑端 `sha256sum -c` 13/13 通过。
- OUC 最终采用 **KPM 热补丁路线**（见 [03_diagnosis_and_plan.md](03_diagnosis_and_plan.md)），**不写任何分区**。所以这份备份只是保险，正常使用和回滚都只用到 L0–L2。
- 分级回滚脚本：[`scripts/rollback.sh`](../scripts/rollback.sh)（Git Bash / Linux / macOS）和 [`scripts/rollback.bat`](../scripts/rollback.bat)（Windows）。不加 `--execute` 时**只校验、只打印计划**，不碰手机。

## 1. 备份内容

备份方式：root 下用 `cat /dev/block/by-name/<分区>` 读成文件（[`tools/backup/phase1_backup.sh`](../tools/backup/phase1_backup.sh)），不往块设备写任何东西。分区名只能从脚本里的白名单选。

| 分区 | 槽位 | 字节数 | sha256 |
|---|---|---|---|
| boot | a | 100663296 | `59bb1917c9279c8542dbbd186b54e11864abc6c812878197154e1c45e9f33998` |
| boot | b | 100663296 | `8a428d60f2574bce022610468f14870326f74170362988aa2593bcc23c67167a` |
| init_boot | a | 8388608 | `11a07a040a9e33b7afde161864eac1ae7839cd9817e1370e319cebfbf4a81157` |
| init_boot | b | 8388608 | `d12f8432139767adba64945f9667241a87d6dbdf2ce71cda43539d1752c952d2` |
| vendor_boot | a | 100663296 | `aaf8b505739a4bfa48e7a2efabbef9fd986bb3ea300825f2d624974cec9c323e` |
| vendor_boot | b | 100663296 | `b001585995a4a9f549abe03b211e165720c193296acc9e2fd8b7c550196666a0` |
| dtbo | a | 25165824 | `ea139dff115e9c22332dfff4778b55f71f5f35aec9906956134331a7f9f91601` |
| dtbo | b | 25165824 | `6fa5a42c3ba8b27488aa249c4271293091bd1632688a9502ad933cc2907f5757` |
| vbmeta | a | 131072 | `d1c72e9beb3a257d1bf1069d141adc8cbbdf8b36bbb6ebe6c14f44c4d7f4e70a` |
| vbmeta | b | 131072 | `d3e7f63e7c510d8ca39580a638f83e76dc708a3b4cc3c58c7411753aa2d0fb6a` |
| vbmeta_system | a | 131072 | `1015624a20ce44c5e9f0875be6ab0583edb06faa50dfbb88f627b5fbc5309d51` |
| vbmeta_system | b | 131072 | `8ffa8361d51d219b3a162d02d98e59605e5d3b593b1522455bcacee84bb626ac` |
| vendor_dlkm（逻辑分区） | a | 34746368 | `6122fae18c4015197f54225c245559e6ff373ad8dda9b4adae43cfa157219bd5` |

- 当前槽位是 `_a`。`boot_a` 的 sha256 与阶段 0 单独提取核对内核时的结果一致。
- `vendor_dlkm` 是 super 里的逻辑分区，只有当前槽位有映射，所以只备份了 `_a`。刷它必须进 fastbootd（`fastboot reboot fastboot`）。
- 镜像**不进公开仓库**。电脑端在 `backup/p1_20261203T131111Z/`（含 `SHA256SUMS`、`partitions.txt`、`source.txt`），手机端另留一份在 `/data/local/tmp/ouc/backup/20261203T131111Z/`。

### 没有备份、也不会去碰的

- 按任务书红线禁止触碰：modem、persist、efs、modemst1/2、fsg、fsc、xbl、abl。
- system / vendor / product 等大逻辑分区：本项目不改它们；万一损坏，用完整系统包恢复（L4）。

## 2. 回滚分级

| 级别 | 什么时候用 | 怎么做 | 动不动分区 |
|---|---|---|---|
| **L0** | 不想用 OUC 了 / 充电表现异常 | WebUI 点「恢复原厂」；或 `rollback L0 --execute` 禁用并卸载 OUC 模块 | 否 |
| **L1** | KPM 还挂着、想立刻摘掉 | `rollback L1 --execute`，即 `ksud kpm unload ouc` | 否 |
| **L2** | 开机异常、进不了桌面 | KernelSU 安全模式：开机第一屏后连续快速按放音量下键 ≥3 次，所有模块被禁用。KPM 默认不随开机加载，重启本身就会摘掉它 | 否 |
| **L3** | 分区被改坏（本项目不会发生，只为万一） | `rollback L3 <备份目录> <a\|b> [分区…] --execute`，在 fastboot 里刷回上表镜像 | 是 |
| **L4** | 以上都不行 | 用完整系统包重刷 | 是 |

几点说明：

- **L0/L1 脚本**先用 `adb devices` 确认只有一台设备，再核对 `ro.product.device` 必须是 `onyx`；找不到 `ouc` 就什么也不做。
- **L3 脚本**的保护：
  - 分区白名单只有上表 7 种。物理分区和 `vendor_dlkm` 必须分两次刷。
  - 每个镜像都要过 `SHA256SUMS` 和 `partitions.txt` 的哈希、字节数校验。打印完整计划（分区名、槽位、文件路径、sha256、回滚方法）后，必须手动输入「确认」或「CONFIRM」。
  - 输入确认后还会把全部镜像再校验一遍，防止中途被替换。fastboot 里也要只有一台设备、`product=onyx`。
  - 刷 `vendor_dlkm` 前要求 `is-userspace=yes`（fastbootd）。
  - **不会**执行 `fastboot erase`、不会切槽位、不会自动重启、不会上锁。
- **L4**：当前系统是 crDroid 13.1（Android 17），不是小米官方系统。应从 crDroid 官方渠道下载**同版本**完整包，在 recovery 里刷入。准确的版本号与下载地址 **待维护者提供/确认**。小米官方线刷包会把系统换回官方 ROM、清掉 root，只作最后手段。

## 3. 验证情况

| 项目 | 结果 |
|---|---|
| 电脑端 `sha256sum -c SHA256SUMS` | 13/13 OK |
| `rollback.sh L3 … a boot` 空跑（真实备份） | 校验通过，打印计划，退出码 0 |
| `rollback.sh L3 … b vendor_dlkm` 空跑 | 正确报错：没有 `vendor_dlkm_b.img` |
| `rollback.bat L3 … a dtbo` 空跑（Windows cmd） | 校验通过（certutil 计算 sha256），退出码 0 |
| 带 `--execute` 的真实刷写 | **未执行**（也不需要） |
| `fastboot boot`（临时引导，不写分区）是否可用 | **未测试** |

## 4. 外部资料

- KernelSU 救砖 / 安全模式：<https://kernelsu.org/zh_CN/guide/rescue-from-bootloop.html>
- `ksud kpm unload` 的用法来自手机上 `ksud kpm --help` 的输出（ksud 3.0.0）。
