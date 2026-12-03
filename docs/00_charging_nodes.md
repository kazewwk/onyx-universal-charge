# 阶段 0 充电节点清单

数值与权限来自三次离线采集的快照，保留原始量纲。超过 80 字符的读数用省略号截断。可写位是采集时的 Unix mode，实际写入还受 SELinux、驱动校验及供电状态约束。SELinux 列只填同一路径记录到的文件标签。节点含义按命名、驱动和读数推测，私有枚举与单位以实测为准。

风险按写入可能造成的影响估计。高涉及供电、充电策略、保护、驱动绑定或电量计状态。中涉及事件、日志或外围温度策略。低表示采集时无写位。表中“空”表示采集字段为空，“无读位”表示采集发现仅写权限。隐私标识已略去。Type-C 对端与 `thermal_message` 的两种采集路径均列出，同一对象的记录可能重复。
## power_supply/battery

采集来源为 `recon/raw/20261203T094104Z/04_charging/power_supply_nodes.tsv`、`recon/raw/supp2_20261203T095036Z/ls_Z_power_supply.txt`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/power_supply/battery/capacity` | `66` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 报告的电池 SOC（%），写入可能改变 SOC 上报 | 高 |
| `/sys/class/power_supply/battery/capacity_level` | `Normal` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量等级枚举 | 低 |
| `/sys/class/power_supply/battery/charge_control_limit` | `0` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池充电控制级别 | 高 |
| `/sys/class/power_supply/battery/charge_control_limit_max` | `16` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 充电控制级别的最大值 | 低 |
| `/sys/class/power_supply/battery/charge_counter` | `4397000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计当前电荷计数，标准单位 µAh | 低 |
| `/sys/class/power_supply/battery/charge_full` | `6869000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 当前满充容量，标准单位 µAh | 低 |
| `/sys/class/power_supply/battery/charge_full_design` | `7550000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 设计容量，标准单位 µAh | 低 |
| `/sys/class/power_supply/battery/charge_term_current` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 终止充电电流属性 | 低 |
| `/sys/class/power_supply/battery/charge_type` | `Fast` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电源框架报告的充电类别 | 低 |
| `/sys/class/power_supply/battery/constant_charge_current` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 恒流充电电流属性 | 低 |
| `/sys/class/power_supply/battery/constant_charge_current_max` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 恒流充电电流上限属性 | 低 |
| `/sys/class/power_supply/battery/current_now` | `820000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 当前电流，标准单位 µA，符号与数据源待核对 | 低 |
| `/sys/class/power_supply/battery/cycle_count` | `503` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池循环计数 | 低 |
| `/sys/class/power_supply/battery/health` | `Good` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池健康状态枚举 | 低 |
| `/sys/class/power_supply/battery/input_current_limit` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 输入限流属性，实际生效值另查 MCA 投票 | 低 |
| `/sys/class/power_supply/battery/model_name` | `O10U_7550mah_90w` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池型号 | 低 |
| `/sys/class/power_supply/battery/present` | `1` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 是否在位 | 低 |
| `/sys/class/power_supply/battery/status` | `Charging` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 充放电状态 | 低 |
| `/sys/class/power_supply/battery/technology` | `Li-poly` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池化学体系 | 低 |
| `/sys/class/power_supply/battery/temp` | `394` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池温度，标准单位 0.1 °C，写入语义待核实 | 高 |
| `/sys/class/power_supply/battery/time_to_empty_now` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量耗尽剩余时间，单位待核实 | 低 |
| `/sys/class/power_supply/battery/time_to_full_now` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 充满剩余时间，单位待核实 | 低 |
| `/sys/class/power_supply/battery/type` | `Battery` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 设备或供电类别 | 低 |
| `/sys/class/power_supply/battery/uevent` | `POWER_SUPPLY_NAME=battery POWER_SUPPLY_TYPE=Battery POWER_SUPPLY_STATUS=Chargin…` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/power_supply/battery/voltage_max` | `4961000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动上报电压属性，采样时接近 USB 电压，实际 FV 待核实 | 低 |
| `/sys/class/power_supply/battery/voltage_now` | `4026000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 当前电压，标准单位 µV | 低 |
| `/sys/class/power_supply/battery/voltage_ocv` | `4030000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池开路电压，标准单位 µV | 低 |

## power_supply/usb

采集来源为 `recon/raw/20261203T094104Z/04_charging/power_supply_nodes.tsv`、`recon/raw/supp2_20261203T095036Z/ls_Z_power_supply.txt`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/power_supply/usb/current_max` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动报告的电流上限，标准单位 µA | 低 |
| `/sys/class/power_supply/usb/current_now` | `447000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | USB 输入电流读数，标准单位 µA | 低 |
| `/sys/class/power_supply/usb/input_current_limit` | `0` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 输入限流属性，实际生效值另查 MCA 投票 | 高 |
| `/sys/class/power_supply/usb/online` | `1` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 是否在线 | 低 |
| `/sys/class/power_supply/usb/present` | `1` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 是否在位 | 低 |
| `/sys/class/power_supply/usb/type` | `USB` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 设备或供电类别 | 低 |
| `/sys/class/power_supply/usb/uevent` | `POWER_SUPPLY_NAME=usb POWER_SUPPLY_TYPE=USB POWER_SUPPLY_PRESENT=1 POWER_SUPPLY…` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/power_supply/usb/voltage_max` | `4961000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动上报的电压上限属性，电池组的实际 FV 待核实 | 低 |
| `/sys/class/power_supply/usb/voltage_now` | `4960000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | USB 输入电压读数，标准单位 µV | 低 |

## power_supply/wireless

采集来源为 `recon/raw/20261203T094104Z/04_charging/power_supply_nodes.tsv`、`recon/raw/supp2_20261203T095036Z/ls_Z_power_supply.txt`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/power_supply/wireless/charge_control_limit_max` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 充电控制级别的最大值 | 低 |
| `/sys/class/power_supply/wireless/current_max` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动报告的电流上限，标准单位 µA | 低 |
| `/sys/class/power_supply/wireless/current_now` | `722000` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 无线电源上报电流，离线时与电池读数相同过，来源待核实 | 低 |
| `/sys/class/power_supply/wireless/input_current_limit` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 输入限流属性，实际生效值另查 MCA 投票 | 低 |
| `/sys/class/power_supply/wireless/online` | `0` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 是否在线 | 高 |
| `/sys/class/power_supply/wireless/present` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 是否在位 | 低 |
| `/sys/class/power_supply/wireless/temp` | 读取失败 · No data available | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 无线侧温度，读取报错 | 低 |
| `/sys/class/power_supply/wireless/type` | `Wireless` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 设备或供电类别 | 低 |
| `/sys/class/power_supply/wireless/uevent` | `POWER_SUPPLY_NAME=wireless POWER_SUPPLY_TYPE=Wireless POWER_SUPPLY_ONLINE=0 POW…` | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/power_supply/wireless/voltage_max` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动上报的电压上限属性，电池组的实际 FV 待核实 | 低 |
| `/sys/class/power_supply/wireless/voltage_now` | `4035` | `-r--r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 无线电源上报电压，离线时与电池毫伏读数接近，来源待核实 | 低 |

## UCSI、Type-C 与 USB Power Delivery

采集来源为 `recon/raw/20261203T094104Z/04_charging/power_supply_nodes.tsv`、`recon/raw/20261203T094104Z/04_charging/typec_nodes.tsv`、`recon/raw/20261203T094104Z/04_charging/usb_pd_nodes.tsv`、`recon/raw/supp2_20261203T095036Z/ls_Z_power_supply.txt`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/current_max` | `100000` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 驱动报告的电流上限，标准单位 µA | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/current_now` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 当前电流，标准单位 µA，符号与数据源待核对 | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/online` | `1` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 是否在线 | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/scope` | `System` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 供电作用域 | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/type` | `USB` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 设备或供电类别 | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/uevent` | `POWER_SUPPLY_NAME=ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1 POWER_SUPPLY_T…` | `-rw-r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/usb_type` | `[C] PD PD_PPS` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | USB 供电类型列表，方括号标记当前类型 | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/voltage_max` | `5000000` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 驱动上报的电压上限属性，电池组的实际 FV 待核实 | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/voltage_min` | `5000000` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 电源报告的最低电压，标准单位 µV | 低 |
| `/sys/class/power_supply/ucsi-source-psy-soc:qcom,pmic_glink:qcom,ucsi1/voltage_now` | `5000000` | `-r--r--r--` | `u:object_r:vendor_sysfs_usb_supply:s0` | 当前电压，标准单位 µV | 低 |
| `/sys/class/typec/port0-partner/accessory_mode` | `none` | `-r--r-----` | 未知 | 当前附件模式 | 低 |
| `/sys/class/typec/port0-partner/supports_usb_power_delivery` | `no` | `-r--r--r--` | 未知 | 端口对端是否报告 PD 支持 | 低 |
| `/sys/class/typec/port0-partner/uevent` | `DEVTYPE=typec_partner` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/class/typec/port0-partner/usb_power_delivery_revision` | `0.0` | `-r--r--r--` | 未知 | 对应端点报告的 USB PD 修订号 | 低 |
| `/sys/class/typec/port0/data_role` | `host [device]` | `-rw-rw----` | 未知 | 端口数据角色，具体枚举随接口而异 | 高 |
| `/sys/class/typec/port0/port0-partner/accessory_mode` | `none` | `-r--r-----` | 未知 | 当前附件模式 | 低 |
| `/sys/class/typec/port0/port0-partner/supports_usb_power_delivery` | `no` | `-r--r--r--` | 未知 | 端口对端是否报告 PD 支持 | 低 |
| `/sys/class/typec/port0/port0-partner/uevent` | `DEVTYPE=typec_partner` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/class/typec/port0/port0-partner/usb_power_delivery_revision` | `0.0` | `-r--r--r--` | 未知 | 对应端点报告的 USB PD 修订号 | 低 |
| `/sys/class/typec/port0/power_operation_mode` | `default` | `-r--r--r--` | 未知 | Type-C 端口供电模式 | 低 |
| `/sys/class/typec/port0/power_role` | `source [sink]` | `-rw-rw----` | 未知 | 端口供电角色，方括号标记当前角色 | 高 |
| `/sys/class/typec/port0/preferred_role` | 空 | `-r--r--r--` | 未知 | 端口偏好角色 | 低 |
| `/sys/class/typec/port0/supported_accessory_modes` | `none` | `-r--r--r--` | 未知 | 本机支持的附件模式列表 | 低 |
| `/sys/class/typec/port0/uevent` | `DEVTYPE=typec_port TYPEC_PORT=port0` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/class/typec/port0/usb_power_delivery_revision` | `3.0` | `-r--r--r--` | 未知 | 对应端点报告的 USB PD 修订号 | 低 |
| `/sys/class/typec/port0/usb_typec_revision` | `1.3` | `-r--r--r--` | 未知 | Type-C 修订号 | 低 |
| `/sys/class/typec/port0/vconn_source` | `no` | `-r--r--r--` | 未知 | 本机是否提供 VCONN | 低 |
| `/sys/class/typec/port0/waiting_for_supplier` | `0` | `-r--r--r--` | 未知 | 是否等待依赖设备 | 低 |
| `/sys/class/usb_power_delivery/pd0/revision` | `3.0` | `-r--r--r--` | 未知 | 本机 USB PD 对象的修订号 | 低 |
| `/sys/class/usb_power_delivery/pd0/uevent` | `DEVTYPE=usb_power_delivery` | `-rw-r--r--` | 未知 | PD 对象设备事件 | 中 |

## xm_power

采集来源为 `recon/raw/supp_20261203T094432Z/sysfs/xm_power.tsv`、`recon/raw/supp2_20261203T095036Z/ls_Z_private.txt`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/xm_power/battery/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/xm_power/charge_log/charge_log_head` | `Online ChargeType ChargeEnable ChargeMode Vbus   Ibus   BTB_Status Batt_Auth W_…` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 充电日志列名 | 低 |
| `/sys/class/xm_power/charge_log/charge_log_info` | `1      1          0x3ff1       0          4956   447    0          1         8 …` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | MCA 充电日志当前数据行 | 低 |
| `/sys/class/xm_power/charge_log/console_log_level` | `0` | `-rw-rw----` | `u:object_r:vendor_sysfs_xm_power:s0` | 控制台日志等级 | 中 |
| `/sys/class/xm_power/charge_log/cur_buff` | `2` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 当前日志缓冲区索引 | 低 |
| `/sys/class/xm_power/charge_log/dump_log_buff` | `[09:44:40:706-I][mca_strategy_fg]fg_update_status:2500 CC:503 S:98 RM:4357000 F…` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 充电日志缓冲区内容 | 低 |
| `/sys/class/xm_power/charge_log/log_enable` | `1` | `-rw-rw----` | `u:object_r:vendor_sysfs_xm_power:s0` | 充电日志记录开关 | 中 |
| `/sys/class/xm_power/charge_log/log_index` | 无读位 | `--w--w----` | `u:object_r:vendor_sysfs_xm_power:s0` | 写入日志索引，作用范围待核实 | 中 |
| `/sys/class/xm_power/charge_log/log_level` | `1` | `-rw-rw----` | `u:object_r:vendor_sysfs_xm_power:s0` | 充电日志记录等级 | 中 |
| `/sys/class/xm_power/charge_log/max_buffer_num` | `20` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 日志缓冲区数量 | 低 |
| `/sys/class/xm_power/charge_log/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | MCA 日志设备事件和属性 | 中 |
| `/sys/class/xm_power/charge_log/write_log` | 无读位 | `--w--w----` | `u:object_r:vendor_sysfs_xm_power:s0` | 日志写入接口，写入语义待核实 | 中 |
| `/sys/class/xm_power/charger/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/xm_power/cp_master/batt_present` | `1` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵侧感知的电池在位状态 | 低 |
| `/sys/class/xm_power/cp_master/batt_temp` | `3` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵侧电池温度字段，编码待核实 | 低 |
| `/sys/class/xm_power/cp_master/chip_ok` | `1` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动报告的芯片可用状态 | 低 |
| `/sys/class/xm_power/cp_master/fsw` | `600` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵开关频率，单位待核实 | 高 |
| `/sys/class/xm_power/cp_master/ibus` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵输入电流，单位推断为 mA | 低 |
| `/sys/class/xm_power/cp_master/ovpgate` | `1` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵过压保护相关门控 | 高 |
| `/sys/class/xm_power/cp_master/tdie` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵芯片温度，单位待核实 | 低 |
| `/sys/class/xm_power/cp_master/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 主电荷泵设备事件和属性 | 中 |
| `/sys/class/xm_power/cp_master/vbus` | `4981` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵总线电压，单位推断为 mV | 低 |
| `/sys/class/xm_power/cp_master/vpack` | `4053` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵侧电池包电压，单位推断为 mV | 低 |
| `/sys/class/xm_power/cp_master/vusb` | `4968` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电荷泵 USB 侧电压，单位推断为 mV | 低 |
| `/sys/class/xm_power/fg_master/action_power` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 实际功率或学习结果，待核实 | 低 |
| `/sys/class/xm_power/fg_master/action_power_b` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | B 组实际功率或学习结果，待核实 | 低 |
| `/sys/class/xm_power/fg_master/aged_flag` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池老化标志 | 低 |
| `/sys/class/xm_power/fg_master/average_current` | `215` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 平均电流，单位推断为 mA | 低 |
| `/sys/class/xm_power/fg_master/average_temperature` | `63222` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 平均温度，原始编码待核实 | 低 |
| `/sys/class/xm_power/fg_master/avercurrent` | `215` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 平均电流，单位推断为 mA | 低 |
| `/sys/class/xm_power/fg_master/batt_use_environment` | `52 1 140 8 245 2 69 5 8 27 5 1 225 2 87 4 28 0 47 0 31 1 2 0 6 0 9 0 24 0 59 0 …` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池使用环境统计数组 | 低 |
| `/sys/class/xm_power/fg_master/calc_rvalue` | `5219` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池内阻估计值，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/cell_vendor` | `atl` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电芯制造商 | 低 |
| `/sys/class/xm_power/fg_master/charge_absoc` | `6447` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 充电侧绝对 SOC 内部值，比例待核实 | 低 |
| `/sys/class/xm_power/fg_master/charger_full` | `6869000` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计满充容量，单位推断为 µAh | 低 |
| `/sys/class/xm_power/fg_master/chem_df_sign` | `54528` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计化学数据签名或校验值，待核实 | 低 |
| `/sys/class/xm_power/fg_master/chip_ok` | `1` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动报告的芯片可用状态 | 低 |
| `/sys/class/xm_power/fg_master/co_auto_open` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | CO 自动开启标志，含义待核实 | 低 |
| `/sys/class/xm_power/fg_master/co_status` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计 CO 状态，含义待核实 | 低 |
| `/sys/class/xm_power/fg_master/constant_power` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 恒功率参数，单位待核实 | 高 |
| `/sys/class/xm_power/fg_master/count_level1` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 等级 1 的电量计计数，事件含义待核实 | 高 |
| `/sys/class/xm_power/fg_master/count_level2` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 等级 2 的电量计计数，事件含义待核实 | 高 |
| `/sys/class/xm_power/fg_master/count_level3` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 等级 3 的电量计计数，事件含义待核实 | 高 |
| `/sys/class/xm_power/fg_master/count_lt` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 低温统计计数，阈值待核实 | 高 |
| `/sys/class/xm_power/fg_master/csd_flag` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计 CSD 状态标志，含义待核实 | 低 |
| `/sys/class/xm_power/fg_master/csd_r1` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计 CSD 统计字段，具体含义待核实 | 低 |
| `/sys/class/xm_power/fg_master/csd_r2` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计 CSD 统计字段，具体含义待核实 | 低 |
| `/sys/class/xm_power/fg_master/current_deviation` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电流偏差，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/cutoff_vol` | `3050` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计下电截止电压字段，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/cuv_count` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电芯欠压事件计数 | 低 |
| `/sys/class/xm_power/fg_master/cuv_last_cycle` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电芯欠压事件上次循环 | 低 |
| `/sys/class/xm_power/fg_master/cyclecount` | `503` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计循环计数，可写语义待核实 | 高 |
| `/sys/class/xm_power/fg_master/dcr_slope1` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 直流内阻估计相关斜率 1 | 低 |
| `/sys/class/xm_power/fg_master/dcr_slope2` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 直流内阻估计相关斜率 2 | 低 |
| `/sys/class/xm_power/fg_master/dcr_slope3` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 直流内阻估计相关斜率 3 | 低 |
| `/sys/class/xm_power/fg_master/design_capacity` | `7550000` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计设计容量 | 低 |
| `/sys/class/xm_power/fg_master/device_name` | `XM52@` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计器件名称字段 | 高 |
| `/sys/class/xm_power/fg_master/df_check` | `32845` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 数据闪存校验或检查字段，待核实 | 低 |
| `/sys/class/xm_power/fg_master/dod_count` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 放电深度统计计数 | 高 |
| `/sys/class/xm_power/fg_master/eeprom_version` | `D` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计 EEPROM 版本 | 低 |
| `/sys/class/xm_power/fg_master/eis_soh` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 阻抗测量相关健康度 | 低 |
| `/sys/class/xm_power/fg_master/eis_soh_cyclecount` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 阻抗健康度估计关联的循环计数 | 低 |
| `/sys/class/xm_power/fg_master/fake_first_usage_date` | （已隐去） | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 用于测试的首次使用日期字段 | 高 |
| `/sys/class/xm_power/fg_master/fast_charge` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计快充标志 | 低 |
| `/sys/class/xm_power/fg_master/fc` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计满充标志，编码待核实 | 低 |
| `/sys/class/xm_power/fg_master/fcc_soh` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 按满充容量计算的健康度字段 | 低 |
| `/sys/class/xm_power/fg_master/first_usage_date` | （已隐去） | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 首次使用日期字段 | 高 |
| `/sys/class/xm_power/fg_master/hcuv_count` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 欠压类事件计数，缩写待核实 | 低 |
| `/sys/class/xm_power/fg_master/hcuv_last_cycle` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 欠压类事件上次循环，缩写待核实 | 低 |
| `/sys/class/xm_power/fg_master/hocd_count` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 过流类事件计数，缩写待核实 | 低 |
| `/sys/class/xm_power/fg_master/hocd_last_cycle` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 过流类事件上次循环，缩写待核实 | 低 |
| `/sys/class/xm_power/fg_master/hscd_count` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 短路类事件计数，缩写待核实 | 低 |
| `/sys/class/xm_power/fg_master/hscd_last_cycle` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 短路类事件上次循环，缩写待核实 | 低 |
| `/sys/class/xm_power/fg_master/ibatt` | `174000` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计电池电流，单位推断为 µA | 低 |
| `/sys/class/xm_power/fg_master/isc` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池内短路检测字段，语义待核实 | 高 |
| `/sys/class/xm_power/fg_master/learning_power` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计功率学习参数，单位待核实 | 高 |
| `/sys/class/xm_power/fg_master/learning_power_b` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | B 组功率学习参数 | 高 |
| `/sys/class/xm_power/fg_master/learning_power_dev` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 功率学习偏差，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/learning_power_dev_b` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | B 组功率学习偏差，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/learning_time_dev` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 学习时间偏差，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/manufacturing_date` | （已隐去） | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池出厂日期字段 | 低 |
| `/sys/class/xm_power/fg_master/max_dsg_current` | `59025` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 最大放电电流字段，原始编码待核实 | 低 |
| `/sys/class/xm_power/fg_master/max_life_temp` | `55` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 寿命统计中的最高温度 | 低 |
| `/sys/class/xm_power/fg_master/max_life_vol` | `4654` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 寿命统计最高电压 | 低 |
| `/sys/class/xm_power/fg_master/max_temp_occur_time` | `22898450` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 最高温事件时间字段 | 低 |
| `/sys/class/xm_power/fg_master/max_temp_time` | `464390` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 最高温状态的累计时间字段 | 低 |
| `/sys/class/xm_power/fg_master/min_life_temp` | `8` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 寿命统计中的最低温度 | 低 |
| `/sys/class/xm_power/fg_master/min_life_vol` | `2735` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 寿命统计最低电压 | 低 |
| `/sys/class/xm_power/fg_master/min_temp` | `8` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 最低温度统计 | 低 |
| `/sys/class/xm_power/fg_master/min_voltage` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 最低电压统计或参数，待核实 | 低 |
| `/sys/class/xm_power/fg_master/nvt_referance_power` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | NVT 参考功率字段，待核实 | 低 |
| `/sys/class/xm_power/fg_master/ocd_count` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 放电过流事件计数 | 低 |
| `/sys/class/xm_power/fg_master/ocd_last_cycle` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 放电过流事件上次循环 | 低 |
| `/sys/class/xm_power/fg_master/over_vol_duration` | `144` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 过压累计时间，单位与阈值待核实 | 低 |
| `/sys/class/xm_power/fg_master/pack_vbatt` | `3148` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池包电压字段，采样来源与单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/pack_vendor` | `3` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电池包制造商枚举 | 低 |
| `/sys/class/xm_power/fg_master/peak_flag` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计峰值标志，具体含义待核实 | 低 |
| `/sys/class/xm_power/fg_master/power_deviation` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 功率偏差，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/qmax` | `7085` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计学习的最大化学容量，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/qmax_cyclecount` | `502` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 最大化学容量学习关联的循环计数 | 低 |
| `/sys/class/xm_power/fg_master/referance_current` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 参考电流字段，原节点拼写 | 低 |
| `/sys/class/xm_power/fg_master/referance_power` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 参考功率参数，原节点拼写 | 高 |
| `/sys/class/xm_power/fg_master/rel_soh` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 相对健康度字段 | 低 |
| `/sys/class/xm_power/fg_master/rel_soh_cyclecount` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 相对健康度估计关联的循环计数 | 低 |
| `/sys/class/xm_power/fg_master/remaining_time` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 预计剩余时间，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/resistance_id` | `100000` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 识别电阻读数，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/rm` | `4356000` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计剩余电量，单位推断为 µAh | 低 |
| `/sys/class/xm_power/fg_master/rsoc` | `64` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计相对 SOC，单位推断为 % | 低 |
| `/sys/class/xm_power/fg_master/run_time` | `50761885` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计累计运行时间，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/seal` | `3` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计封印或访问保护状态 | 高 |
| `/sys/class/xm_power/fg_master/soa` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 安全工作区状态，枚举待核实 | 低 |
| `/sys/class/xm_power/fg_master/soh` | `98` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 健康度字段，单位推断为 % | 低 |
| `/sys/class/xm_power/fg_master/soh_new` | `100` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 新版健康度估计 | 低 |
| `/sys/class/xm_power/fg_master/start_learning` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 启动电量计学习 | 高 |
| `/sys/class/xm_power/fg_master/start_learning_b` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 启动 B 组学习 | 高 |
| `/sys/class/xm_power/fg_master/stop_learning` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 停止电量计学习 | 高 |
| `/sys/class/xm_power/fg_master/stop_learning_b` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 停止 B 组学习 | 高 |
| `/sys/class/xm_power/fg_master/tambinet` | `355` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 环境温度字段，原节点拼写及单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/temp` | `413` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计温度，单位推断为 0.1 °C | 低 |
| `/sys/class/xm_power/fg_master/temp_max` | `55` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 历史最高温度，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/tfullchgq` | `6804` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 温度补偿满充电量字段，待核实 | 低 |
| `/sys/class/xm_power/fg_master/time_ht` | `18` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 高温累计时间，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/time_ot` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 过温累计时间，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/total_fw_runtime` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计固件累计运行时间 | 低 |
| `/sys/class/xm_power/fg_master/tremq` | `4286` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计温度补偿后剩余电量字段，待核实 | 低 |
| `/sys/class/xm_power/fg_master/tsim` | `401` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计模拟温度字段，单位待核实 | 低 |
| `/sys/class/xm_power/fg_master/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计设备事件和属性 | 中 |
| `/sys/class/xm_power/fg_master/ui_soh` | `95 199 1 2 95 92 92 92 92 92 171` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 界面健康度及其配置字段，布局待核实 | 高 |
| `/sys/class/xm_power/fg_master/vbatt` | `4054` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计电池电压，单位推断为 mV | 低 |
| `/sys/class/xm_power/fg_master/vendor` | `3` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 电量计或电芯厂商编码，映射待核实 | 低 |
| `/sys/class/xm_power/fuelgauge/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/xm_power/hw_monitor/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/xm_power/mca_event/trigger` | 无读位 | `--w--w----` | `u:object_r:vendor_sysfs_xm_power:s0` | MCA 事件触发入口 | 高 |
| `/sys/class/xm_power/mca_event/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |
| `/sys/class/xm_power/typec/apdo_max` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 驱动报告的 APDO 最大能力，单位待核实 | 低 |
| `/sys/class/xm_power/typec/cc_orientation` | `2` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | CC 插头方向枚举 | 低 |
| `/sys/class/xm_power/typec/cc_short_vbus` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | CC 对 VBUS 短路状态 | 低 |
| `/sys/class/xm_power/typec/cc_toggle` | `0` | `-rw-r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | CC 角色检测切换控制 | 高 |
| `/sys/class/xm_power/typec/cid_status` | `1` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 连接器 CID 状态，编码待核实 | 低 |
| `/sys/class/xm_power/typec/has_dp` | `0` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | DP 能力或状态，含义待核实 | 低 |
| `/sys/class/xm_power/typec/otg_ui_support` | `1` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | OTG 界面支持标志 | 低 |
| `/sys/class/xm_power/typec/pps_ptf` | `0` | `-rw-r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | PPS PTF 字段，写入语义待核实 | 高 |
| `/sys/class/xm_power/typec/super_speed` | `false` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | SuperSpeed 状态 | 低 |
| `/sys/class/xm_power/typec/typec_mode` | `1` | `-r--r-----` | `u:object_r:vendor_sysfs_xm_power:s0` | 小米驱动报告的 Type-C 模式，枚举待核实 | 低 |
| `/sys/class/xm_power/typec/uevent` | 空 | `-rw-r--r--` | `u:object_r:vendor_sysfs_xm_power:s0` | 内核设备事件和属性 | 中 |

## qcom-battery

采集来源为 `recon/raw/supp_20261203T094432Z/sysfs/qcom-battery.tsv`、`recon/raw/supp2_20261203T095036Z/ls_Z_private.txt`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/qcom-battery/authentic` | `1` | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 电池认证状态 | 高 |
| `/sys/class/qcom-battery/cc_toggle` | `0` | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | CC 角色检测切换控制 | 高 |
| `/sys/class/qcom-battery/cid_status` | `1` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 连接器 CID 状态，编码待核实 | 低 |
| `/sys/class/qcom-battery/dam_ovpgate` | `1` | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 过压保护门控，具体通路待核实 | 高 |
| `/sys/class/qcom-battery/hall_phone_case` | `0` | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 磁感应保护壳状态 | 中 |
| `/sys/class/qcom-battery/has_dp` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | DP 能力或状态，含义待核实 | 低 |
| `/sys/class/qcom-battery/magnetic_case_flag` | 读取失败 · Operation not supported on transport endpoint | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 磁吸保护壳标志 | 低 |
| `/sys/class/qcom-battery/otg_ui_support` | `1` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | OTG 界面支持标志 | 低 |
| `/sys/class/qcom-battery/pd_verifed` | `0` | `-rw-rw-r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | PD 验证状态，原节点拼写 | 高 |
| `/sys/class/qcom-battery/pmic_ibat` | `203` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | PMIC 侧电池电流，单位待核实 | 低 |
| `/sys/class/qcom-battery/power_max` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 驱动显示的最大功率，单位待核实 | 低 |
| `/sys/class/qcom-battery/quick_charge_type` | `0` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 驱动快充类型枚举 | 低 |
| `/sys/class/qcom-battery/real_type` | `SDP` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 驱动识别的适配器类型 | 低 |
| `/sys/class/qcom-battery/reverse_chg_mode` | 读取失败 · Operation not permitted | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 反向充电模式 | 高 |
| `/sys/class/qcom-battery/reverse_chg_state` | 读取失败 · Operation not permitted | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 反向充电状态 | 低 |
| `/sys/class/qcom-battery/rx_iout` | 读取失败 · Operation not supported on transport endpoint | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线接收输出电流 | 低 |
| `/sys/class/qcom-battery/rx_ss` | 读取失败 · Operation not supported on transport endpoint | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线接收信号强度字段 | 低 |
| `/sys/class/qcom-battery/rx_vout` | 读取失败 · Operation not supported on transport endpoint | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线接收输出电压 | 低 |
| `/sys/class/qcom-battery/rx_vrect` | 读取失败 · Operation not supported on transport endpoint | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线接收整流电压 | 低 |
| `/sys/class/qcom-battery/shipmode_count_reset` | `0` | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 运输模式计数重置 | 高 |
| `/sys/class/qcom-battery/slave_authentic` | `1` | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 从电池或从电量计认证状态 | 高 |
| `/sys/class/qcom-battery/soc_decimal` | `22` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | SOC 小数部分 | 低 |
| `/sys/class/qcom-battery/soc_decimal_rate` | `33` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | SOC 小数上报速率或步进，待核实 | 低 |
| `/sys/class/qcom-battery/soh` | `98` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 健康度字段，单位推断为 % | 低 |
| `/sys/class/qcom-battery/tx_adapter` | 读取失败 · Operation not supported on transport endpoint | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线发射端适配器类型 | 低 |
| `/sys/class/qcom-battery/usb_real_type` | `SDP` | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 驱动识别的 USB 适配器类型 | 低 |
| `/sys/class/qcom-battery/wireless_chip_fw` | 读取失败 · Operation not supported on transport endpoint | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线充电芯片固件接口，写入语义待核实 | 高 |
| `/sys/class/qcom-battery/wireless_type` | 读取失败 · Operation not permitted | `-r--r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线充电类型 | 低 |
| `/sys/class/qcom-battery/wls_thermal_remove` | `0` | `-rw-r--r--` | `u:object_r:vendor_sysfs_battery_supply:s0` | 无线充电温控移除控制 | 高 |

## smart_charge

采集来源为 `recon/raw/supp_20261203T094432Z/sysfs/smart_charge.tsv`、`recon/raw/supp2_20261203T095036Z/ls_Z_private.txt`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/smart_charge/smart_charge_cdev/dev` | `483:0` | `-r--r--r--` | `u:object_r:sysfs:s0` | 字符设备主次设备号 | 低 |
| `/sys/class/smart_charge/smart_charge_cdev/uevent` | `MAJOR=483 MINOR=0 DEVNAME=smart_charge_cdev` | `-rw-r--r--` | `u:object_r:sysfs:s0` | 内核设备事件和属性 | 中 |

## thermal_message

采集来源为 `recon/raw/supp2_20261203T095036Z/sysfs/thermal_message.tsv`。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/thermal/thermal_message/ambient_sensor` | `ABT-SENSOR` | `-rw-rw-r--` | 未知 | 环境传感器标识 | 高 |
| `/sys/class/thermal/thermal_message/ambient_sensor_temp` | 空 | `-rw-rw-r--` | 未知 | 环境传感器温度或上报槽 | 高 |
| `/sys/class/thermal/thermal_message/balance_mode` | `0` | `-rw-rw-r--` | 未知 | 均衡温控模式 | 高 |
| `/sys/class/thermal/thermal_message/board_sensor` | `invalid` | `-rw-rw-r--` | 未知 | 板温传感器名或状态 | 高 |
| `/sys/class/thermal/thermal_message/board_sensor_other_temp` | `38258` | `-rw-rw-r--` | 未知 | 另一板级温度 | 高 |
| `/sys/class/thermal/thermal_message/board_sensor_second_temp` | 空 | `-rw-rw-r--` | 未知 | 第二板级传感器温度 | 高 |
| `/sys/class/thermal/thermal_message/board_sensor_temp` | `38258` | `-rw-rw-r--` | 未知 | 板级温度 | 高 |
| `/sys/class/thermal/thermal_message/board_sensor_temp_comp` | `0` | `-rw-rw-r--` | 未知 | 板温补偿值 | 高 |
| `/sys/class/thermal/thermal_message/boost` | 空 | `-rw-rw-rw-` | 未知 | 温控 boost 状态或控制 | 高 |
| `/sys/class/thermal/thermal_message/boot_complete` | `2` | `-rw-rw-r--` | 未知 | 温控启动状态 | 高 |
| `/sys/class/thermal/thermal_message/cloud_game` | `0` | `-rw-rw-r--` | 未知 | 云游戏温控场景状态 | 中 |
| `/sys/class/thermal/thermal_message/cpu_limits` | 空 | `-r--r--r--` | 未知 | CPU 限制摘要 | 低 |
| `/sys/class/thermal/thermal_message/cpu_nolimit_temp` | `49500` | `-rw-r--r--` | 未知 | CPU 无限制模式的温度阈值 | 高 |
| `/sys/class/thermal/thermal_message/display_therm_temp` | `43165` | `-rw-rw-r--` | 未知 | 显示侧温度 | 高 |
| `/sys/class/thermal/thermal_message/dynamic_tj` | `0` | `-rw-rw-r--` | 未知 | 动态结温策略标志 | 高 |
| `/sys/class/thermal/thermal_message/flash_state` | `0` | `-rw-rw-r--` | 未知 | 闪光灯状态 | 中 |
| `/sys/class/thermal/thermal_message/market_download_limit` | `0` | `-rw-r--r--` | 未知 | 下载场景的温控限制标志 | 中 |
| `/sys/class/thermal/thermal_message/modem_level` | `0` | `-rw-rw-r--` | 未知 | 调制解调器温控级别 | 中 |
| `/sys/class/thermal/thermal_message/modem_limit` | `0` | `-rw-rw-r--` | 未知 | 调制解调器热限制状态 | 中 |
| `/sys/class/thermal/thermal_message/ntn_limit` | `0` | `-rw-rw-r--` | 未知 | NTN 热限制状态 | 中 |
| `/sys/class/thermal/thermal_message/poor_modem_limit` | `0` | `-rw-rw-r--` | 未知 | 低信号下的调制解调器热限制，待核实 | 中 |
| `/sys/class/thermal/thermal_message/sconfig` | `19` | `-rw-rw-r--` | 未知 | 温控场景配置字段 | 高 |
| `/sys/class/thermal/thermal_message/screen_state` | `1` | `-rw-rw-r--` | 未知 | 屏幕开关状态 | 高 |
| `/sys/class/thermal/thermal_message/super_hdr` | `0` | `-rw-rw-r--` | 未知 | HDR 温控场景状态 | 中 |
| `/sys/class/thermal/thermal_message/temp_state` | `0` | `-rw-r--r--` | 未知 | 温控状态字段 | 高 |
| `/sys/class/thermal/thermal_message/thermal_max_brightness` | `0` | `-rw-rw-r--` | 未知 | 温控亮度上限 | 中 |
| `/sys/class/thermal/thermal_message/torch_level` | `0` | `-rw-rw-r--` | 未知 | 手电筒目标级别 | 中 |
| `/sys/class/thermal/thermal_message/torch_real_level` | `-1` | `-rw-rw-r--` | 未知 | 手电筒实际级别 | 中 |
| `/sys/class/thermal/thermal_message/uevent` | 空 | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/class/thermal/thermal_message/voice_limit` | `0` | `-rw-rw-r--` | 未知 | 通话语音热限制状态 | 中 |
| `/sys/class/thermal/thermal_message/wifi_limit` | `0` | `-rw-rw-r--` | 未知 | Wi-Fi 热限制状态 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/ambient_sensor` | `ABT-SENSOR` | `-rw-rw-r--` | 未知 | 环境传感器标识 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/ambient_sensor_temp` | 空 | `-rw-rw-r--` | 未知 | 环境传感器温度或上报槽 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/balance_mode` | `0` | `-rw-rw-r--` | 未知 | 均衡温控模式 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/board_sensor` | `invalid` | `-rw-rw-r--` | 未知 | 板温传感器名或状态 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/board_sensor_other_temp` | `38258` | `-rw-rw-r--` | 未知 | 另一板级温度 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/board_sensor_second_temp` | 空 | `-rw-rw-r--` | 未知 | 第二板级传感器温度 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/board_sensor_temp` | `38258` | `-rw-rw-r--` | 未知 | 板级温度 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/board_sensor_temp_comp` | `0` | `-rw-rw-r--` | 未知 | 板温补偿值 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/boost` | 空 | `-rw-rw-rw-` | 未知 | 温控 boost 状态或控制 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/boot_complete` | `2` | `-rw-rw-r--` | 未知 | 温控启动状态 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/cloud_game` | `0` | `-rw-rw-r--` | 未知 | 云游戏温控场景状态 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/cpu_limits` | 空 | `-r--r--r--` | 未知 | CPU 限制摘要 | 低 |
| `/sys/devices/virtual/thermal/thermal_message/cpu_nolimit_temp` | `49500` | `-rw-r--r--` | 未知 | CPU 无限制模式的温度阈值 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/display_therm_temp` | `43200` | `-rw-rw-r--` | 未知 | 显示侧温度 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/dynamic_tj` | `0` | `-rw-rw-r--` | 未知 | 动态结温策略标志 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/flash_state` | `0` | `-rw-rw-r--` | 未知 | 闪光灯状态 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/market_download_limit` | `0` | `-rw-r--r--` | 未知 | 下载场景的温控限制标志 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/modem_level` | `0` | `-rw-rw-r--` | 未知 | 调制解调器温控级别 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/modem_limit` | `0` | `-rw-rw-r--` | 未知 | 调制解调器热限制状态 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/ntn_limit` | `0` | `-rw-rw-r--` | 未知 | NTN 热限制状态 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/poor_modem_limit` | `0` | `-rw-rw-r--` | 未知 | 低信号下的调制解调器热限制，待核实 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/sconfig` | `19` | `-rw-rw-r--` | 未知 | 温控场景配置字段 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/screen_state` | `1` | `-rw-rw-r--` | 未知 | 屏幕开关状态 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/super_hdr` | `0` | `-rw-rw-r--` | 未知 | HDR 温控场景状态 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/temp_state` | `0` | `-rw-r--r--` | 未知 | 温控状态字段 | 高 |
| `/sys/devices/virtual/thermal/thermal_message/thermal_max_brightness` | `0` | `-rw-rw-r--` | 未知 | 温控亮度上限 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/torch_level` | `0` | `-rw-rw-r--` | 未知 | 手电筒目标级别 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/torch_real_level` | `-1` | `-rw-rw-r--` | 未知 | 手电筒实际级别 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/uevent` | 空 | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/voice_limit` | `0` | `-rw-rw-r--` | 未知 | 通话语音热限制状态 | 中 |
| `/sys/devices/virtual/thermal/thermal_message/wifi_limit` | `0` | `-rw-rw-r--` | 未知 | Wi-Fi 热限制状态 | 中 |

## MCA 平台设备

采集来源为 `recon/raw/supp2_20261203T095036Z/sysfs/mca_platform_devices.tsv`、`recon/raw/supp_20261203T094432Z/sysfs/miev.tsv`。

`xm_power` 中的充电接口、温控、快充和认证子目录在补采仅列到目录层。对应功能属性的读数以下方实采平台路径为准。另收录充电事件相关的 `miev` 字符设备。

| 路径 | 当前值 | mode | SELinux 标签 | 推测含义 | 写入风险 |
| --- | --- | --- | --- | --- | --- |
| `/sys/class/miev/miev/dev` | `504:0` | `-r--r--r--` | 未知 | 字符设备主次设备号 | 低 |
| `/sys/class/miev/miev/uevent` | `MAJOR=504 MINOR=0 DEVNAME=miev` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_bc12_class/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_bc12_class/modalias` | `of:Nmca_bc12_classT(null)Cmca,bc12_class` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_bc12_class/uevent` | `DRIVER=platform_bc12_class OF_NAME=mca_bc12_class OF_FULLNAME=/soc/mca_bc12_cla…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_bmd/btb_master_status` | `1` | `-r--r-----` | 未知 | 主 BTB 连接器状态 | 低 |
| `/sys/devices/platform/soc/soc:mca_bmd/btb_missing_status` | `0` | `-r--r-----` | 未知 | BTB 缺失状态 | 低 |
| `/sys/devices/platform/soc/soc:mca_bmd/btb_slave_status` | `1` | `-r--r-----` | 未知 | 副 BTB 连接器状态 | 低 |
| `/sys/devices/platform/soc/soc:mca_bmd/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_bmd/modalias` | `of:Nmca_bmdT(null)Cmca,bmd` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_bmd/uevent` | `DRIVER=mca_bmd OF_NAME=mca_bmd OF_FULLNAME=/soc/mca_bmd OF_COMPATIBLE_0=mca,bmd…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_buckchg_jeita/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_buckchg_jeita/modalias` | `of:Nmca_buckchg_jeitaT(null)Cmca,buckchg_jeita` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_buckchg_jeita/uevent` | `DRIVER=mca_buckchg_jeita OF_NAME=mca_buckchg_jeita OF_FULLNAME=/soc/mca_buckchg…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_business_battery/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_battery/modalias` | `of:Nmca_business_batteryT(null)Cmca,business_battery` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_business_battery/uevent` | `DRIVER=business_battery OF_NAME=mca_business_battery OF_FULLNAME=/soc/mca_busin…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_business_charger/debug_ctrl` | `double85 0 remove_temp_limit 0 soc_limit 0 0 memory_test 0` | `-rw-rw-r--` | 未知 | 充电调试选项，涉及温度与 SOC 限制 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/handle_state` | `0` | `-rw-rw-r--` | 未知 | 手持/手柄状态，具体语义待核实 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/is_eu_model` | `0` | `-rw-rw-r--` | 未知 | 地区机型策略标志 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/modalias` | `of:Nmca_business_chargerT(null)Cmca,business_charger` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_business_charger/plate_shock` | `0` | `-rw-rw-r--` | 未知 | 板件或附件事件，语义待核实 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/power_max` | `0` | `-r--r--r--` | 未知 | 驱动显示的最大功率，单位待核实 | 低 |
| `/sys/devices/platform/soc/soc:mca_business_charger/quick_charge_type` | `0` | `-r--r--r--` | 未知 | 驱动快充类型枚举 | 低 |
| `/sys/devices/platform/soc/soc:mca_business_charger/real_type` | `SDP` | `-r--r--r--` | 未知 | 驱动识别的适配器类型 | 低 |
| `/sys/devices/platform/soc/soc:mca_business_charger/revchg_bcl` | `0` | `-rw-rw-r--` | 未知 | 反充电流限制字段，含义待核实 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/start_quick_revchg` | `0` | `-rw-rw-r--` | 未知 | 触发快速反向充电 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/stop_handle_charge` | `0` | `-rw-rw-r--` | 未知 | 停止手持/手柄充电处理，条件待核实 | 高 |
| `/sys/devices/platform/soc/soc:mca_business_charger/uevent` | `DRIVER=business_charger OF_NAME=mca_business_charger OF_FULLNAME=/soc/mca_busin…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/charge_enable` | `buck eff_client:online 1` | `-rw-r-----` | 未知 | 充电使能及生效投票方 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/ichg_limit` | `buck eff_client:volt_thermal_limit 500` | `-rw-r-----` | 未知 | 电池充电电流限制及生效投票方 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/iin_limit` | `buck eff_client:volt_limit 500` | `-rw-r-----` | 未知 | 输入电流限制及生效投票方 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/input_suspend` | 空 | `-rw-r-----` | 未知 | 暂停充电输入 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/modalias` | `of:Nmca_charge_interfaceT(null)Cmca,charge_interface` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/power_limit` | 空 | `-rw-r-----` | 未知 | 输入功率限制，范围待核实 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/shipmode_count_reset` | `0` | `-rw-r-----` | 未知 | 运输模式计数重置 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/suspend_status` | `0` | `-rw-r-----` | 未知 | 输入暂停状态 | 高 |
| `/sys/devices/platform/soc/soc:mca_charge_interface/uevent` | `DRIVER=mca_charge_interface OF_NAME=mca_charge_interface OF_FULLNAME=/soc/mca_c…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/modalias` | `of:Nmca_charger_thermalT(null)Cmca_charger_thermal` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/uevent` | `DRIVER=mca_charger_thermal OF_NAME=mca_charger_thermal OF_FULLNAME=/soc/mca_cha…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wired_chg_curr` | `0` | `-rw-rw-r--` | 未知 | 有线充电温控电流 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wired_chg_curr2` | `0` | `-rw-rw-r--` | 未知 | 第二路有线温控电流 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wired_ctrl_limit` | `8` | `-rw-rw-r--` | 未知 | 有线充电温控档位 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wired_thermal_remove` | `0` | `-rw-rw-r--` | 未知 | 有线充电温控移除控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wireless_chg_curr` | `0` | `-rw-rw-r--` | 未知 | 无线充电温控电流 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wireless_ctrl_limit` | `0` | `-rw-rw-r--` | 未知 | 无线充电温控档位 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wireless_thermal_remove` | `0` | `-rw-rw-r--` | 未知 | 无线充电温控移除控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_charger_thermal/wls_quick_chg_control_limit` | 空 | `-rw-rw-r--` | 未知 | 无线快充温控档位 | 高 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/cc1` | `705` | `-r--r-----` | 未知 | 进液检测 CC1 读数 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/cc2` | `3` | `-r--r-----` | 未知 | 进液检测 CC2 读数 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/dm` | `0` | `-r--r-----` | 未知 | 进液检测 D− 读数 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/dp` | `0` | `-r--r-----` | 未知 | 进液检测 D+ 读数 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/enable` | `0` | `-r--r-----` | 未知 | 进液检测使能状态 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/lpd_charging` | `0` | `-rw-rw-r--` | 未知 | 进液检测对充电的约束字段 | 高 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/lpd_control` | `1` | `-rw-rw-r--` | 未知 | USB 口进液检测控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/lpd_status` | `0` | `-r--r-----` | 未知 | 进液检测状态 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/modalias` | `of:Nmca_lpd_detectT(null)Cmca,lpd_detect` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/sbu1` | `59` | `-rw-rw-r--` | 未知 | 进液检测 SBU1 读数或控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/sbu2` | `21` | `-r--r-----` | 未知 | 进液检测 SBU2 读数或控制 | 低 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/uart_control` | `1` | `-rw-rw-r--` | 未知 | 进液检测相关 UART 控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_lpd_detect/uevent` | `DRIVER=mca_lpd_detect OF_NAME=mca_lpd_detect OF_FULLNAME=/soc/mca_lpd_detect OF…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_nu1652_fod_data/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_nu1652_fod_data/modalias` | `of:Nmca_nu1652_fod_dataT(null)Cmca_nu1652_fod_data` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_nu1652_fod_data/uevent` | `OF_NAME=mca_nu1652_fod_data OF_FULLNAME=/soc/mca_nu1652_fod_data OF_COMPATIBLE_…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_nu1652_fod_data/waiting_for_supplier` | `0` | `-r--r--r--` | 未知 | 是否等待依赖设备 | 低 |
| `/sys/devices/platform/soc/soc:mca_panel/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_panel/modalias` | `of:Nmca_panelT(null)Cmca,mca_panel` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_panel/uevent` | `DRIVER=mca_panel OF_NAME=mca_panel OF_FULLNAME=/soc/mca_panel OF_COMPATIBLE_0=m…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_path_control/control_value` | `0` | `-rw-rw-r--` | 未知 | 充电路径控制值，编码待核实 | 高 |
| `/sys/devices/platform/soc/soc:mca_path_control/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_path_control/modalias` | `of:Nmca_path_controlT(null)Cmca,path_control` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_path_control/otg_in` | `0` | `-rw-rw-r--` | 未知 | OTG 电源路径控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_path_control/uevent` | `DRIVER=mca_path_control OF_NAME=mca_path_control OF_FULLNAME=/soc/mca_path_cont…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_path_control/usb_in` | `0` | `-rw-rw-r--` | 未知 | USB 输入电源路径 | 高 |
| `/sys/devices/platform/soc/soc:mca_path_control/wls_in` | `0` | `-rw-rw-r--` | 未知 | 无线输入电源路径 | 高 |
| `/sys/devices/platform/soc/soc:mca_path_control/wls_rev` | `0` | `-rw-rw-r--` | 未知 | 无线反向充电路径 | 高 |
| `/sys/devices/platform/soc/soc:mca_path_control/wls_vdd` | `0` | `-rw-rw-r--` | 未知 | 无线供电路径控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_platform_cp/cp_mode` | 空 | `-rw-rw-r--` | 未知 | 电荷泵工作模式控制，编码待核实 | 高 |
| `/sys/devices/platform/soc/soc:mca_platform_cp/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_platform_cp/ibus_delta` | `0` | `-r--r-----` | 未知 | 电荷泵支路输入电流差 | 低 |
| `/sys/devices/platform/soc/soc:mca_platform_cp/ibus_total` | `0` | `-r--r-----` | 未知 | 电荷泵支路输入总电流 | 低 |
| `/sys/devices/platform/soc/soc:mca_platform_cp/modalias` | `of:Nmca_platform_cpT(null)Cmca,platform_cp` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_platform_cp/uevent` | `DRIVER=platform_cp_class OF_NAME=mca_platform_cp OF_FULLNAME=/soc/mca_platform_…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_protocol_core/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_protocol_core/modalias` | `of:Nmca_protocol_coreT(null)Cmca,protocol_core` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_protocol_core/uevent` | `OF_NAME=mca_protocol_core OF_FULLNAME=/soc/mca_protocol_core OF_COMPATIBLE_0=mc…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_protocol_core/waiting_for_supplier` | `0` | `-r--r--r--` | 未知 | 是否等待依赖设备 | 低 |
| `/sys/devices/platform/soc/soc:mca_protocol_pd_class/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_protocol_pd_class/modalias` | `of:Nmca_protocol_pd_classT(null)Cmca,protocol_pd` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_protocol_pd_class/uevent` | `DRIVER=protocol_pd_class OF_NAME=mca_protocol_pd_class OF_FULLNAME=/soc/mca_pro…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_protocol_qc_class/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_protocol_qc_class/modalias` | `of:Nmca_protocol_qc_classT(null)Cmca,protocol_qc` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_protocol_qc_class/uevent` | `DRIVER=protocol_qc_class OF_NAME=mca_protocol_qc_class OF_FULLNAME=/soc/mca_pro…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_qcom_pd_protocol/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_qcom_pd_protocol/modalias` | `of:Nmca_qcom_pd_protocolT(null)Cmca,adsp_pd_protocol` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_qcom_pd_protocol/uevent` | `DRIVER=adsp_pd_protocol OF_NAME=mca_qcom_pd_protocol OF_FULLNAME=/soc/mca_qcom_…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_qcom_subpmic_proxy/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_qcom_subpmic_proxy/modalias` | `of:Nmca_qcom_subpmic_proxyT(null)Cmca,qcom_subpmic` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_qcom_subpmic_proxy/uevent` | `DRIVER=qcom_subpmic OF_NAME=mca_qcom_subpmic_proxy OF_FULLNAME=/soc/mca_qcom_su…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_qcom_sysfs/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_qcom_sysfs/modalias` | `of:Nmca_qcom_sysfsT(null)Cmca,qcom_sysfs` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_qcom_sysfs/uevent` | `DRIVER=mca_qcom_sysfs OF_NAME=mca_qcom_sysfs OF_FULLNAME=/soc/mca_qcom_sysfs OF…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_sc96281_fod_data/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_sc96281_fod_data/modalias` | `of:Nmca_sc96281_fod_dataT(null)Cmca_sc96281_fod_data` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_sc96281_fod_data/uevent` | `OF_NAME=mca_sc96281_fod_data OF_FULLNAME=/soc/mca_sc96281_fod_data OF_COMPATIBL…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_sc96281_fod_data/waiting_for_supplier` | `0` | `-r--r--r--` | 未知 | 是否等待依赖设备 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_buckchg_class/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_buckchg_class/modalias` | `of:Nmca_strategy_buckchg_classT(null)Cmca,strategy_buckchg` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_buckchg_class/uevent` | `DRIVER=strategy_buckchg_class OF_NAME=mca_strategy_buckchg_class OF_FULLNAME=/s…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/adapter_id` | `00000000` | `-r--r-----` | 未知 | PD 对端型号相关字段，编码待核实 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/adapter_svid` | `0000` | `-r--r-----` | 未知 | PD 对端标准或厂商 SVID | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/current_pr` | `sink` | `-r--r-----` | 未知 | PD 当前电源角色 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/current_state` | `SNK_STARTUP` | `-r--r-----` | 未知 | PD 策略状态名称 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/data_role` | `unknown` | `-rw-rw-r--` | 未知 | 端口数据角色，具体枚举随接口而异 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/is_pd_adapter` | `false` | `-r--r-----` | 未知 | 对端是否由该驱动识别为 PD | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/modalias` | `of:Nmca_strategy_pd_authT(null)Cmca,strategy_pd_auth` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/name` | 空 | `-r--r-----` | 未知 | PD 认证/策略名字字段 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/request_vdm_cmd` | `0,Null` | `-rw-rw-r--` | 未知 | PD VDM 命令接口 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/uevent` | `DRIVER=strategy_pd_auth OF_NAME=mca_strategy_pd_auth OF_FULLNAME=/soc/mca_strat…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/verified` | `0` | `-rw-rw-r--` | 未知 | PD 对端验证状态或控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_pd_auth/verify_process` | `0` | `-rw-rw-r--` | 未知 | PD 验证流程状态或控制 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/cp_path_enable` | `div4_m=1 div4_s=1 div2_m=1 div2_s=1 div1_m=1 div1_s=1` | `-rw-rw-r--` | 未知 | 按倍率及主从分组的路径使能 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/current_limit` | `div4_s=0 div4_m=0 div2_s=0 div2_m=0 div1_s=0 div1_m=0` | `-rw-rw-r--` | 未知 | 快充电荷泵分模式电流限制 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/current_ration` | `0` | `-rw-rw-r--` | 未知 | 快充电流比例字段，原节点拼写 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/fake_pps_ptf` | `0` | `-rw-rw-r--` | 未知 | PPS PTF 调试覆盖 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/modalias` | `of:Nmca_strategy_quick_chargeT(null)Cmca,quick_charger` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/mode_enable` | `div4_en=1 div2_en=1 div1_en=1` | `-rw-rw-r--` | 未知 | 按倍率分组的模式使能 | 高 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/power_max` | `0` | `-r--r-----` | 未知 | 驱动显示的最大功率，单位待核实 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/quick_charge_type` | `0` | `-r--r-----` | 未知 | 驱动快充类型枚举 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/uevent` | `DRIVER=strtategy-quick-charge OF_NAME=mca_strategy_quick_charge OF_FULLNAME=/so…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/vfc_iout` | `0` | `-r--r-----` | 未知 | VFC 路径输出电流，单位待核实 | 低 |
| `/sys/devices/platform/soc/soc:mca_strategy_quick_charge/volt_dec` | `0` | `-rw-rw-r--` | 未知 | 快充电压降低参数 | 高 |
| `/sys/devices/platform/soc/soc:mca_vbat_ovp_mon/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:mca_vbat_ovp_mon/fake_vbat_for_debug` | `-22` | `-rw-rw-r--` | 未知 | 电池过压监控用的调试电压 | 高 |
| `/sys/devices/platform/soc/soc:mca_vbat_ovp_mon/fake_vbat_override` | `-22` | `-rw-rw-r--` | 未知 | 替换保护逻辑所用的电池电压 | 高 |
| `/sys/devices/platform/soc/soc:mca_vbat_ovp_mon/modalias` | `of:Nmca_vbat_ovp_monT(null)Cmca,vbat_ovp_monitor` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:mca_vbat_ovp_mon/uevent` | `DRIVER=mca_vbat_ovp_monitor OF_NAME=mca_vbat_ovp_mon OF_FULLNAME=/soc/mca_vbat_…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
| `/sys/devices/platform/soc/soc:qcom,pmic_glink/driver_override` | `(null)` | `-rw-r--r--` | 未知 | 覆盖驱动匹配 | 高 |
| `/sys/devices/platform/soc/soc:qcom,pmic_glink/modalias` | `of:Nqcom,pmic_glinkT(null)Cqcom,qti-pmic-glink` | `-r--r--r--` | 未知 | 设备匹配标识 | 低 |
| `/sys/devices/platform/soc/soc:qcom,pmic_glink/uevent` | `DRIVER=pmic_glink OF_NAME=qcom,pmic_glink OF_FULLNAME=/soc/qcom,pmic_glink OF_C…` | `-rw-r--r--` | 未知 | 内核设备事件和属性 | 中 |
