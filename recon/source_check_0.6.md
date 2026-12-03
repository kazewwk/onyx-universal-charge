# 0.6 源码匹配性 — 原始核对记录（2026-12-03，PC 本地 01:30 左右）

方法：`git ls-remote` + `git clone --depth 1 --filter=blob:none --no-checkout -b onyx-v-oss`，只读元数据，按需取单个文件。

## MiCode/Xiaomi_Kernel_OpenSource `onyx-v-oss`

| 项 | 值 | 证据 |
|---|---|---|
| 分支 HEAD | `58e48d87fdc02f1e2978547f75ea524962217cc5` | `git ls-remote` |
| 提交 | 2025-06-27 +0800 "Kernel: Xiaomi kernel changes for REDMI Turbo 4 Pro Android V" | `git log -1` |
| 内核版本 | 6.6.56 | `Makefile`: VERSION=6 PATCHLEVEL=6 SUBLEVEL=56 |
| ACK 基线 | `android15-6.6-2024-11_r7`（ACK SHA 38447e01…） | `android/ACK_SHA` |
| 平台配置 | `build.config.msm.onyx` 继承 `build.config.msm.sun`；`onyx.bzl`、`modules.list.msm.onyx`（仅 `mi_ubt.ko`） | 文件内容 |
| 文件数 | 78168 | `git ls-tree -r` |

## 充电相关代码是否齐全

存在（高通通用代码）：
- `drivers/power/supply/qti_battery_charger.c`（2702 行）—— ADSP battery_chg 的内核侧 glink 客户端。属性枚举只有高通原版的 BATT_* / USB_* / WLS_*，**没有任何 Xiaomi 私有属性（无 xm_*、无 MiPPS/认证、无 QC3 调压接口）**。温控通过 `thermal_levels`（DT 里的 fcc 表）→ `BATT_CHG_CTRL_LIM` 写给 ADSP。
- `drivers/usb/typec/ucsi/ucsi_glink.c`、`drivers/soc/qcom/pmic_glink*.c`、`charger-ulog-glink.c`、`qti_battery_debug.c`。
- `drivers/power/supply/qcom/` 下为老平台 smb5/smblite/qbg 驱动（SM8735 走 ADSP 架构，预计不使用，待阶段 0 用 /proc/modules 核实）。

缺失：
- 小米私有充电栈（电荷泵 IC 驱动、xm_battery / mi_charger 类、PD 认证/MiPPS、阶梯/FFC 策略）在本分支**不存在**。`drivers/xiaomi/` 下只有 bootmonitor/boottime/hangdetect/mi_ubt 等调试类。
- 推断：小米充电逻辑在闭源 vendor 模块（vendor_dlkm）和/或 ADSP 固件中。**此为推断，阶段 0 用手机上的模块列表 + modinfo 核实。**

## ★ 用户自编译内核与 crDroid sm8735 内核树（2026-12-03 01:55 核实，推翻上面「小米充电代码不可得」的初判）

| 项 | 值 | 证据 |
|---|---|---|
| 运行内核真实版本 | `6.6.142-4k-ge408f66d7356-dirty (root@kazewwk)`，clang 22.0.2，#10，2026-11-29 14:36:54 CST | `/proc/version`；且与从 `boot_a` 只读提取的内核镜像内版本串逐字一致（boot_a sha256 `59bb1917…33998`，镜像在 `backup/kernel_check/`，不入库） |
| `uname -r` 显示的 `gd0881fd79058` | SUSFS 运行时伪装（`CONFIG_KSU_SUSFS_SPOOF_UNAME=y`），该字符串在内核镜像中不存在 | grep 内核镜像 |
| 源码仓库 | `kazewwk/onyx-crdroid-kernel`（fork 自 `crdroidandroid/android_kernel_xiaomi_sm8735`） | GitHub API |
| 运行内核对应提交 | `e408f66d7356…` = 分支 `power/onyx-13.1-oss` HEAD，"power: mca: skip unused CSD-only fuel gauge snapshots"（2026-11-24）；`-dirty` = 编译时有未提交改动 | GitHub API commits/branches |
| `d0881fd79058` | 默认分支 `17.0`（crDroid 上游）HEAD，"include: fix time.h inclusion"；Makefile 6.6.142 | GitHub API；浅克隆 |
| **MCA 源码** | `17.0` 分支含完整 `drivers/power/supply/mca/`（171 个文件）：business、common、hardware_ic（boost/charge_pump/fuelgauge/load_switch/wireless）、hardware_monitor（antiburn、ibat_ocp、vbat_ovp、lpd…）、platform（bc12/buckchg/cp/fg/loadsw/wireless class）、**protocol（protocol_pd、protocol_qc）**、qcom_subpmic_proxy、smart_charge、**strategy（strategy_charger: quickchg/buckchg）** | `recon/kernel_src/mca_tree_17.0.txt` |
| **运行中的 mca 模块来源** | `/vendor_dlkm/lib/modules/mca_*.ko`、`sc8581.ko`、`bq27z561.ko` 的 `vermagic`/`scmversion` 均为 `6.6.142-4k-gd0881fd79058` → 由 `17.0` 分支同一提交编译；**不是**用户 `power/onyx-13.1-oss` 分支的版本 | `recon/raw/supp_20261203T094432Z/modinfo/*.txt` |
| 模块能在 `ge408…-dirty` 内核上加载的原因 | `CONFIG_MODVERSIONS=y` 时内核比较 vermagic 跳过版本号部分，按符号 CRC 校验（GKI 标准机制） | config；推断依据为内核 `same_magic()` 行为 |
| 用户分支相对 17.0 的 3 个提交 | ① 有上限的用户充电天花板（smart_charge sysfs）② 有保护的有线充电保持（`mca_onyx_supply_hold.c`，通过 MCA voter 投「禁止/暂停」票，注释写明 "never enable a path around other voters"）③ 跳过未用的 CSD-only 电量计快照（bq27z561）。均只会**降低或暂停**充电，不涉及温控/保护；**目前未生效**（运行模块不是这个分支编的） | `recon/kernel_src/onyx-13.1-oss_vs_17.0.patch` |

**修正后的 0.6 结论**：小米官方 `onyx-v-oss` 不含充电代码，但 crDroid sm8735 内核树含完整 MCA 源码，且与手机上运行的 vendor_dlkm 充电模块是**同一提交编译**——源码与运行二进制可以精确对应。路线 C（基于此源码打补丁重编 mca 模块）从「基本不可行」变为「技术上可行」（仍需处理 vendor_dlkm 替换方式与 AVB/dm-verity，或用 KSU 模块覆盖加载）；路线 B（KPM）的符号定位也可直接对照源码。ADSP 固件内的逻辑仍闭源。

## 社区 onyx 内核项目（只记录，不刷）

- `ireddragonicy/konoha-kernel-gki`：标注为 Poco F7 / Redmi Turbo 4 Pro（onyx）的 GKI 内核，标签含 KernelSU、KPM、SUSFS、LTO、PGO，最后推送约 2026-04，许可证标为 "other"（来源：awesome.ecosyste.ms 索引页，未打开仓库本体核实）。
- 通用 GKI 构建（WildKernels/GKI_KernelSU_SUSFS、zzh20188/GKI_KernelSU_SUSFS 等）：KPM 是否开启因构建而异（例：zzh20188 v2.1.0-r9 关闭 KPM）。
- 手机当前内核是否来自上述项目：待阶段 0 用 `/proc/version`（构建者、编译器）与 `ksud debug info` 判断。

## 与手机的匹配性（初判，待阶段 0 数据确认）

- 手机运行内核：`6.6.142-4k-gd0881fd79058`，Android 17 / SDK 37。
- 源码：6.6.56 / android15。**SUBLEVEL 相差 86，Android 版本相差两代** → 用此源码重编 vendor 模块（路线 C）几乎必然 vermagic / 符号 CRC 不匹配；且关键的小米充电代码本来就不在源码里。
- 结论草稿：路线 C 基本不可行；路线 B（KPM hook 闭源 vendor 模块）需先确认符号可见性；QC/PD 策略若在 ADSP 内则属「硬限制」。
