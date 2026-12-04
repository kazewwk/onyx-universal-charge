# OUC 0.2 构建与审查记录

日期：2026-12-04。状态：CI 编译和测试通过，**尚未在手机上运行**。

## 1. 构建产物

CI 运行 47307503271（main，提交 19028b7）：

| 文件 | sha256 |
|---|---|
| `ouc-v0.2.0.zip` | `188527383af2be65331213c3b065658a83e6db23c9065e86dcca80b1b269e79b` |
| `ouc.kpm` | `1e90ffd0e3dd75f592aabbe6338887502d2d69d689cbcecf62b0af23c0510e45`（与 v0.1.2 / v0.1.3 相同，未改动） |

- `bin/oucd`：aarch64 PIE，约 635 KB，NDK `aarch64-linux-android31-clang` 链接。
- 测试：`cargo test` 35 项通过、无编译警告；shell 静态检查与 62 项策略场景通过（含 v0.1.3 新增的 16 项输入暂停场景）。

## 2. 后端审查结论

后端由 Codex 按 [10_thermal_design.md](10_thermal_design.md) 实现，审查重点和结论：

| 项 | 结论 |
|---|---|
| 写入白名单 | 所有写入经 `Sys::mutate`。投票只允许 `ouc buck 0/500–3600`、`ouc quick N#N`（N 为 2000–13500 或释放值 22000）、`ouc all 0/1`；写之前解析真实路径，必须是 `soc:mca_charge_interface` 下的节点（与采集结果一致）。文件写入限 `/data/adb/ouc`、`/dev/ouc`、覆盖目录和诊断文件。 |
| 只降不升 | 电荷泵通路不低于 2000 mA，Buck 通路不高于 3600 mA；释放用中性值，不写 0。 |
| 控制律 | 与设计一致：EMA + 60 s 斜率预测、增量 PI、死区、升流限速与降流后驻留、抗积分饱和。 |
| 硬上限 | 用原始读数判断，触发后投最低档并撤下兜底曲线；四路都回落 3 ℃ 才解除，任一路缺失不解除。 |
| L1 兜底曲线 | schema 门控、原样加密写回、先登记再写文件、回读校验、`decrypt.txt` 新鲜度校验、外部改动的文件不删只保留。 |
| 生命周期 | SIGTERM 时撤销投票；异常退出由监护脚本撤销投票并退避重启，10 分钟 5 次则恢复原厂；卸载先恢复再删数据。 |

审查后修改：

1. 当前场景的配置文件没有 SIC 充电段（如 phone、camera、navigation、highfps）时，原逻辑 10 秒后会判失败并撤回全部覆盖。现在改为等待切到有 SIC 段的场景；切过去后仍要求 mi_thermald 写出新的 `decrypt.txt`，10 秒内看不到 OUC 数值就回滚。
2. 只在 `init.svc.mi_thermald=running` 时重启 mi_thermald。避免卸载脚本在开机早期（post-fs-data）把它提前拉起；`getprop` 失败时照常重启。
3. 无法解密的温控文件（boost、region-map、gl/in 的 chg-only）合并成一条信息事件，不再每个文件一条警告。
4. 事件日志只记录进入或离开闭环，不再记录「调节 / 保持 / 满速」之间和限制因素之间的来回切换（这些在实时状态里看）。
5. 合并 v0.1.3：shell 守护进程和 `oucd` 监护脚本都经 `setsid` 进入新会话、移到根 cgroup、OOM 分数归 0，从最近任务清理管理器不会结束它们。WebUI 在守护进程不在时提供「启动」按钮。
6. 合并 v0.1.3 的输入暂停修复（维护者在手机上发现）：MCA 的 `input_suspend` 是暂停投票明细，没人投票时是空文件，v0.1.2 把空值当「未知」，Buck 提升从未生效。现在看 `suspend_status` 汇总值和逐条明细，并要求正在充电、IBUS > 0、Buck 限流回读 > 0。`oucd` 不读这个节点，不受影响。

## 3. 只能在手机上确认的事项

| 项 | 怎么看 |
|---|---|
| 投票节点权限与生效 | `ichg_limit` 读出的 `eff_client` 是否变为 `ouc` |
| 电池电流符号 | 充电时 `current_now` 为负（代码取反） |
| `cooling_device37` 档位读法 | 现按高两位估算原厂电流，只影响图表里的「原厂此刻」 |
| 覆盖目录、标签、`decrypt.txt` | `ls -lZ /data/vendor/thermal/config`，事件里「温控覆盖已验证」 |
| `sconfig` 由谁写 | 去掉 onyxcharge 后在不同场景下读 `thermal_message/sconfig` |
| 亮屏 / 前台应用来源 | 状态里的 `scene.screen`、`scene.top_pkg` |
| 旁路供电 | 游戏中电池电流接近 0、退出游戏和拔线后恢复充电 |
| 后台清理 | 清理管理器后 `oucd`、监护脚本、v0.1 守护进程仍在，`/proc/<pid>/cgroup` 为根 |

## 4. 手机验证步骤

1. 先跑 v0.1.3 的清理验证（当前手机装的是 v0.1.2）：刷入 v0.1.3，开启自动优化，从最近任务清理 SukiSU，确认守护进程还在。
2. 刷入 v0.2.0，重启。不插电跑 `tools/verify/v02_check.sh`，看覆盖安装与校验、`ctl status` 各字段、事件。
3. 插不同充电器（MiPPS、PPS、PD 固定档、QC）各充一段，采样电流、温度、投票。
4. 回滚：WebUI「恢复原厂」，模块停用 / 启用，卸载，确认覆盖文件和投票都撤掉。
