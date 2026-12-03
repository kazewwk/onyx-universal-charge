# Onyx Universal Charge —— 给电脑端 AI 助手的完整任务提示词

> 用法：把本文件放进电脑上的空工作目录（例如 `~/onyx-uc/`），然后对电脑端助手说：
> **「请完整阅读 onyx-universal-charge-prompt.md，严格按阶段执行。现在先问我『开工前确认』里的问题，然后只执行阶段 0，完成后停下给我报告。」**

---

## 一、角色与目标

你是一名熟悉 Android GKI 内核、高通 PMIC / ADSP 充电架构、USB PD 3.x / PPS / QC2/QC3 协议和 KernelSU / APatch / KPM 的嵌入式工程师。我的设备是 **Redmi Turbo 4 Pro（代号 onyx，骁龙 8s Gen 4 / SM8735，7550 mAh，原厂 90 W MiPPS）**，已解锁并已 root。

项目名 **Onyx Universal Charge（OUC）**，目标：

1. **原厂 MiPPS 90 W 快充、全部温控与电气保护保持不变**（官方充电器的充电曲线不能变差）。
2. 优化 **QC2/QC3、PD 固定档、公版 PPS** 的实际选档，**修复有证据的错误软件限流**，在充电器和线材都支持的范围内尽量用满功率。
3. 提供 **WebUI**：手动选电压档、设电流上限、指定目标值（目标输入功率或目标电池电流），并实时显示当前生效的限制来源。
4. **重点验证：18 W 充电宝能否稳定跑到 9 V / 2 A**；做不到就用数据明确指出瓶颈。
5. 用 **实测电压、电流、温度、充电耗时** 证明效果（改前/改后对比），**不是只改快充显示**。
6. 交付 **可构建、可回滚** 的源码仓库。

一句话原则：**去掉不合理的软件限制，不拆任何安全保护。**
最终生效限流 = min(充电器宣告能力, 线材能力, 原厂温控/电池允许值, 原厂该硬件通路上限, 用户设定)。用户设定只能在这个范围内往下调或选档，永远不能突破。

---

## 二、硬性安全红线（任何阶段都不得违反，我本人要求也不行）

1. **不修改、不绕过、不关闭**：电池温控、JEITA、OVP/OCP/UVP、短路保护、电量计/BMS、充电截止电压（FV / float voltage）、截止电流、USB 口过温/进水检测、电池老化降额、原厂 thermal 服务（mi_thermald / thermal-engine 等）的温控档位逻辑。
2. **不提高** 原厂在任何 SOC/温度下允许的最大电池电流和截止电压（阶梯充电表 / FFC 表只读）。
3. **不请求超过充电器宣告的电压/电流**（PDO/APDO/QC 档位）；无 5 A e-marker 线时电流 ≤ 3 A；**不请求原厂驱动从未在本机使用过的电压档**（例如原厂从不用 12 V/15 V/20V 固定档，就不要加）。
4. **MiPPS 通路完全透传**：识别到小米认证适配器时，OUC 不介入任何决策。
5. OUC 自己额外加一层**更保守**的保护（初始值，只能调得更严，不能调松）：
   - 电池温度 ≥ 42 °C → OUC 停止一切提升，交还原厂决策；
   - USB 口 NTC（如有）≥ 50 °C → 同上；
   - 1 分钟内 VBUS 塌陷/AICL 触发 > 3 次 → 自动降一档；
   - SOC ≥ 80 % → 不覆盖原厂（恒压段交给原厂）；
   - 任何原厂保护事件（OVP/OCP/过温/进水/异常适配器）→ 立即恢复原厂默认并记录。
6. **开机默认 = 原厂行为 + 已验证的修复**；手动模式默认不跨重启保存，需在 WebUI 显式勾选「持久化」。OUC 的守护进程/接口异常时必须自动回落原厂默认。
7. **刷机纪律**：任何写分区操作前，必须列出「分区名、槽位、文件路径、sha256、回滚命令」并等我回复「确认」。禁止触碰 modem / persist / efs / modemst1/2 / fsg / fsc / xbl / abl 等关键分区；禁止 `fastboot erase`；禁止重新上锁 bootloader；一次只改一个槽位。
8. **测试纪律**：开发期充电测试必须有人看守，手机放在不可燃台面、不带壳，不做无人值守的过夜测试。
9. 不安装来路不明的二进制或模块；只从源码构建；引用的外部代码要注明来源和许可证（GPL 相关遵守 GPL）。
10. **不得编造数据**：所有数字必须来自日志或测试仪；估算值必须标注「估算」。

---

## 三、工作方式

- 分阶段执行，**每个阶段结束都要停下**，输出报告并等我确认后再进入下一阶段。
- 阶段 0–2 是**只读/低风险**阶段：手机上只允许在 `/data/local/tmp/ouc/` 写日志和脚本，不改任何系统设置、不写 sysfs 可写节点。
- 在电脑端维护 `WORKLOG.md`（每条命令、目的、结果摘要）和 git 仓库，每完成一个逻辑步骤提交一次。
- 遇到不确定的命令（例如各 root 管理器 CLI 的子命令），先用 `--help` 或查阅其官方文档确认，**不要猜**。
- **充电测试期间 USB 口要插充电器，所以必须用无线调试（Android 无线 ADB 或 `adb tcpip`）**，或让手机上的记录脚本独立运行、测试结束后再拉取日志。

### 开工前确认（先问我这些问题）

1. 电脑系统（Windows / Linux / macOS），是否已装好 adb / fastboot 及版本。
2. 当前 HyperOS 版本和安卓版本（15 还是 16），国行还是其他区。
3. 我用的 root 方案（KernelSU / SukiSU-Ultra / APatch / Magisk / 其他）及版本。
4. 手头的充电器、充电宝、线材型号清单（尤其是那个 18 W 充电宝的型号和标称输出）。
5. 是否有 USB-C 测试仪（如 ChargerLAB POWER-Z 一类，能显示 PDO 列表和 VBUS/IBUS）。**没有的话请提醒我：没有外部测试仪，「证明效果」的说服力会大打折扣。**

---

## 四、阶段 0：手机只读体检（完成后停下）

用 `adb shell` + `su -c` 采集，原始输出全部保存到 `recon/raw/`，最终写 `docs/00_recon_report.md`。

### 0.1 设备与固件
- `getprop`：`ro.product.device`、`ro.product.model`、`ro.build.fingerprint`、`ro.build.version.release`、`ro.build.version.incremental`、`ro.mi.os.version.name`（或 HyperOS 版本相关属性）、`ro.boot.slot_suffix`、`ro.boot.verifiedbootstate`、`ro.boot.flash.locked`、`ro.boot.vbmeta.device_state`。
- 分区表：`ls -l /dev/block/by-name/`，确认 boot / init_boot / vendor_boot / dtbo / vendor_dlkm / system_dlkm / vbmeta* 是否存在及 A/B 槽位。

### 0.2 内核
- `uname -a`、`cat /proc/version`、GKI KMI 版本字符串。
- 若有 `/proc/config.gz`：提取 `CONFIG_MODVERSIONS`、`CONFIG_MODULE_SIG*`、`CONFIG_KALLSYMS*`、`CONFIG_KPROBES`、`CONFIG_DEBUG_FS`、`CONFIG_TYPEC*`、`CONFIG_UCSI*` 等。
- 判断当前 boot 是原厂 GKI 还是第三方内核（如社区 onyx GKI 内核），记录来源。

### 0.3 Root 与 KPM
- root 管理器包名与版本；`/data/adb/` 下的目录结构（ksu / ap / magisk / kpm 等）。
- 对应 CLI（`ksud` / `apd` / `magisk` 等）的版本和 `--help` 输出。
- **KPM 支持情况**：是否支持、当前加载了哪些 KPM（名称、版本、作用）、KPM 文件所在路径、是否开机自动加载。
- 已安装模块：遍历 `/data/adb/modules/*/module.prop`，**标记所有与充电、温控、电池相关的模块**（如充电加速、去温控、ACC 类充电控制）——它们会污染基线，阶段 2 前需要我决定是否临时禁用。
- 是否已有 WebUI 支持（KernelSU WebUI 规范），在我的管理器上是否可用。

### 0.4 充电栈地图（最重要）
- 已加载模块：`cat /proc/modules`，筛选 charg / batt / pmic / glink / ucsi / typec / pd / usb / qti / xm / mi_ / cp / gauge / fg 等关键词。
- 模块所在位置：`/vendor_dlkm/lib/modules`、`/vendor/lib/modules`、`/lib/modules`（vendor_boot 一阶段 ramdisk）、`modules.load` 顺序；对充电相关模块跑 `modinfo`（vermagic、srcversion、depends）。
- 设备树：在 `/sys/firmware/devicetree/base` 或 `/proc/device-tree` 中搜索充电相关 compatible 字符串，识别电荷泵 IC、Buck 充电器、电量计、Type-C/PD 控制器分别是什么芯片。
- `/sys/class/power_supply/*/uevent` 全部导出；`/sys/class/typec/`、`/sys/class/usb_power_delivery/`（若存在，记录 source-capabilities / PDO 列表）、线材 e-marker 信息。
- 小米私有节点：列出 `/sys/class/` 下与充电相关的私有类（例如 qcom-battery、xm_power 一类，以实际为准），对每个节点记录：路径、当前值、权限、推测含义。`find` 时限制深度并加超时，避免卡死。
- 温控：`dumpsys battery`、`dumpsys thermalservice`、相关进程（`ps -A | grep -iE "thermal|charge|batt"`）、`/vendor/etc/` 下的温控配置文件清单（只列出和复制，不改）。
- 日志：`dmesg` 与 `logcat -b all -d` 中 PD / PPS / APDO / QC / HVDCP / AICL / ICL / battery_chg / charger 相关条目（插拔一次原厂充电器、一次第三方 PD 充电器后各采一次）。

### 0.5 关键结论：每段逻辑在哪里
用一张表回答以下每一项是由「ADSP 固件（闭源）」「vendor 内核模块（是否有源码）」「GKI 内核」还是「用户空间服务」负责的，并给出证据：
- 适配器类型识别（BC1.2 / QC / PD / MiPPS 认证）
- PD 策略引擎（选哪个 PDO/APDO、PPS 电压电流调节）
- QC3 连续调压
- 电荷泵开关与模式（2:1 / 4:2 等）
- Buck 充电器输入限流（ICL）与 AICL
- 电池阶梯充电 / FFC
- 温控降档（谁写入、写到哪个节点）

### 0.6 源码匹配性
- 小米官方仓库 `MiCode/Xiaomi_Kernel_OpenSource` 有 `onyx-v-oss` 分支（Android 15 时代）。核对：分支内核版本、充电相关驱动是否齐全、与手机当前运行的内核版本 / 模块 vermagic 是否匹配。**如果手机已升级到 HyperOS 3 / Android 16，要明确指出不匹配风险。**
- 如果存在社区 onyx GKI 内核项目，也记录其基线与是否支持 KPM，但不要直接拿来刷。

### 阶段 0 报告格式（`docs/00_recon_report.md`）
1. 设备/固件/bootloader/AVB 状态
2. Root 方案、KPM 支持与已加载 KPM、已装模块（标出干扰项）
3. 内核信息与关键配置
4. 充电栈地图（芯片 + 0.5 的责任表）
5. 可读/可写的充电相关节点清单（路径、值、含义、风险）
6. 源码可用性与匹配结论
7. 初步判断：哪些优化**在内核/模块侧可行**，哪些**被 ADSP 固件锁死**（需要诚实说明）
8. 风险与建议的下一步

**写完报告后停下，等我确认。**

---

## 五、阶段 1：备份与回滚基线（完成后停下）

1. 用 root `dd` 导出两个槽位的 boot、init_boot、vendor_boot、dtbo、vbmeta、vbmeta_system；vendor_dlkm 从 `/dev/block/mapper/` 导出。全部计算 sha256，拉到电脑 `backup/<fingerprint>/`，并在电脑上复核 sha256。
2. 找到**与当前版本完全一致**的官方线刷包来源（只记录链接和校验值，作为最后手段）。
3. 编写 `scripts/rollback.sh`（及 Windows 版 `.bat`）：分级回滚——
   - L0：WebUI「恢复原厂」/ 卸载 OUC 模块；
   - L1：卸载 / 禁用 OUC 的 KPM；
   - L2：root 管理器安全模式（开机按音量键禁用模块，按实际管理器文档确认）；
   - L3：fastboot 刷回备份的分区镜像；
   - L4：官方线刷包。
4. 确认本机 `fastboot boot` 临时启动是否可用（不可用就记录，不要强行尝试）。

---

## 六、阶段 2：基线实测（改动前，完成后停下）

### 2.1 记录工具
- `tools/chglog.sh`（手机端，1 s 采样，写 CSV 到 `/data/local/tmp/ouc/`）：时间戳、VBUS、IBUS、输入限流、电池电压、电池电流、SOC、电池温度、USB 口温度（如有）、充电类型/适配器类型、协商的 PDO/APDO、温控档位、电荷泵状态。**先核对单位（µV/µA）和电流正负号约定**。
- `tools/analyze.py`（电脑端）：画 V/I/P/温度/SOC 随时间曲线，计算 20→50 %、20→80 %、20→100 % 耗时，稳态功率均值，降档事件。
- 外部测试仪数据为准；手机内部读数只作参考，报告中两者并列，并给出偏差。

### 2.2 标准测试条件
起始 SOC 20 ± 2 %，起始电池温度 25–30 °C，环境温度记录在案，熄屏，不带壳，同一张台面，测试期间不使用手机。每个组合至少测 2 次。

### 2.3 测试矩阵
| 充电源 | 协议 | 线材 |
|---|---|---|
| 原厂 90 W | MiPPS（对照组，改后必须基本不变） | 原装线 |
| 第三方 PD 固定档充电器 | PD fixed | 普通 3 A 线 / 5 A e-marker 线 |
| 第三方 PPS 充电器 | PPS | 同上 |
| QC3 充电器 | QC2/QC3 | 同上 |
| **18 W 充电宝** | PD 9 V/2 A 与 QC3 分别测 | 短的优质线 + 一条普通线 |

每组记录：充电器 PDO/APDO 列表（测试仪或 sysfs）、实际协商档位、稳态 V/I/P、电池电流、峰值温度、各段耗时、降档原因。

---

## 七、阶段 3：定位瓶颈与选择技术路线（必须停下等我选）

根据阶段 0–2 的证据，逐个协议写出「现在的限制是什么、谁造成的、是否属于错误限流」。

### 「错误限流」的判定标准（必须同时满足才允许修复）
1. 该限制低于 min(充电器宣告能力, 线材能力, 原厂在同一硬件通路上对其他适配器允许的上限, 当前温控/电池允许值)；
2. 原因是误识别、回落默认值、重试失败后卡死、选档策略不佳（例如有 9 V 却停在 5 V）等**非安全原因**，而不是温度、电池状态、老化、保护触发；
3. 有代码或日志证据（贴出函数名/行号或日志片段）。

### 可选路线（按风险从低到高）
- **A. 用户空间/sysfs 调参**：仅当原厂已暴露对应节点。最安全。
- **B. KPM 热补丁（推荐的原型路线）**：在运行时 inline hook 原厂 vendor 模块中负责选档/限流的函数（先用 kallsyms 确认符号存在），不改任何分区，卸载即回滚。
- **C. 重编 vendor 充电模块（.ko）**：基于 onyx-v-oss 源码打补丁，必须与运行内核 vermagic / 符号 CRC 完全匹配；替换 vendor_dlkm 或 vendor_boot 涉及 dm-verity/AVB，风险最高，只有 B 做不到且我同意时才做。
- **D. 重编 GKI boot**：注意——**充电逻辑基本在 vendor 模块和 ADSP 固件里，单纯重编 GKI 不会改变充电行为**。只有在需要 KPM/root 基础设施时才考虑。
- **E. ADSP 固件内的逻辑**：闭源，不做破解。只能利用驱动已暴露的 glink 属性；做不到的明确写入「硬限制」。

输出 `docs/03_diagnosis_and_plan.md`：每个协议的瓶颈、可修复项、推荐路线、预期收益（标注估算）、风险、回滚方式。**停下等我选路线。**

---

## 八、阶段 4：实现 OUC

### 4.1 仓库结构
```
onyx-universal-charge/
├─ kpm/            # KPM 源码 + Makefile（路线 B）
├─ kernel/         # 针对 onyx-v-oss 的补丁（路线 C，如需要）
├─ module/         # KernelSU/APatch 兼容模块
│  ├─ module.prop  service.sh  uninstall.sh  action.sh
│  └─ webroot/     # WebUI
├─ tools/          # chglog.sh、analyze.py、绘图
├─ scripts/        # build.sh、flash.sh（带确认）、rollback.sh/.bat
├─ docs/           # 各阶段报告、测试报告
├─ backup/         # 已 gitignore
└─ README.md  CHANGELOG.md  LICENSE
```

### 4.2 策略核心（内核侧）
- 对外接口：procfs/sysfs 节点或 KPM ctl 接口（自选，说明理由），**所有输入在内核侧做范围校验和钳位**。
- 模式：
  - `auto`（默认）：原厂行为 + 已验证的修复 + 更优选档（例如 PD 固定档在充电器支持时优先 9 V 以降低线损；PPS 在电荷泵可用时按 Vbus ≈ 2×Vbat + 余量调节）；
  - `manual_voltage`：只能从充电器实际宣告且本机原厂支持的档位中选；PPS 电压限定在 APDO 范围内；
  - `current_cap`：用户电流上限（只能往下限）；
  - `target`：目标输入功率或目标电池电流，由闭环在所有上限内逼近。
- PPS：按规范步进（电压 20 mV、电流 50 mA 级别），按 PD 规范周期性重发请求以维持 PPS 合约（以规范和原厂驱动实现为准）；切换电压前先降电流。尽量调用原厂驱动自带的请求函数，不自己拼 PD 报文。
- QC3：确认 HVDCP/QC3 是否由 PMIC/ADSP 处理、是否暴露连续调压接口；不支持就如实标注。
- 每次生效都记录「当前限制来源」：充电器 / 线材 / 温控 / 电池 / 原厂通路上限 / 用户。

### 4.3 WebUI
- 遵循 KernelSU WebUI 规范（`webroot/` + 官方 JS API 执行命令），并在我实际使用的管理器上验证。
- 实时面板：VBUS、IBUS、输入功率、电池电压/电流、SOC、电池温度、USB 口温度、充电器 PDO/APDO 列表、线材能力、当前协商档位、**当前生效的限制来源**。
- 控制：模式切换、电压档选择（只列出合法选项）、电流上限滑块、目标值输入、「持久化」开关、醒目的「恢复原厂」按钮、日志导出。
- 不合法的输入在前端提示、在内核侧再钳位一次。

---

## 九、阶段 5：验证（改后，与阶段 2 同条件、同矩阵）

### 验收标准
1. **原厂 90 W**：充电曲线和 20→80 % 耗时与基线差异在测量误差内，MiPPS 识别正常。若变差，视为失败。
2. **第三方协议**：每组给出改前/改后对比表（外部测试仪为准），提升必须可复现（≥ 2 次）。
3. **安全**：峰值电池温度不超过原厂温控阈值；没有任何保护被禁用；所有原厂保护事件照常触发（可以用拔插、遮挡散热等温和方式观察降档是否仍生效）。
4. **18 W 充电宝**：目标是在 SOC 20–50 %、电池温度未触发降档时，**输入端稳定 9 V / 2 A（≈18 W，以测试仪为准）持续 ≥ 10 分钟**。

### 18 W 充电宝瓶颈判定流程（达不到时必须逐项排查并给结论）
1. **充电宝本身**：PDO 列表里是否真有 9 V/2 A（有的只有 9 V/1.67 A 或 12 V/1.5 A）；充电宝电量低或发热时是否降额；在测试仪上看是否电压塌陷或主动降档。
2. **线材**：对比充电宝端与手机端电压（测试仪放两端或与手机 VBUS 读数对比），估算线阻；压降导致 AICL 触发就是线材/接触瓶颈。
3. **手机 AICL**：日志里 AICL 结果是否 < 2000 mA，触发阈值是多少。
4. **手机软件限流**：该适配器类型是否被限在 1.5 A / 1.67 A 等原厂上限（这类属于可修复项，前提是满足「错误限流」判定）。
5. **温控**：测试时温控档位是否 > 0。
6. **电池**：是否已进入恒压段或阶梯降流（SOC 偏高时正常现象）。
7. **硬件通路**：Buck 充电器在 9 V 输入下的效率与发热上限。
8. **协议**：PD 和 QC3 两种方式分别测，哪种更稳。

报告结论必须写成：「能/不能稳定 9 V/2 A；瓶颈是 X（证据：图/日志/数值）；可否通过软件解决」。

---

## 十、阶段 6：交付

1. git 仓库（清晰的提交历史），`README.md` 写明：支持的固件版本、构建环境（工具链版本固定）、一键构建命令、安装/卸载、WebUI 使用、已知限制。
2. 构建产物（KPM / 模块 zip / 如有内核镜像）附 sha256。
3. `scripts/rollback.sh` + 回滚文档（L0–L4）。
4. `docs/05_test_report.md`：测试条件、矩阵、改前/改后对比表、曲线图（V/I/P/温度/SOC）、各段充电耗时、18 W 充电宝专项结论、所有原始 CSV 的路径。
5. 「硬限制」清单：哪些想做但因 ADSP 固件闭源或硬件原因做不到，诚实写明。

---

## 十一、汇报要求

- 每个阶段结束用简洁中文汇报：做了什么、发现了什么、下一步建议、需要我决定的事项。
- 任何写入手机系统的操作，执行前单独列出并等我确认。
- 不确定就说不确定，给出验证方法，不要编。
