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

## 社区 onyx 内核项目（只记录，不刷）

- `ireddragonicy/konoha-kernel-gki`：标注为 Poco F7 / Redmi Turbo 4 Pro（onyx）的 GKI 内核，标签含 KernelSU、KPM、SUSFS、LTO、PGO，最后推送约 2026-04，许可证标为 "other"（来源：awesome.ecosyste.ms 索引页，未打开仓库本体核实）。
- 通用 GKI 构建（WildKernels/GKI_KernelSU_SUSFS、zzh20188/GKI_KernelSU_SUSFS 等）：KPM 是否开启因构建而异（例：zzh20188 v2.1.0-r9 关闭 KPM）。
- 手机当前内核是否来自上述项目：待阶段 0 用 `/proc/version`（构建者、编译器）与 `ksud debug info` 判断。

## 与手机的匹配性（初判，待阶段 0 数据确认）

- 手机运行内核：`6.6.142-4k-gd0881fd79058`，Android 17 / SDK 37。
- 源码：6.6.56 / android15。**SUBLEVEL 相差 86，Android 版本相差两代** → 用此源码重编 vendor 模块（路线 C）几乎必然 vermagic / 符号 CRC 不匹配；且关键的小米充电代码本来就不在源码里。
- 结论草稿：路线 C 基本不可行；路线 B（KPM hook 闭源 vendor 模块）需先确认符号可见性；QC/PD 策略若在 ADSP 内则属「硬限制」。
