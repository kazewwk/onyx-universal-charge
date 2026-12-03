# WORKLOG — Onyx Universal Charge

格式：时间（PC 本地）｜命令｜目的｜结果摘要。只读阶段（0–2）手机侧只允许写 `/data/local/tmp/ouc/`。

## 2026-12-03 阶段 0 准备

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 01:08 | 安装 Google platform-tools 37.0.3 到 `%LOCALAPPDATA%\Android\platform-tools` | adb/fastboot | adb.exe 签名 Google LLC，有效 |
| 01:13 | `pnputil /add-driver android_winusb.inf /install`（Google USB Driver r13） | 让 adb 识别经 RDP USB 重定向的手机（VID_18D1&PID_4E11） | oem2.inf 安装成功，adb devices 显示设备状态 `device`（序列号不公开） |
| 01:20 | `adb shell getprop …`（无 root） | 开工前确认 | Android 17 / SDK 37；ro.mi.os.* 为空；verifiedbootstate=green、flash.locked=1（与「已解锁」矛盾，待核实）；内核 6.6.142-4k-gd0881fd79058；管理器包名 com.sukisu.nova |
| 01:22 | `codex exec -m gpt-6.2-sol -c model_reasoning_effort="max"` 冒烟测试 | 确认 Codex 协作可用 | 正常返回 |
| 01:25 | `adb shell su -c id` | 确认 root | uid=0 context=u:r:ksu:s0；toybox 有 timeout/find/zcat/modinfo；/data/adb 下有完整性伪装类组件、onyxcharge-state 等 |
| 01:26 | `ksud -V`、`ksud --help` 及子命令 `--help` | 按「不要猜」规则确认只读子命令 | ksud 3.0.0 (uapi 6)；只读可用：module list、kpm num/list/version/info、feature list、boot-info *、debug version/info |

## 2026-12-03 阶段 0 采集（用户要临时拔线，先由 Claude 自写只读脚本采集；Codex 的正式版脚本仍在编写）

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 01:30 | `git clone --depth 1 --filter=blob:none -b onyx-v-oss MiCode/Xiaomi_Kernel_OpenSource`（只读元数据） | 0.6 源码匹配 | 6.6.56 / android15-6.6-2024-11_r7；只有高通原版 qti_battery_charger.c，无小米充电代码。详见 `recon/source_check_0.6.md` |
| 01:41 | `adb push tools/recon/phase0_quick.sh` + `adb shell su -c "sh /data/local/tmp/ouc/phase0_quick.sh"` | 0.1–0.4 全量只读采集 | 107 s，633 个文件，仅 `ksud boot-info current-kmi` rc=1；拉回 `recon/raw/20261203T094104Z/`（含 MANIFEST.sha256） |
| 01:44 | `adb push tools/recon/phase0_supp.sh` + 同上运行 | 补采：充电栈模块 modinfo + sha256、模块符号表（无地址）、已装 onyxcharge 模块完整内容、xm_power/qcom-battery/smart_charge 节点 | 157 个文件，全部 rc=0；拉回 `recon/raw/supp_20261203T094432Z/` |

| 01:50 | `adb push tools/recon/phase0_supp2.sh` + 同上运行（用户拔线前最后一次） | 补采：节点 SELinux 标签、带标签进程表、init rc、HAL 列表、thermal_message、MCA 平台设备节点、I2C 充电芯片、固件镜像清单、SELinux 状态 | 31 个文件；仅 ADSP 版本串失败（手机无 `strings`）；拉回 `recon/raw/supp2_20261203T095036Z/` |
| 01:52 | 读 `/proc/version` | 核对内核来源 | 真实版本 `6.6.142-4k-ge408f66d7356-dirty (root@kazewwk)`，clang 22.0.2，2026-11-29 编译；`uname -r` 的 `gd0881fd79058` 为 SUSFS 伪装。`CONFIG_KPM=y` |
| 01:53 | GitHub 公开 API 查询构建者名对应账号 | 找自编译内核源码 | 候选 `kazewwk/onyx-crdroid-kernel`（17.0 分支，fork），待用户登录后核实 |
| 01:55 | Codex 后台起草 `docs/00_recon_report.md` | 报告初稿 | 进行中 |
| 01:52 | 安装 GitHub CLI 2.106.0（官方 zip，sha256 与 release checksums 一致，exe 签名 GitHub 有效）到 `%LOCALAPPDATA%\Programs\gh` | 建公开仓库用 | 待用户 `gh auth login` |
| 01:53 | `su -c "cat /dev/block/by-name/boot_a > /data/local/tmp/ouc/kernel/boot_a.img"` + 两端 sha256 + `adb pull` | 用户要求：提取手机内核与 GitHub 源码核对（只读分区） | boot_a 96 MiB，三方 sha256 一致 `59bb1917…33998`，存 `backup/kernel_check/`（不入库） |
| 01:54 | 按 boot v4 头切出内核（kernel_size 37367408），grep 版本串 | 核对内核来源 | 镜像内 `6.6.142-4k-ge408f66d7356-dirty (root@kazewwk) #10 2026-11-29`，与 /proc/version 一致；无 `gd0881…` 串 |
| 01:55 | GitHub API：commits/branches/compare；浅克隆 17.0 列 MCA 目录；下载 `17.0...power/onyx-13.1-oss` 补丁 | 核对源码 | e408f66d7356 = `power/onyx-13.1-oss` HEAD；17.0 分支含完整 MCA 源码（171 文件）；运行中的 mca 模块 scmversion = 17.0 的 d0881fd79058。详见 `recon/source_check_0.6.md` |


## 2026-12-03 公开仓库、源码分析、报告定稿（手机已拔线，以下均为电脑端操作）

时间带「≈」的为按文件/提交时间推算。

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| ≈02:00 | `gh auth login --web`（用户在浏览器里自己完成授权） | 建公开仓库 | 登录 kazewwk，凭据存系统钥匙串 |
| 02:04 | `git filter-branch`（首次推送前，仅本地历史） | 隐私：原始数据清单与模块名不进公开历史 | 历史中设备序列号、邮箱、模块名、`MANIFEST.sha256` 均 0 命中 |
| 02:06 | `gh repo create kazewwk/onyx-universal-charge --public` + `git push` | 用户要求项目直接开源 | 公开仓库，GPL-2.0-only |
| ≈02:10 | 部分克隆 crDroid 树 `17.0` 并导出 `drivers/power/supply/mca/`（只在本地临时目录） | 读 MCA 源码，填 0.5 责任表 | 写成 `recon/mca_source_notes.md`（带文件:行号） |
| 02:17 | Codex 交付报告草稿 `docs/00_recon_report.md`、`docs/00_charging_nodes.md` | 阶段 0 报告 | 294 条证据摘录 |
| 02:18–02:30 | Claude 审核：294 条摘录逐字回查原文件；抽查 USB/电池读数、ICL 投票、I²C 芯片、内核配置；GitHub API `compare 17.0...power/onyx-13.1-oss` | 防止报告编造或读错 | 摘录 294/294 匹配，抽查数值全部正确；`ahead_by=3 behind_by=0`、合并基点 `d0881fd79058`。修正：死链改为本地路径说明、隐去模块分类计数与电池日期、补入内核/源码已核实结论与路线 A–E 初判、电流符号功率核算（估算） |
| 02:22 | 编写 `tools/recon/phase0_supp3.sh`（只读）与 `tools/recon/dt_decode.pl` | 导出 MCA 设备树限值表；确认 onyxcharge 自定义接口是否存在 | 已自审（无写 sysfs/setprop/insmod 等），解码器已用合成数据自测 |
| 02:35 | 推送报告时 Git 弹出凭据选择窗口卡住 → 结束该窗口，改用 `git -c credential.helper='!gh auth git-credential' push`（不改全局配置） | 推送 | `473b9eb..a9caabe` |

## 2026-12-03 手机重连后补采

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 04:57 | 后台等待 `adb devices` 出现设备 | 用户回来接手机 | 识别到；`ro.product.device=onyx`、型号一致，`su -c id` 为 uid 0 |
| 04:58 | `adb push tools/recon/phase0_supp3.sh` + 两端 sha256 | 确认推送内容就是审核过的版本 | 一致 |
| 04:58 | `su -c "sh /data/local/tmp/ouc/phase0_supp3.sh"` | 只读导出设备树 + 检查 onyxcharge 接口 | 2 s，全部 rc=0；43 节点 / 633 属性；`onyx_fresh_apdo` 不存在，`onyx_manual_*` 无 |
| 04:59 | `adb pull` + sha256 | 拉回 | 两端一致 `c66c98d3…3ac437`，存 `recon/raw/supp3_20261203T125859Z/`（不入库） |
| 05:00–05:20 | `perl tools/recon/dt_decode.pl` + 对照 MCA 源码 | 原厂限值基准 | 写成 `docs/00_dt_limits.md`；公开表 `recon/dt_charging_props.tsv` 去掉无线节点并隐去电量计 `unseal_key` |

## 2026-12-03 阶段 1：备份与回滚基线（用户指示继续后续阶段）

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 05:10 | `tools/backup/phase1_backup.sh info` | 列出白名单分区与大小 | 13 个镜像约 482 MB；`vendor_dlkm` 只有 `_a` 映射；手机剩余约 97 GiB |
| 05:10 | 同脚本正式运行（第一次因 mksh 32 位整数溢出误报空间不足，改为按 KiB 比较后重跑） | 只读备份：两个槽位的 boot / init_boot / vendor_boot / dtbo / vbmeta / vbmeta_system + `vendor_dlkm_a`（`cat` 读取，不写块设备） | 3 s 完成，无错误；`boot_a` sha256 与阶段 0 一致 |
| 05:11 | `adb pull` 到 `backup/p1_20261203T131111Z/` + 电脑端 `sha256sum -c` | 复核 | 13/13 OK（第一次因 Windows 路径超 260 字符静默失败，改短目录名后成功）；手机端副本保留在 `/data/local/tmp/ouc/backup/` |
| 05:12 | 查 kernelsu.org 救砖文档；`ksud kpm --help` | L1/L2 回滚步骤不靠猜 | 安全模式＝开机第一屏后连续按放音量下 ≥3 次；KPM 卸载 `ksud kpm unload <name>` |
| 05:13 | Codex 后台编写 `scripts/rollback.sh` / `.bat` | L0–L4 分级回滚 | 进行中 |

## 2026-12-03 阶段 2：基线实测

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 05:14 | `tools/chglog.sh 5 1` 试运行 | 检查每列可读 | 32 列全部有值；**电池电流负值＝充电**（接电脑口：输入 4.96 V×0.434 A≈2.15 W，电池 3.697 V×0.397 A≈1.47 W，估算）；SOC 23%、电池 28.7 ℃、温控档 0 |
| 05:15 | `tools/chglog_start.sh 5400 1` | 后台独立记录 90 分钟，等用户换插充电宝 | pid 27900，输出 `/data/local/tmp/ouc/chglog/20261203T131522Z/` |
| 05:29 | `touch /data/local/tmp/ouc/chglog/STOP` | 用户决定不做充电实测，停止记录 | 记录器正常退出（`running.pid` 已删除），792 个采样，全程接电脑口，未拉回 |

## 2026-12-03 阶段 3–4：诊断、设计、实现（电脑端；用户指示「按你的想法来」）

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 05:20–05:30 | 读 MCA 源码 `mca_strategy_buckchg.c` + 手机 `/proc/kallsyms`（只读，地址为 0，只看符号名和类型） | 确认 KPM 热补丁可行 | `g_buckchg_info`（b）、`strategy_buckchg_monitor_workfunc`（t）存在；`select_charg_para` 已内联；4 个目标字段只在该函数里读 |
| 05:30 | 浅克隆 SukiSU-Nova/SukiSU_KernelPatch_patch `1c5b608` 到 `.codex-out/kp_sdk/`（不入库） | KPM SDK 头文件 | GPL-2.0 |
| 05:34 | Codex 后台实现 `kpm/`、`module/`、WebUI、CI | 阶段 4 | 进行中 |
| 05:35 | 写 `docs/02_baseline.md`、`docs/03_diagnosis_and_plan.md` | 阶段 2/3 报告 | 路线 B；PD 固定档、QC2 两类「错误限流」，收益均为估算 |
| 05:39–05:45 | Claude 审核 Codex 的 `scripts/rollback.sh` / `.bat`；用真实备份空跑 L3（不加 `--execute`） | 阶段 1 回滚脚本 | 两版都通过哈希与字节数校验，缺镜像时报错；L4 文案改为 crDroid 完整包；写 `docs/01_backup_rollback.md` |
| 05:45–06:00 | Claude 审核 Codex 阶段 4 产出；读 SukiSU `ksud kpm control` 源码 | 确认控制接口 | ksud 只打印整数返回值、`out_msg` 为空，且 `ctl0` 在 RCU 读锁内 → 状态改为整数位域返回；`ctl0` 参数缓冲区共享 → 所有 control 调用加 `flock` 串行 |
| 05:50–06:10 | 按用户要求改策略（Claude 实现，Codex 实现部分保留） | 「温度低提到最高、升温自动降」「QC3 也提高」 | 满档 / 中档 / 原厂三档；QC3 A 类 `in_hvdcp3` 1600 → 2000（电池电流 3600 不动，2500/3000 会被 Buck 电池上限 3.6 A 卡住且超出原厂用过的值）；MiPPS 防误判三道门；VBUS 塌陷阈值 7.6 V |
| 06:10 | `bash tests/host_check.sh static`、`bash tests/host_check.sh`、`gcc -Wall -Wextra -Werror tests/parse_test.c` | 电脑端测试 | 45/45 场景通过，解析器测试通过；WebUI 用模拟数据在浏览器预览，无控制台错误 |
| 06:15 | `git commit` b55ee5d；`git push` | 阶段 4 入库 | 推送被拒：OAuth token 缺 `workflow` 权限，不能改 `.github/workflows/` |
| 06:15–06:25 | `gh auth refresh -h github.com -s workflow`（设备码流程，用户在浏览器面板里授权） | 补 `workflow` 权限 | 第一次没弹窗、代码过期，重开后用户授权成功 |
| 06:20 | 改 `docs/03`，写 `docs/04_implementation.md`、`CHANGELOG.md`，重写 README | 阶段 3 更正与阶段 4 报告 | 更正：QC3 A 类走 Buck 9 V、原厂限 1600 mA（第一版误判为「不改」）；充电宝读到的 8 V 是带载压降而非电荷泵 |
| 06:25–06:30 | 推送 d4b3c92、37e91fa；CI run 47126556920、47126945175 | 测试 + 从源码编译 KPM | 全部通过；第一次编译有一条 `-Wmaybe-uninitialized` 误报，解析器入口清零字段后消除；产物 sha256 核对一致（`ouc.kpm` `1e90ffd0…510e45`） |

## 2026-12-03 阶段 5：手机上的功能验证（用户回复「确认」后执行；接电脑口 SDP，OUC 不会提升）

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 06:33 | `adb push ouc.kpm` + 手机端 `sha256sum` | 传 CI 产物 | 与 CI 一致 |
| 06:33 | `ksud kpm load /data/local/tmp/ouc/ouc.kpm` | 加载 | 成功；dmesg `ouc: monitor hook installed, lease off` |
| 06:33 | `ksud kpm control ouc status` / `skips` | 签名与挂钩 | 状态字 3（签名匹配、已挂钩、无租约），skips 0 |
| 06:33 | `lease 3000 1 1600 3000 1200 2600 1600`（**原厂原值**）每 2 s 续 6 次 | 走一遍写入路径但数值不变 | 状态字 15 → 271：约 10 s 后出现第一次写入（SDP 下 MCA 监控周期较长）；停止续租 5 s 后租约位清零（259）；skips 仍为 0 |
| 06:34 | `ksud kpm unload ouc` | 卸载 | 成功；dmesg `ouc: monitor hook removed`，没有「跳过最终写回」的报错；`kpm list` 为空 |

关键初步发现（待报告核实）：已装第三方模块 `onyxcharge`「Onyx Universal Charge」v2.1.1（启用、带 WebUI、有待生效更新）；小米 MCA 充电框架（mca_* 闭源模块）+ sc8541/sc8581 电荷泵 + bq27z561 电量计；`vendor.xiaomi.hardware.micharge-service-dummy` 在运行；kallsyms 可读（kptr_restrict=2，地址为 0），充电模块符号 9058 条。

## 约定

- 用户说明：shell 已常驻 root；不用无线调试，走 USB 线；无 USB-C 测试仪；需要插充电器的测试本阶段跳过。
- 发往手机的每条命令由 Claude 审核后执行；Codex 只写代码，不直接操作手机。

## 2026-12-03 安装（用户指示：加选档、删 onyxcharge、允许重启、打开自动优化）

用户要求加 15 V / 20 V 固定档：未做。原厂在本机 Buck 通路只请求 5 V / 9 V（`mca_strategy_buckchg.c` 中电压只赋值为这两档），红线第 3 条禁止，且 Buck 按 5 / 9 V 设计、电池电流 3.6 A 在 9 V 已到顶。改为加「最高档位」选档（满档 / 中档）。

| 时间 | 命令 | 目的 | 结果 |
|---|---|---|---|
| 06:50 | 只读检查 `/sys/kernel/debug/business-votable/input_voltage` | 看能否不改内核做 5 V 选档 | 手机未挂 debugfs，不可用；5 V 选档不做 |
| 06:55 | v0.1.1：`tier_max` 选档；CI run 47132506406 | 选档 | 46/46 场景通过；KPM 哈希不变 |
| 06:57 | 备份 `modules/onyxcharge`、`onyxcharge-state`、`modules_update/onyxcharge` 到 `/data/local/tmp/ouc/backup/onyxcharge_*.tar`；`ksud module uninstall onyxcharge`；待生效更新目录也加 `remove` 标记 | 删除 onyxcharge | 重启后 onyxcharge 与其状态目录均已移除（它的卸载脚本自己恢复了改过的设置） |
| 06:57 | `ksud module install ouc-v0.1.1.zip`（sha256 核对）；`adb reboot` | 安装 | 安装成功 |
| 07:00 | `ouc-ctl.sh enable` | 打开自动优化 | **失败**：`flock: Bad file descriptor`。mksh 不把 `exec N>file` 打开的描述符传给子进程（电脑端测试用 bash，没暴露） |
| 07:02 | `/data/local/tmp/ouc/flocktest.sh` | 验证修复 | `flock -n -x 3 3>&8` 能加锁，锁在子进程退出后保持，第二个进程被拒绝，关闭后可再加锁 |
| 07:05 | v0.1.2 修复；CI run 47133479227（新增锁测试）；安装、重启 | 修复 | 通过 |
| 07:08 | `ouc-ctl.sh enable`；`status`；`set tier 1/3/2` | 打开自动优化并检查 | 成功：`mode=auto`、KPM 已加载、签名匹配、已挂钩、守护进程运行；接电脑口显示「类型 SDP：原厂策略」（正确）；选档写入正常，非法值被拒绝。**持久化未打开**（用户未明确要求） |
