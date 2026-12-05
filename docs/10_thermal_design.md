# OUC 0.2：智能充电温控 —— 设计

> 状态：设计稿（2026-12-04）。手机未连接期间，依据 MCA 源码、阶段 0 采集的原厂配置（已在电脑上解密）和参考项目完成；标「待实测」的地方等手机插回后用 `tools/recon/thermal_recon.sh` 确认。
>
> 分工：Claude 负责规划、审核、前端（WebUI）和总体决策；Codex 负责后端（Rust 守护进程 `oucd`、配置补丁器、模块脚本、CI）。

## 1. 目标

在 onyx（crDroid 13.1，原厂 vendor/odm，`mi_thermald` 仍在运行）上，用**动态闭环**取代 `mi_thermald` 过于保守的充电限流，在温度可控的前提下尽量提高持续充电功率：

- 综合电池、充电芯片、USB 接口、机身温度、温升速率和电量调节电流，不来回跳；
- 区分息屏、亮屏、游戏、外置散热器四种场景；
- 覆盖 MiPPS、PPS、PD、QC（本机分电荷泵和 Buck 两条通路）；
- 提供驱动能做到的「旁路供电」（第 8 节说明它和真旁路的区别）；
- Rust 守护进程 + Root 模块 + WebUI：实时监控、曲线、调参、保存配置、异常自动回滚。

## 2. 瓶颈在哪里（依据：原厂配置 + MCA 源码）

### 2.1 mi_thermald 怎么限充电

`/odm/etc/thermal-*.conf` 用 AES-128-CBC 加密，本机用的是 key = IV = `thermalopenssl.h`（103 个文件），`thermal-chg-only.conf` 是明文；`thermal-boost.conf`、`thermal-region-map.conf` 两把已知 key 都解不开，本项目不碰。

每个场景文件里有两段管充电，**传感器都是 `VIRTUAL-SENSOR0`**：

| 段 | 算法 | 写到哪里（`/vendor/etc/thermald-devices.conf`） | 作用 |
|---|---|---|---|
| `*MONITOR-BAT` | 阶梯 | `battery` 冷却设备 → `cooling_device37/cur_state` → MCA `wired_ctrl_limit` 档位 0–15 | 按档位查设备树表，限电荷泵电池电流和 Buck 输入/充电电流 |
| `*SIC-BAT` | PI 闭环（ks/ki/kc） | `thermal_fcc_override` → `charger_thermal/wired_chg_curr`（µA） | 把机身温度调到目标值，输出电池电流上限 |

`VIRTUAL-SENSOR0` 是机身表面温度估算：电池、两路 PA、quiet、充电芯片、Wi-Fi、CPU 七个热敏电阻加权（权重 124/567/−381/807/−86/241/−358，补偿 +1.472 ℃）。它算出来的值就是只读节点 `thermal_message/board_sensor_temp`。

亮屏通用场景（`thermal-normal.conf`）的 SIC：

| 机身温度 ≥ | 31.8 | 34.6 | 38.5 | 39.8 | 44.5 | 45 | 46 |
|---|---|---|---|---|---|---|---|
| PI 目标 | 32 ℃ | 36.5 ℃ | 39 ℃ | 40.8 ℃ | 固定 | 固定 | 固定 |
| 电流范围（mA） | ≤ 10600 | 5000–10000 | 5000–8000 | 2500–5000 | 2000 | 1000 | 600 |

同文件的 MONITOR-BAT 从机身 34 ℃ 就开始降档。

### 2.2 结论

1. **限流依据只有机身估算温度**，目标从 32 ℃ 起。它是「拿在手里舒不舒服」的标准，不是电池或硬件的安全标准。息屏放桌上充电，同样按 32–40 ℃ 的机身目标压电流。
2. **电池温度、USB 接口温度、充电芯片温度都不参与 mi_thermald 的充电决策**。这几项由驱动保护兜底（第 4 节），但不会反过来「允许」更快。
3. 场景只按 `sconfig` 切换配置文件；crDroid 没有 Joyose/PowerKeeper，谁在写 `sconfig` 待实测（阶段 0 采集时是 19 = `thermal-mgame.conf`，当时装着 onyxcharge）。
4. MCA 驱动本身没有亮屏/游戏区分，温控表只有一张。

所以「保守」主要来自 mi_thermald 的机身温度曲线，而不是驱动或硬件额定。电荷泵通路额定 13.5 A（档位 1）到 15.6 A（4:1），JEITA 在 15–48 ℃ 电池温度内允许 8.6 A（Buck）/ 15.6 A（FFC），这些都远高于 mi_thermald 亮屏时给的 2–5 A。

## 3. 安全边界（由 Claude 制定，代码强制执行）

用户已明确：本项目不沿用 OUC v0.1 任务书的红线，由 Claude 决定。以下是本项目的硬边界，WebUI 不提供绕过选项：

1. **不伪造任何温度**：不写 `board_sensor_temp`、`temp_state`、`smart_charge/board_temp`、`connector_temp_*`、`thermal_zone*/temp`、`power_supply/*/temp`；不改 `VIRTUAL-SENSOR*`、`MONITOR-SENSOR*`、BCL 段；不 bind mount 假文件。
2. **不碰驱动保护**：JEITA、接口防烧（anti-burn）、VBAT OVP、电荷泵 1500 mA 退出、PPS PTF、`pmic_inductor`、进水检测、截止电压/电流、FFC/阶梯表、电量计一律不动。禁止写：`wired_thermal_remove`、`debug_ctrl`、`fake_*`、`pd_verifed`、`shipmode_count_reset`、`mos_ctrl`、`lpd_*`、`ovpgate`、`fsw`。投票客户端名不得含 `MTBF` / `mtbf` / `shell`（会触发强制覆盖）。不写负数。
3. **不突破硬件额定**：OUC 自己的投票只能**压低**电流（MIN 投票），上限由驱动、设备树和 mi_thermald 决定。兜底曲线里最大电流不超过原厂同场景的最大值。
4. **分层兜底**：硬件 / 驱动保护（不动）→ mi_thermald + OUC 兜底曲线（自身安全）→ `oucd` 闭环（只降不升）。任何一层失效，下一层仍然有效。
5. **硬温度上限**：任一传感器超过硬上限，`oucd` 把投票压到最低档，并撤掉兜底曲线让原厂曲线接管；温度回落到上限减 3 ℃ 才恢复。硬上限用户只能调低。
6. **不删、不锁原厂文件**：不 `rm -rf` / `chattr +i` `/data/vendor/thermal`；只增删自己写入并登记过的文件，登记里带 sha256，删除前比对。

## 4. 本机驱动事实（MCA 源码，路径相对 `drivers/power/supply/mca`）

`XC` = `/sys/class/xm_power/charger`（指向 `soc:mca_*` 的符号链接）。

### 4.1 可用的执行器

| 节点 | 格式 | 效果 | 只降？ | 用途 |
|---|---|---|---|---|
| `XC/charge_interface/ichg_limit` | `ouc buck <mA>` | Buck 充电电流 MIN 投票；0 = 撤销 | 是 | Buck 通路闭环 |
| `XC/charge_interface/ichg_limit` | `ouc quick <S>#<M>` | 电荷泵电池电流 MIN 投票（经 `if_ops` 进入所有 div 投票） | 是 | 电荷泵通路闭环。**永不写 0**（会撤掉所有客户端的快充限流）；撤销写 `22000#22000`；不写 ≤ 1500（会强制切 Buck，且进出无回差） |
| `XC/charge_interface/charge_enable` | `ouc all <0/1>` | 关充电、保持输入（最接近旁路） | — | 旁路供电；跨插拔保留，必须由 OUC 主动撤销 |
| `XC/charger_thermal/wired_ctrl_limit`、`wired_chg_curr` | 单变量 | 最后写的生效，会和 mi_thermald 互相覆盖，还能抬高电流 | 否 | **OUC 不写**，由 mi_thermald 按兜底曲线写 |

`charge_interface` 的投票按客户端名分槽（每个投票 32 槽、不回收），OUC 固定只用客户端名 `ouc`。格式和类型名以 `mca_common/mca_charge_interface.c:57-77, 288-302, 376` 为准。

### 4.2 无效节点（不用）

`usb/input_current_limit`（仅欧版）、`battery/constant_charge_current`、`battery/charge_control_limit`、`power_limit`、`quick_charge/current_limit` 写了都不起作用。`input_suspend` 是断输入、电池放电，不是旁路，只作紧急用途（OUC 不用）。

### 4.3 保护（保持原样）

- JEITA（电量计温度，3 s 轮询）：15–48 ℃ 全电流（Buck 8.6 A / FFC 15.6 A），48–55 ℃ 降到约 3.6 A、浮充 4.1 V，≥ 55 ℃ 停充。电荷泵另有按电池温度的 `temp_para` 表。
- 接口防烧（`mca_connector_antiburn.ko`，1 s 轮询）：接口 ≥ 65 ℃，或 ≥ 60 ℃ 且机身 ≤ 50 ℃，或 ≥ 35 ℃ 且升温 ≥ 4 ℃/s 时切断 VBUS；拔线且 < 55 ℃ 才恢复。设备树覆盖值待实测。
- 电荷泵 die 温度只有 SC8581 硬件保护；`cp_master/tdie` 只读，空闲时为 0。

### 4.4 温度输入

| 输入 | 来源 | 说明 |
|---|---|---|
| 电池 | `power_supply/battery/temp`（0.1 ℃） | 电量计温度，JEITA 用的就是它 |
| 充电芯片 | `charger_therm` 热区；电荷泵工作时加 `cp_master/tdie`（0 视为无效） | 取有效值中较高者 |
| USB 接口 | `conn_therm`、`conn_therm2` 热区 | 取较高者 |
| 机身 | `thermal_message/board_sensor_temp`（只读） | 与 mi_thermald 用的是同一个值 |
| 电量 | `power_supply/battery/capacity` | |

`batt_therm`（阶段 0 读到比电量计高 5.6 ℃）只在诊断里显示，不参与控制（位置待实测）。

## 5. 分层架构

```
L0  硬件 / 驱动保护：JEITA、接口防烧、OVP/OCP、电荷泵保护 ……          （不动）
L1  mi_thermald + OUC 兜底曲线：只改 *MONITOR-BAT / *SIC-BAT 两段数值   （守护进程挂了也安全）
L2  oucd 闭环：多温度 + 预测 + 场景，经 ichg_limit 投「只降不升」的票   （上限永远 ≤ L1）
```

- **为什么不直接写 `wired_chg_curr` / `wired_ctrl_limit`**：它们是单变量，最后写的生效。和 mi_thermald 抢写会来回跳；守护进程一死，留下的值可能比原厂还高。
- **为什么要改 mi_thermald 配置**：OUC 的投票只能压低。要比原厂快，必须先把 mi_thermald 的上限放宽，这就是 L1 兜底曲线。
- **L1 自身安全**：兜底曲线仍是 mi_thermald 自己的 PI + 阶梯，只是把开始限流的机身温度后移；最后几级（1000 / 600 mA）只比原厂晚 0.5–1.5 ℃。没有 `oucd` 时，手机照样按机身温度降流，电池和接口另有驱动保护。

## 6. L1：兜底曲线（mi_thermald 覆盖配置）

### 6.1 写入方式

- 覆盖目录 `/data/vendor/thermal/config/`，mi_thermald 先找这里再找 `/odm/etc`。
- 处理对象：`/odm/etc/thermal-*.conf` 中**含有 `device battery` 或 `device thermal_fcc_override` 段**的文件。以原厂文件为底，只替换这两类段里的 `trig` / `clr` / `target`，SIC 段另替换 `max` / `min`；其余字节原样保留。
- **schema 门控**：段内键集合必须与预期一致（`algo_type`、`sensor`=`VIRTUAL-SENSOR0`、`device`、`polling`、`trig`、`clr`、`target`，SIC 另有 `proportion`、`ks`、`ki`、`kc`、`max`、`min`），各数组长度一致，否则跳过该文件并记事件。
- 原厂文件是密文就用同一把 key 加密写回，是明文就写明文。写完立刻解密回读、逐字节比对。
- 属主、权限、SELinux 标签从目录复制（预期 `root:system 0644 u:object_r:thermal_data_file:s0`，待实测）。
- 已有的同名文件（其他模块留下的）先备份到 `/data/adb/ouc/backup/thermal_config/`，并在事件和 WebUI 里提示。
- 登记 `/data/adb/ouc/thermal_installed.list`：文件名、sha256、原厂来源 sha256、写入时间。
- 生效：`setprop ctl.restart mi_thermald`（服务名以 `init.mi_thermald.rc` 为准）。重启后 40 s 内读 `/data/vendor/thermal/decrypt.txt`，确认其中的 SIC 段已是 OUC 数值；不是就整体回滚。真机实测（2026-12-04）：`decrypt.txt` 是 mi_thermald 最后一次解密的文件。启动后约 0.6 s 和 30 s、以及覆盖目录里文件变化时（会立即重新加载，无需重启）写的是基础文件 thermal-normal.conf；只有切换 sconfig 时才是场景文件。所以它通常看不到当前场景自己的 SIC 段（如 `MGAME-SIC-BAT`），校验看任一已安装文件的 OUC 阈值即可（各文件走同一个加载路径），`oucd` 退到「只降」模式（相当于原厂上限 + OUC 压低）。

### 6.2 兜底曲线数值（初值，待实测微调）

阶梯段 `target` 统一写成**两位相同的 XXYY**（如 `808`），这样不管 mi_thermald 把哪两位当有线档位，结果都一样（原厂 mgame 场景就是这种写法）。避开 13 档（1500 mA，正好是电荷泵进出门限）。

**通用（非游戏场景）**

```
SIC-BAT      trig   15000 38000 40500 42500 44000 45500 46000 46500
             clr    14000 37000 40000 42000 43500 45000 45500 46000
             target     0 40000 42000 43500 44500 45500 46000 46500
             max    15600 15600 13500 10000  6000  3000  1000   600
             min    15600 15600  6000  5000  2500  2000  1000   600
MONITOR-BAT  trig   41000 43000 44500 45500 46500
             clr    39500 42000 43500 44500 45500
             target   303   505   808  1212  1515
```

**游戏类场景**（文件名含 `game`、`yuanshen`、`xingtie`、`highfps`、`jkchess`、`winplay`）：上表所有温度再减 1.5 ℃。

对比原厂亮屏：原厂从 31.8 ℃ 开始 PI 限流、34 ℃ 开始降档；兜底曲线从 38 ℃ 开始 PI、41 ℃ 开始降档，机身 46.5 ℃ 时同样只给 600 mA（原厂 46 ℃）。SIC 的 ks/ki/kc、`proportion`、`polling` 沿用原厂该段的值不改。

## 7. L2：`oucd` 闭环

### 7.1 每秒一轮

1. 读传感器（读失败的记为缺失），对温度做 EMA 滤波（α = 0.3）。
2. 最近 60 s 最小二乘求升温速率 `r_i`（℃/s）。
3. 预测 `P_i = T_i + τ_i · r_i`，τ：电池 90 s、机身 60 s、芯片 30 s、接口 30 s；负速率最多让预测低 1 ℃（防止降温时过早加流）。
4. 场景目标 `S_i`（第 9 节配置）；「均衡」模式全部 −2 ℃；电量 ≥ `soc_taper.start` 时电池目标再减 `soc_taper.delta_c`。
5. 余量 `e_i = S_i − P_i`，取最小者 `e` 和对应的「限制因素」。
6. 增量 PI 算目标电流 `u`（mA）：`Δu = Kp·(e − e_prev) + Ki·e·dt`，Kp = 400 mA/℃，Ki = 15 mA/(℃·s)。
   - |e| < 0.3 ℃：保持，不积分。
   - 升流每 5 s 最多 +300 mA，且距上次降流 ≥ 10 s；降流不限速、立即执行。
   - `u` 夹在 `[u_min, u_max]`，饱和时不再积分（抗积分饱和）。
7. 下发：`u` 与上次下发值相差 ≥ 200 mA（降流 ≥ 100 mA）才写；另外每 30 s 重写一次，插拔后立即重写。

### 7.2 通路与上下限

| 充电器（`real_type` 等判定，沿用 v0.1 逻辑） | 通路 | 投票 | `u_min` | `u_max` |
|---|---|---|---|---|
| MiPPS、PPS、QC3 B 类、QC3.5 | 电荷泵 | `ouc quick u#u` | 2000 | min(场景最大电流, 13500) |
| PD 固定档、QC3 A 类、QC2、DCP | Buck | `ouc buck u` | 500 | min(场景最大电流, 3600) |
| SDP / CDP / 未知 | Buck | 不投票 | — | — |

电荷泵通路想要低于 2000 mA 时保持 2000，由 L1 和驱动继续往下压，避免在 1500 门限附近来回切换通路。

### 7.3 状态机

| 状态 | 条件 | 动作 |
|---|---|---|
| `idle` | 未接充电器或已充满 | 撤销投票（`buck 0`、`quick 22000#22000`、`charge_enable 1`），积分清零 |
| `full` | `u` 顶到 `u_max` | 正常投票（等于不额外限制） |
| `regulating` / `holding` | 余量小 / 在死区内 | 正常闭环 |
| `bypass` | 第 8 节条件满足 | `ouc all 0` |
| `guard` | 任一传感器 ≥ 硬上限 | 投 `u_min`，撤掉 L1 覆盖、重启 mi_thermald 回到原厂曲线；全部回落到上限 −3 ℃ 后恢复 |
| `fallback` | 电池温度缺失，或其他两个以上传感器缺失 | 电荷泵投 5000 / Buck 投 1500 并保持，WebUI 显示原因 |
| `stock` | 用户选「原厂」或执行恢复原厂 | 撤销投票、撤掉 L1，只监控 |

插上充电器时，如果所有余量 ≥ 3 ℃，从 `u_max` 开始（等于让 L1 决定）；否则从实测电流开始，避免冲击。

### 7.4 场景识别

| 场景 | 判定 |
|---|---|
| 息屏 / 亮屏 | 按顺序取第一个可读来源：背光 `brightness`（> 0 为亮）、DRM `dpms`、`thermal_message/screen_state`。待实测哪个在 crDroid 上可靠 |
| 游戏 | `/dev/cpuset/top-app/cgroup.procs` 中的进程包名在 `game_apps` 列表里，连续 3 轮一致才切换；只在亮屏时成立 |
| 散热器 | 手动「开 / 关 / 自动」。自动（实验性）：电流 ≥ 5 A 且稳定时，机身温度 60 s 内持续以 ≤ −0.8 ℃/min 下降判定为接上散热器；机身温度持续上升 ≥ 0.5 ℃/min 60 s 或拔线后取消 |

优先级：散热器 > 游戏 > 亮屏 > 息屏。

## 8. 旁路供电

MCA 没有真正的有线旁路：`smart_bypass` 只是一个限流器，而且本机设备树没开。可用的是**关充电、保持输入**：

- 写 `XC/charge_interface/charge_enable` = `ouc all 0`。驱动通过 glink 让 ADSP 停止给电池充电，输入保持原来的输入限流；PPS 充电器会停掉电荷泵、退回 9 V 固定档。
- 系统负载低于「输入限流 × VBUS」（PD 9 V 约 1.6 A ≈ 14 W）时，电池电流约为 0；超过时由电池补足。这部分在 ADSP 固件里，**实测前不承诺效果**。
- JEITA、OVP、接口防烧仍然有效。
- 默认条件：游戏场景、电量 ≥ 20 %、用户已启用。离开游戏、拔线、触发硬上限、守护进程退出、模块停用或卸载时，一律写回 `ouc all 1`。
- WebUI 实测电池电流显示在旁路卡片里，用户能看到电池是否还在放电。

## 9. 配置与接口（WebUI ↔ 后端契约）

### 9.1 文件

| 路径 | 内容 |
|---|---|
| `/data/adb/ouc/config.json` | 用户配置（持久） |
| `/dev/ouc/status.json` | 每秒刷新的状态（tmpfs，原子替换）；`/dev/ouc` 不可用时退到 `/data/adb/ouc/run/` |
| `/dev/ouc/history.csv` | 最近 1800 秒的环形历史 |
| `/data/adb/ouc/events.log` | 事件（最多 500 行，只在状态变化时写） |
| `/data/adb/ouc/thermal_installed.list` | 覆盖文件登记 |

### 9.2 `config.json`

```json
{
  "v": 2,
  "mode": "smart",
  "profiles": {
    "screen_off": { "batt": 42, "skin": 44, "conn": 46, "chg": 52, "max_ma": 13500 },
    "screen_on":  { "batt": 40, "skin": 41, "conn": 45, "chg": 50, "max_ma": 13500 },
    "game":       { "batt": 38, "skin": 40, "conn": 44, "chg": 48, "max_ma": 8000 },
    "cooler":     { "batt": 41, "skin": 43, "conn": 46, "chg": 52, "max_ma": 13500 }
  },
  "hard": { "batt": 46, "skin": 46, "conn": 52, "chg": 60 },
  "soc_taper": { "start": 85, "delta_c": 2 },
  "game_apps": ["com.miHoYo.Yuanshen", "com.tencent.tmgp.sgame"],
  "cooler": "auto",
  "bypass": { "enabled": false, "only_game": true, "soc_min": 20 }
}
```

允许范围（后端强制夹紧，WebUI 滑块用同一组数）：

| 项 | 范围 |
|---|---|
| `profiles.*.batt` | 34–44 |
| `profiles.*.skin` | 36–46 |
| `profiles.*.conn` | 38–50 |
| `profiles.*.chg` | 40–56 |
| `profiles.*.max_ma` | 1000–13500 |
| `hard.batt` / `hard.skin` / `hard.conn` / `hard.chg` | 40–46 / 40–46 / 42–52 / 45–60（默认就是上限，只能调低） |
| `soc_taper.start` / `delta_c` | 70–100 / 0–5 |
| `bypass.soc_min` | 10–80 |

`mode`：`smart`（智能）、`balanced`（均衡，所有目标 −2 ℃）、`stock`（原厂，只监控）。v0.1 的 Buck 提升（KPM）保持原样：设置仍用 `ouc-ctl.sh set pd|qc2|qc3|tier …`，由原有 shell 守护进程执行；`oucd` 只读取它的缓存状态放进 `status.kpm`。

### 9.3 命令（全部输出一行 JSON，失败时 `{"ok":false,"error":"中文原因"}` 且退出码非 0）

| 命令 | 输出 |
|---|---|
| `oucd ctl status` | 第 9.4 节的状态；守护进程未运行或状态超过 15 s 未刷新时 `daemon.state` = `stopped`（v0.4 起未插充电器时每 5 s 刷新一次） |
| `oucd ctl summary` | 纯文本（例外，不是 JSON），模块操作按钮显示的两到三行：`智能温控 <状态> · 输入功率 <N mW|—> · 限制因素 <…|—>`、`快充提升 <正在提升|未提升> · <原因>`，QC3 B 升压时再加一行 |
| `oucd ctl history [n]` | CSV（例外，不是 JSON），表头 `ts,soc,ibat_ma,vbat_mv,power_mw,target_ma,stock_ma,batt_c,conn_c,chg_c,skin_c,scene,state` |
| `oucd ctl events [n]` | `[{"ts","level":"info|warn|guard|error","code","msg"}]`，旧的在前 |
| `oucd ctl config get` | `{"ok":true,"config":{…},"limits":{…},"defaults":{…}}` |
| `oucd ctl config set k=v [k=v …]` | 点分路径，如 `profiles.screen_on.batt=40.5`、`game_apps=a,b`、`bypass.enabled=1`；全部校验通过才写入；返回新 config |
| `oucd ctl config reset` | 恢复默认 |
| `oucd ctl mode smart|balanced|stock` | |
| `oucd ctl cooler on|off|auto` | |
| `oucd ctl bypass on|off` | |
| `oucd ctl envelope` | `{"ok":true,"sensor":"…","scene_file":"…","stock":[[℃,mA],…],"ouc":[[℃,mA],…]}`：当前场景原厂与兜底曲线的阶梯（SIC 的 `max` 与阶梯档位电流取小） |
| `oucd ctl restore` | 切到 `stock` 并立即撤销一切 |
| `oucd ctl diag` | 把诊断信息写到 `/sdcard/Download/ouc-diag-<时间>.txt`，返回路径 |

守护进程每轮检查 `config.json` 的修改时间，变化即重新加载，不需要信号。

### 9.4 `status.json`

```json
{
  "v": 2, "ts": 1764800000,
  "daemon": { "state": "running", "pid": 1234, "version": "0.2.0", "uptime_s": 600 },
  "mode": "smart",
  "state": "regulating",
  "reason": "电池 40.6 ℃，目标 41 ℃，按预测温度调节电流",
  "charger": { "online": true, "proto": "mipps", "label": "小米 MiPPS", "path": "cp",
               "vbus_mv": 9100, "ibus_ma": 2300, "power_mw": 20930 },
  "battery": { "soc": 56, "temp_c": 38.2, "vbat_mv": 4120, "ibat_ma": 5200,
               "power_mw": 21420, "status": "charging" },
  "sensors": [
    { "id": "batt", "label": "电池", "c": 38.2, "set": 41.0, "hard": 46.0,
      "rate": 0.6, "pred": 39.1, "ok": true }
  ],
  "scene": { "active": "screen_on", "screen": true, "top_pkg": "com.android.launcher3",
             "game": false, "cooler": "auto", "cooler_detected": false, "sconfig": 0 },
  "control": { "target_ma": 6000, "applied_ma": 6000, "max_ma": 13500, "min_ma": 2000,
               "limiter": "batt", "headroom_c": 1.8, "stock_level": 8, "stock_ma": 4000,
               "envelope_ma": 9000, "since_change_s": 12 },
  "bypass": { "supported": true, "enabled": false, "active": false, "reason": "…" },
  "guard": { "tripped": false, "sensor": null },
  "overrides": { "state": "verified", "files": 98, "key": 0, "checked_ts": 1764799990 },
  "kpm": { "enabled": true, "loaded": true, "sig_ok": true, "hooked": true,
           "version": 200, "outdated": false, "lease": true,
           "values": { "pd_in": 3000, "pd_chg": 4000, "qc2_in": 1800, "qc2_chg": 4000, "qc3_in": 2000 },
           "reason": "已提升 PD 固定档：输入 3000 mA，充电 4000 mA",
           "qc3b": { "lease": false, "active": false, "delta_mv": null, "vbus_mv": null,
                     "ibus_ma": null, "reason": "当前充电器不是 QC3 B 类" } },
  "events_seq": 42
}
```

- `sensors[].id`：`batt` / `chg` / `conn` / `skin`；`rate` 单位 ℃/min；读不到时 `c` 为 `null`、`ok` 为 `false`。
- `charger.proto`：`mipps` `pps` `pd` `qc3b` `qc35` `qc3a` `qc2` `dcp` `sdp` `cdp` `unknown` `none`。
- `state`：`idle` `full` `regulating` `holding` `bypass` `guard` `fallback` `stock`。
- `control.limiter`：`batt` `chg` `conn` `skin` `soc` `max` `envelope` `none`。
- `control.stock_ma`：按当前机身温度在**原厂**曲线上查到的电流，供 WebUI 对比「原厂此刻会给多少」（估算）。
- `overrides.state`：`verified` `pending` `failed` `removed` `disabled`。
- `kpm`（v0.4）：`sig_ok` / `hooked` 在补丁未加载或本轮状态读取失败时为 `null`（先看 `loaded`）；`version` 是补丁 `version` 命令的原始整数（major × 10000 + minor × 100 + patch，0.2.0 = 200），未加载时为 `null`；`outdated` 为真表示加载的是旧补丁（版本低于 200 或不支持该命令），此时租约按旧上限、不发 QC3 B 命令，重启后加载新补丁。`qc3b` 各字段见 docs/13 §3，`delta_mv` 在升压开始于 `oucd` 启动之前时为 `null`。

## 10. 生命周期与回滚

| 情况 | 处理 |
|---|---|
| 开机 | `/data/adb/post-fs-data.d/ouc-thermal-guard.sh`（模块安装时放置，不依赖模块脚本是否运行）：模块目录不存在或有 `disable` / `remove` 标志时，删除登记过的覆盖文件、删除自身。之后 mi_thermald 按原厂启动 |
| 服务启动 | `service.sh` 等开机完成，启动监护进程（运行 `oucd run`）和看门狗。两者都经 `setsid` 脱离、移到根 cgroup、OOM 分数 −800（`oucd` 继承），后台清理不会结束它们（v0.3 起 KPM 租约也由 `oucd` 管理） |
| 守护进程异常退出 | 监护循环先执行 `oucd release`（撤销三类投票），再按 5 s、15 s、60 s 退避重启；10 分钟内退出 5 次则执行 `oucd restore` 并停止重启；看门狗每 30 s 检查：监护进程不在就重启它（放弃后不重启）；`oucd` 进程活着但状态时间戳连续 6 次检查（3 分钟清醒时间，深睡眠不计）不动，视为卡死，结束它交给监护循环按崩溃处理 |
| 管理器里停用 / 标记卸载 | `oucd` 每轮检查 `disable` / `remove` 标志：出现即撤投票、撤 L1、进入 `disabled`；标志消失后自动恢复 |
| 卸载 | `uninstall.sh`：`oucd restore`，先停看门狗再停监护进程，撤销并卸载内核补丁，删除覆盖文件、`post-fs-data.d` 脚本、`/data/adb/ouc` |
| 手动 | WebUI「恢复原厂」= `oucd ctl restore`；命令行 `oucd restore` |
| 最后手段 | SukiSU 安全模式（开机按音量下键）禁用所有模块；下次开机 `ouc-thermal-guard.sh` 清掉覆盖文件 |

`oucd release` 与 `oucd restore` 是幂等的，可以随时重复执行。

## 11. 测试计划

电脑端（CI）：

- 控制器：阶跃、斜坡、传感器缺失、硬上限进出、死区、升流限速、抗积分饱和、通路切换时的上下限。
- 配置补丁器：用合成的样例配置（不入库任何原厂文件）测 schema 门控、只改目标段、其他字节不变、明文/密文往返。
- 配置校验：越界夹紧、未知键拒绝、点分路径。
- 静态检查：禁止写入第 3 节列出的节点和客户端名。

手机端（插回后，Claude 执行）：

1. 运行 `thermal_recon.sh`：确认 `sconfig` 谁在写、背光/屏幕节点、`cooling_device37` 实际档位与 `target` 的对应关系、覆盖目录现状、`charge_interface` 节点权限与类型名。
2. 装模块不充电：覆盖文件写入、`decrypt.txt` 校验、`oucd ctl status` 各字段、停用/启用/卸载回滚。
3. 充电观察（有人看着）：MiPPS / PPS / PD / QC 各一次，记录功率与各温度曲线；旁路在游戏场景下实测电池电流。

## 12. 参考项目与许可证

| 项目 | 许可证 | 怎么用 |
|---|---|---|
| MiThermalScheduler | GPL-3.0 | 只借鉴思路（与本仓库 GPL-2.0-only 不兼容，不复制代码）：覆盖目录、标签复制、`decrypt.txt` 校验与回滚、多 key 试解密、`sconfig` 场景映射、前台应用去抖、停用标志即时恢复、开机清理脚本 |
| MiThermalTuner | GPL-3.0 | 只借鉴：配置格式说明、往返校验、`ctl.restart mi_thermald` 重载。不采用其 `temp_state` 写入和传感器权重修改 |
| mi_thermald-mod | 无许可证 | 不采用 |
| ChargeSpeedAdjuster | 无许可证 | 只借鉴：schema 门控补丁、往返校验、模块描述显示状态 |
| charge-turbo | AGPL-3.0 | 只借鉴：top-app cpuset 前台检测的思路。**不采用**其温度伪造、关闭 JEITA / 安全计时器、清空 `/data/vendor/thermal` |

公开事实（不受版权保护）：小米温控配置为 AES-128-CBC、PKCS#7、key = IV；已知两把 key（`thermalopenssl.h` 和另一把 16 字节 key），按试解密 + 明文可读性判断。

Rust 依赖只用 MIT 可选的库（`aes`、`cbc`、`serde`、`serde_json`），按 MIT 条款引入，与 GPL-2.0-only 兼容。
