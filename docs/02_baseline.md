# 阶段 2：基线实测（本次未执行充电实测）

## 结论先说

**维护者决定跳过充电实测**（2026-12-03）：手头没有 USB-C 测试仪，也不打算换线做记录。所以本项目目前**没有任何改动前/改动后的实测功率数据**，阶段 3 的诊断全部基于源码和设备树证据，所有收益数字都是「估算」。

## 已完成的部分

| 项目 | 结果 |
|---|---|
| 记录工具 `tools/chglog.sh` | 已实现并在手机上试运行：1 s 采样 32 列（VBUS、IBUS、输入限流、电池电压/电流、SOC、电池温度、接口温度、充电器类型、温控档位、电荷泵读数、MCA 生效限流来源等），脱离 adb 会话独立运行（`tools/chglog_start.sh`），只写 `/data/local/tmp/ouc/chglog/` |
| 单位 | power_supply 电压/电流为 µV/µA；`xm_power/cp_master` 电压为 mV；电池温度为 0.1 ℃；thermal_zone 为 m℃ |
| **电流正负号** | **已确认：电池电流负值 = 充电**。接电脑口时：输入 4.96 V × 0.434 A ≈ 2.15 W，电池 3.697 V × 0.397 A ≈ 1.47 W 且读数为 −397000 µA（估算，能量关系自洽）。阶段 0 的推断成立 |
| 试运行时的状态 | SOC 23 %，电池 28.7 ℃，温控档位 0，`real_type=SDP`，`iin_limit`/`ichg_limit` 均为 `volt_limit 500`（电脑口规范值） |

## 没做的部分

- 测试矩阵（原厂 90 W、第三方 PD 固定档、PPS、QC3、18 W 充电宝）全部未测。
- 外部测试仪数据：无。

## 以后想补测时

不需要无线调试，也不需要测试仪也能拿到手机侧数据：

```sh
adb push tools/chglog.sh tools/chglog_start.sh /data/local/tmp/ouc/
adb shell su -c "sh /data/local/tmp/ouc/chglog_start.sh 5400 1"
# 拔掉电脑线 → 插充电器/充电宝充 15 分钟（熄屏、不碰手机、有人看守）→ 插回电脑
adb shell su -c "cat /data/local/tmp/ouc/chglog/last_run"
adb pull <上一步输出的目录>
```

一次记录就能看出小米移动电源 3 卡在 8 V / 1.5 A 的真正原因（温控档位、电荷泵模式、MCA 生效投票都在 CSV 里）。
