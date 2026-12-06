# 充电记录（oucd 0.4，`charge_log.rs`）

日期：2026-12-06。目的：日常用各种充电器充电时，每次自动留一份详细记录，积累一段时间后拿回电脑分析，按充电器调整策略。对系统只读：sysfs、procfs、`/dev/kmsg` 只读，只写自己的目录。

## 1. 一次充电 = 一份记录

- 插上充电器（`charger.online`）开始。拔掉后 10 s 内重新上线（接触不良、充电器保护重启）仍算同一次；离线满 10 s 结束。
- 守护进程退出（重启手机、停用模块）时把当前这份收尾保存。崩溃留下的未收尾文件，下次启动时补做摘要并压缩，标记 `incomplete`。

## 2. 文件

目录 `/data/adb/ouc/sessions/`（0700，文件 0600，root）。卸载模块时随 `/data/adb/ouc` 一起删除，更新模块时保留。

| 文件 | 内容 |
|---|---|
| `<本地开始时间 YYYYmmdd-HHMMSS>_<协议>.csv` | 每秒一行，充电中每 15 s 追加一次。插入 15 s 后才建文件，以那时的协议命名 |
| `<同名>.kmsg.txt` | 内核日志里含 `ouc:`、`stop charge`、`exit quick charge`、`regulation total_err` 的行，前缀为内核时间和墙钟时间；每份最多 4 MB，超出记一行说明后丢弃 |
| `<id>.csv.gz`、`<id>.kmsg.txt.gz` | 收尾后压缩（flate2 纯 Rust 后端），删除明文 |
| `index.jsonl` | 每份记录一行摘要（§4） |
| `state.json` | 守护进程当前状态（正在记录哪份、内核日志能否读、空间是否不足），供 `ctl sessions` 读 |

明文 `.csv` 还在，就表示这份没收尾。

## 3. CSV 列

首行为列名，读不到的值留空，布尔为 0/1，文本里的逗号换成分号。前半部分和 `status.json` 同单位，最后 23 列是内核原始文本（和 `tools/chglog.sh` 读的节点相同）。

- 时间：`ts`（墙钟，0.1 s）、`uptime`、`online`
- 电池：`soc`、`vbat_mv`、`ibat_ma`（充电为正）、`batt_mw`、`batt_c`、`batt_status`
- 温度：`chg_c`、`conn_c`、`skin_c`，四个传感器的预测值 `*_pred_c`
- 控制：`state`、`limiter`、`target_ma`、`applied_ma`、`max_ma`、`stock_ma`、`stock_level`、`envelope_ma`
- 场景：`scene`、`screen`、`game`、`cooler`
- 充电器：`proto`、`label`、`path`、`vbus_mv`、`ibus_ma`、`charger_mw`、`pump_ma`（电荷泵 IBUS）
- KPM 租约：`lease`、`mask`、`pd_in`、`pd_chg`、`qc2_in`、`qc2_chg`、`qc3_in`
- QC3 B：`qc3b_lease`、`qc3b_active`、`qc3b_delta_mv`、`qc3b_vbus_mv`、`qc3b_ibus_ma`、`qc3b_code`（补丁原因码）、`qc3b_exited`
- 原始节点：`usb_icl`、`real_type`、`pd_verified`、`adapter_id`、`power_max`、`cp_mode`、`cp_vbus`、`cp_ibus`、`cp_vusb`、`cp_tdie`、`fg_vbatt`、`fg_ibatt`、`fg_temp`、`wired_chg_curr`、`iin_limit`、`ichg_limit`、`power_limit`、`input_suspend`、`rsoc`、`rm`、`conn_therm`、`conn_therm2`、`quiet_therm`（热区按类型名查找）

## 4. 摘要（`index.jsonl` 一行）

`id`、`start_ts`、`end_ts`、`duration_s`、`label`（出现最多的充电器名）、`protos`、`real_types`、`soc_start`、`soc_end`、`mah_in` / `mwh_in`（充电电流为正时积分，单行间隔最多计 10 s）、`avg_mw`、`max_mw`、`max_batt_c` / `max_chg_c` / `max_conn_c` / `max_skin_c`、`state_s`（各控制状态的秒数）、`boost_s`（有 KPM 租约的秒数）、`qc3b`（`raised` / `exited` / `trigger`，没用过 QC3 B 时为 `null`）、`events`（这次充电期间的 oucd 事件，最多 100 条）、`files`（`csv`、`kmsg`、`bytes`、`rows`）、`end`（`unplug` / `stop` / `disabled` / `low_space` / `recovered`）、`incomplete`、`kmsg_dropped`、`low_space`。

## 5. 容量和空间

- `log.max_mb`：默认 2048，范围 64–4096（WebUI 提供 256 MB / 512 MB / 1 GB / 2 GB）。启动时、每次收尾后、记录中每 10 分钟检查一次：目录总大小（含正在写的文件）超过上限，就从最早的整份记录开始删，删到上限的 90 %，正在写的那份不删。按每秒一行估算，1 小时约 0.2 MB（压缩后），2 GB 能存几千小时。
- `/data` 剩余空间不足 1 GiB 时不开始新记录，正在写的那份收尾（`low_space`），记一条事件；恢复到 1.5 GiB 以上再继续。
- `log.enabled=0`：当前这份收尾，之后不再记录，已有文件保留到清空为止。
- 写文件出错：这份不再记录、记一条事件，控制循环不受影响。

## 6. 接口

- `oucd ctl sessions [N]`（默认 20，最多 200）：`{"ok":true,"enabled","max_mb","used_bytes","free_bytes","count","low_space","kmsg","active":{"id","start_ts","rows","label"}|null,"sessions":[摘要，新的在前]}`。`active` 只在 `state.json` 的 pid 和正在运行的守护进程一致时给出。
- `oucd ctl sessions clear`：删除所有已收尾的记录和 `index.jsonl`，正在写的那份保留。返回 `{"ok":true,"deleted":n}`。
- `status.log`：`{"enabled","active","used_bytes","count","low_space"}`。
- WebUI「日志」页的「充电记录」卡片：开关、占用空间 / 上限、上限选择、最近的记录列表（充电器、电量变化、时长、充入电量、平均功率、电池最高温度、QC3 B 升压 / 安全退出原因），点开看各温度最高值、状态时长、事件；清空需要再点一次确认。旧版 `oucd` 没有这个命令时卡片隐藏。

## 7. 拿回来分析

```sh
adb shell su -c "tar -C /data/adb/ouc -czf /data/local/tmp/ouc/sessions.tgz sessions"
adb pull /data/local/tmp/ouc/sessions.tgz
```

先按 `index.jsonl` 汇总各充电器（协议、实际类型、平均 / 峰值功率、各温度最高值、限制因素占比、QC3 B 升压和退出原因），再对感兴趣的几份解压 CSV 看曲线。原始记录只留在本地，不进仓库。
