# OUC 0.4：KPM v2，协议电流提到上限、QC3 B 类升压

日期：2026-12-05。状态：设计，实现中。前置：v0.3（`oucd` 持有 KPM 租约）已上机。

源码依据：MCA 驱动 `drivers/power/supply/mca/`（与机上模块一致的内核源码）。下文缩写：
**Q** = `mca_strategy/strategy_charger/mca_strategy_quickchg.c`，**QH** = `…/inc/mca_quick_charger.h`，
**B** = `…/mca_strategy_buckchg.c`，**P** = `mca_qcom_subpmic_proxy/mca_qcom_subpmic_proxy.c`，**V** = `mca_common/mca_voter.c`。

## 1. 结论先行

| 协议 | 现在的瓶颈 | v0.4 做法 | 新上限 | 为什么安全 |
|---|---|---|---|---|
| PD 固定档（9 V，Buck） | `in_pd` 1600 / `chg_pd` 3000 | 租约上限放宽 | 输入 3000、充电 4000 mA | 原厂取 min(`in_pd`, PDO Imax)（B:1754-1925），充电器声明多少才给多少；充电电流仍受原厂 `buck_charge_curr` 默认票 4000 的 MIN 约束 |
| QC2（9 V，Buck） | `in_hvdcp` 1200 | 租约上限放宽 | 输入 2000（默认 1800）、充电 4000 mA | QC2 9 V 档按 18 W（2 A）设计；充电器撑不住会塌压，已有「60 s 内 4 次低于 7.6 V 停止提升」 |
| QC3 A 类（9 V，Buck） | `in_hvdcp3` 1600 | 不变 | 输入 2000 | 18 W 级协议；A 类不上电荷泵（Q:2154-2160），升 2.5 A 风险中等，不做 |
| QC3 B 类（电荷泵 2:1） | 原厂往上调电压没生效，VBUS 停在 2·VBAT+300 | **新增：KPM 绝对电压辅助升压** | VBUS ≤ 9.0 V（可选 8.5 / 9.5），IBUS ≤ 2300 mA（1000–2500 可调），功率 ≤ 20 W | 全部落在原厂设计包络内：原厂 VBUS 上限 9500（QH `MCA_QUICK_CHG_ADP_QC_MAX_VOLT`）、IBUS 目标 2500、超过 2800 才降；充电器已实测供出 2.3 A |
| PD 12 V 及以上 | — | **不做** | — | Buck 9 V 档 10 V 电感保护（B:2015-2079）会把输入降到 1000；15/20 V 超过 sc8581 输入过压 14 V |
| PPS / 小米快充 | 原厂已满 | 不介入 | — | — |
| DCP / SDP / CDP | BC1.2 1.5 A / USB 0.5–0.9 A | 不变 | — | 协议本身就是这个值 |

「电压选档」在本机硬件上真正可选的只有 QC3 B 类的 VBUS 上限：PD 固定档只能 9 V（见上表），Buck 协议的电压由协议本身固定。WebUI 据实展示。

## 2. KPM v2（`kpm/`）

### 2.1 租约上限放宽

`ouc-control.h` 常量：`OUC_PD_IN_MAX` 2000 → 3000，`OUC_QC2_IN_MAX` 1600 → 2000，`OUC_CHG_MAX` 3600 → 4000，`OUC_QC3_IN_MAX` 2000 不变。`lease` 命令格式不变。签名表 `factory[]` 不变。

### 2.2 QC3 B 类辅助升压

**挂钩点**：`mca_qc_quick_charge_regulation(struct mca_quick_charge_info *info)`（`mca_strategy_quickchg` 模块内静态函数，kallsyms 可见，已在机上确认），快充监控每约 700 ms 调用一次（Q:3447-3448）。用 `hook_wrap1`，**before 记下 `proc_data.cur_adp_volt`，after 里决策**：原厂的限流、涓流、异常和停止逻辑照常先跑。

**每次调用的门槛（全部满足才可能动作）**：
- `info->is_platform_qc` 为真；`proc_data.adp_type == 7`（QC3 B 类；`mca_quick_charge_process_data` 第一个字段，QH:365）。
- `is_platform_qc` 之后的设备树块与签名一致：`{9500, 10000, 5000, 2500, 2200, 4400, 3250, 2400, 2500, 2500, 89, 1}`（QH:498-519）；结构偏移以 `_Static_assert` 固定，签名不符则本次不动并计入 skips。
- 电荷泵通路正在调节（实现者从源码找到表示「已开路、在调节」的状态字段；开路、停止、异常处理中不动）。
- 本次原厂调用没有改过 `cur_adp_volt`（before 与 after 的值相同）。
- 升压：距上次本模块调压 ≥ 2 s。降压和退回不受 2 s 限制，但任意两步之间至少隔一轮（第 n 轮调过，最早第 n + 2 轮再调），中间那一轮专门检查上一步的效果。

**读数**：`platform_class_cp_get_bus_voltage` / `platform_class_cp_get_bus_current`（导出符号）；电池电压电流用原厂快充同一套电量计读法（Q:122-149 附近）；电池电流上限取 `mca_get_effective_result(mca_find_votable("div2_single"))`（这里已包含 mca_thermal 和 `oucd` 的温控票，所以温控自然生效）；满充电压 `fv` 和 Δfv 用原厂升压判断里同一组字段（Q:2557-2578）。读数失败本次不动。

**动作**（每次最多一步 200 mV，调用 `protocol_class_qc_set_volt(0, mv)` 绝对值，P:112-113 有效范围 5000–12000；成功后写回 `proc_data.cur_adp_volt`）：
- **降**（优先）：`IBUS > ibus_cap + 100`，或 `VBUS × IBUS > pmax`，或 `IBAT > ibat_limit`，或 `VBAT ≥ fv − Δfv − 30` → `cur − 200`，但不低于本次插入开始辅助时的基准电压 `base`。
- **升**：`IBUS + gain < ibus_cap` 且 `cur + 200 ≤ vmax` 且 `(cur + 200) × (IBUS + gain) ≤ pmax` 且 `IBAT + 2·gain < ibat_limit` 且 `VBAT < fv − Δfv − 80` → `cur + 200`。`gain` 初值 800 mA；每次升压后用下一次读数实测 ΔIBUS 更新（取 300–1200 之间）。 0.2.1 起最后一步可以正好落在上限上：目标取 `min(cur + 200, vmax)`，比 `cur` 至少高 100 mV 才升，上面各项检查都用这个目标代替 `cur + 200`。原因：原厂记录是 2·VBAT + `delta_volt`，不在 200 mV 网格上（如 8820），默认上限 9000 时 `cur + 200` 超过上限，一步都升不了。
- **退回**：租约过期、`qc3b off`、`off`、任一门槛不满足但仍是 B 类电荷泵通路时，若 `cur > base`，每 2 s 降 200 mV 直到回到 `base`；之后不再动。拔出 / 类型变化 / 原厂退出通路时清空 `base`（原厂停止流程自己把 VBUS 降回去，Q:442-551）。
- **以实测 VBUS 为准**（审查 I1 / M1 后加入）：实测 VBUS 与 `cur_adp_volt` 相差 ≥ 300 mV 时不升（原因码 13）。每一步之后的下一轮读数里，VBUS 必须朝该方向变化 ≥ 100 mV，否则把 `cur_adp_volt` 回写为最接近实测 VBUS 的 200 mV 网格值（夹在 `base` 与这一步之前的记录之间，只降不升），并记一次「不跟随」；连续两次不跟随后本次插入不再升。原因：绝对调压请求由 ADSP 拿目标值和它自己测的 VBUS 比较，记录偏高会直接变成多余的升压脉冲。
- **记录偏高时先校正**（0.2.1，第一次上机后加入）：原厂打开通路时把 `cur_adp_volt` 设成 2·VBAT + `delta_volt`（Q:1699），之后 QC3 B 用相对脉冲调压，不再更新这个记录，所以记录可能一直比实际 VBUS 高，补丁会误判已到上限（14）或与实测不符（13）。本次插入还没升过压（`cur == base` 或没有 `base`）时，若连续两轮读数正常、无待验证的步、原厂本轮没调压，且实测 VBUS ≤ 记录 − 300 mV、两轮算出的锚点相同，就把记录写成锚点：经过 `cur` 的 200 mV 网格上离实测 VBUS 最近的值（取低的一边，不高于 `cur`、不低于 5000），`base` 也设为锚点；这一轮不调压，原因码 20。只降不升；实测高于记录仍是 13。每次插入至多一次，原厂调压后重新计。
- **降压上限**：电池电流上限再取温度分区的 `proc_data.temp_max_cur[0]`（偏移 1584，夹在已校验的 `ratio` 与 `thermal_cur` 之间）；实测 VBUS 超过 vmax + 200 mV 时，只要是本模块抬高的就往下降。读数连续两轮失败且高于 `base` 时退回。见证字段失败但设备树签名、QC3 B 类型和结构地址都没变时，仍把自己抬高的部分退回。
- **绝不**：持有 `state_lock`（关中断自旋锁）时调用任何会睡眠的函数（`set_volt` 每 200 mV 约睡 50 ms，P:205-263）。先在锁内拷贝租约和状态，解锁后读数、调压，再加锁写回。

**不用**：`protocol_class_qc_set_volt_cmd`（相对脉冲，正是原厂不生效的路径）；`MTBF` / `shell` 投票覆盖（V:564-666，会屏蔽输入挂起等所有其他投票）。

**卸载**：先结束 QC3 B 租约并拒绝新的 `qc3b` 租约（`-ESHUTDOWN`），在退出路径外等调节钩子把抬高的电压逐步退回 `base`，最多 12 s；2 s 内没有新的调节轮次（拔线或原厂停止）就提前结束。退不完的部分留给原厂调节，VBUS 仍 ≤ 9.5 V。之后沿用 v1 的在途调用计数与 `synchronize_rcu_tasks` 流程。

### 2.3 控制命令（新增）

```
qc3b <ttl_ms> <vmax_mv> <ibus_ma> <pmax_mw>   ttl 1..8000；vmax 8000..9500；ibus 1000..2500；pmax 10000..22000
qc3b off
qc3b-info   -> 非负整数：bit0..7 = (cur−base)/20 mV（饱和 255），bit8..15 = 最近 VBUS/50 mV，
               bit16..23 = 最近 IBUS/25 mA（上一轮没读或读数超过 3 s 时为 0），
               bit24..29 = 最近一次决定的原因码（见 ouc-control.h）
version     -> major × 10000 + minor × 100 + patch（0.2.0 = 200），有没有 QC3 B 钩子都回答
```
`off` 同时清空两种租约。`lease` 与 `qc3b` 互不影响。解析器同 v1：十进制、无前导零、单空格、超范围拒绝（`-EINVAL`），在内核里再钳一次。

**status 位**：`OUC_ST_QC3B_LEASE = 1<<6`，`OUC_ST_QC3B_ACTIVE = 1<<7`（`cur > base`）。其余位不变。

**原因码**（`qc3b-info` 高位）：0 无数据，1 未租约，2 非 B 类 / 非平台 QC，3 签名不符，4 通路未在调节，5 原厂本轮已调压，6 间隔未到，7 读数失败，8 升压，9 降压（电流/功率），10 降压（电池电压/电流），11 保持（已到上限），12 退回基准，13 实测 VBUS 与记录不符（不升）；0.2.1 起 11 不再出现，「保持」拆成 14 电压记录已到上限、15 充电器电流到上限、16 功率到上限、17 电池电流到上限、18 电池电压接近满充、19 充电器不跟随（本次插入不再升），另加 20 电压记录偏高、已按实测校正。6 也包括每步之后等一轮检查。

### 2.4 测试

- `tests/parse_test.c` 覆盖新命令的合法 / 非法形式和新上限。
- 新增主机侧决策函数单测：把升 / 降 / 退回的纯逻辑抽成 `static inline` 函数（`ouc-qc3b.h`），用 host gcc 跑表驱动用例：上限、功率、电池电压门槛、基准下限、间隔、gain 更新。

## 3. `oucd`

- 配置 v3 `boost` 增加：`qc3b`（默认 true）、`qc3b_vmax_mv`（8500 / 9000 / 9500，默认 9000，其他值钳到最近档）、`qc3b_ibus_ma`（1000–2500，默认 2300）。功率上限固定 20000 mW，不开放。
- 上限：`pd_in_ma` [500, 3000]（默认 3000），`qc2_in_ma` [500, 2000]（默认 1800），`pd_chg_ma` / `qc2_chg_ma` [500, 4000]（默认 4000），`qc3_in_ma` 不变。`limits.boost` 同步，含 `qc3b_vmax_mv: [8500, 9000, 9500]`（档位列表）和 `qc3b_ibus_ma: [1000, 2500]`。
- 温控 Buck 投票的上限必须 ≥ 新的充电上限，不能因为投票最大值仍是 3600 把提升吃掉（检查 controller 的 Buck 档）。
- 资格：协议 `Qc3b`、通路电荷泵、非小米、`boost.enabled && boost.qc3b`、控制器状态不在 Guard / Fallback / Bypass / Stock / Disabled、电池 ≥ 15 ℃（同 v0.1 低温规则）、VBUS 塌陷冷却未触发。满足时每 4 s 续 `qc3b 8000 <vmax> <ibus> 20000`，离开资格发一次 `qc3b off`；退出和 restore 时 `off`。
- 命令白名单：精确允许 `qc3b 8000 <8500|9000|9500> <1000..2500> 20000`、`qc3b off`、`qc3b-info`；`lease` 的数值上限同步新常量。
- 状态：`status.kpm.qc3b = {lease, active, delta_mv, vbus_mv, ibus_ma, reason}`（`qc3b-info` 解码，原因码转中文）。事件：开始 / 停止辅助升压各一条。
- 配置迁移：v3 文件缺新字段时取默认值，不提升版本号。

## 4. WebUI

快充提升卡片新增「QC3 B 类升压」：开关、电压上限三档分段（8.5 / 9.0 / 9.5 V）、充电器电流上限滑块（1.0–2.5 A）、实时一行（当前抬高多少 mV、VBUS、IBUS、原因）。PD 一行说明「固定 9 V；12 V 及以上会触发本机过压保护，不提供」。各协议电流滑块范围随 `limits.boost` 自动更新。

## 5. 上机验证

1. 插 QC3 B 类充电器前打开驱动日志：读 `/sys/class/xm_power/charge_log/dump_log_buff`，确认原厂是否发出过升压脉冲（「QC3 D plus pluse sent」）以及 VBUS 是否不变，记录原因（相对脉冲被忽略 / 门槛不满足）。
2. 开启辅助后：VBUS 每 2 s 升 200 mV 到 IBUS ≈ 2.3 A 或 9.0 V 封顶；功率 ≤ 20 W；温控投票照常；拔出后状态清空。
3. `ksud kpm control ouc off` 或停掉 `oucd`：8 s 内退回基准电压。
4. PD 9 V/3 A 充电器：输入电流应到 min(3000, PDO Imax)；QC2 充电器到 1800 不塌压。

### 5.1 第一次上机结果（v0.4.0，2026-12-05）

- 安装与启动：`oucd` 0.4.0 自己加载补丁 0.2.0（`version` = 200），Buck 与 QC3 B 两个钩子都装上，签名通过；v0.3 的提升上限自动升到新默认值；监护进程、看门狗、`oucd` 的 OOM 分数均为 −800。
- 小米原装充电器：原厂 `batterysecret` 在插入约 2 s 内完成认证（`adapter_svid` 2717，`verified` 1，`pd_verifed` 1，类型 10 → 12），随后走 4:1 电荷泵，VBUS ≈ 18.8 V，电量 79–82 % 时电池电流 5–7 A。认证不需要额外的服务。
- QC3 B 类充电器（电量 78–79 %）：VBUS 停在 8.53–8.56 V，IBUS 0.27–0.40 A，电池 4.26 V、电流仅约 0.35 A。2:1 电荷泵的输出约为 VBUS 的一半，与电池电压几乎相等，没有电流余量，正是辅助升压要处理的情况。补丁拿到租约、读数正常，但 5 分钟内一直是原因码 11（保持），没有升过一步，现有信息看不出是哪一项上限。
- 后续：补丁 0.2.1 把「保持」拆成 14–19 六个原因码，并在 dmesg 里按原因变化（至多 2 s 一行、租约期间 30 s 一次心跳）打印 `cur_adp_volt`、基准、上限、实测 VBUS / IBUS / IBAT、电池电流上限的各个来源、VBAT、fv、Δfv；判断逻辑和阈值不变。`oucd` 在电荷泵通路改从 `cp_master/ibus` 读输入电流（`usb/current_now` 在电荷泵通路恒为 0）。
- 同一版里加了「记录偏高时先校正」（§2.2、原因码 20）。原厂打开通路时按 2·VBAT + 偏移设记录，之后的相对脉冲不更新它，这是一直「保持」最可能的原因；为少测一轮，校正与诊断一起上机，只在补丁还没升压时、连续两轮实测低于记录 300 mV 以上才做，且只往下校正。另外最后一步允许正好落在上限上（§2.2 升压规则）：记录 8820、上限 9000 时原来一步都不能升，这与上机现象同样吻合。
