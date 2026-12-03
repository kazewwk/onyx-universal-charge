# MCA 源码初读（阶段 0 用于 0.5 责任表；阶段 3 再详查）

源码：`kazewwk/onyx-crdroid-kernel` 分支 `17.0` 提交 `d0881fd79058`（= 手机上 vendor_dlkm mca_*.ko 的 scmversion），路径 `drivers/power/supply/mca/`。下文行号均指该提交。

## 总体分层

```
用户空间 thermal 服务 ──写温控档位──► mca_charger_thermal（内核）──vote "mca_thermal"──► FCC/ICL voter
                                                     │
  mca_strategy_buckchg / mca_strategy_quickchg（内核，策略：选档、ICL、CP 模式、阶梯/JEITA）
        │                         │                          │
  protocol_pd_class        protocol_qc_class           platform_cp_class ──I2C──► sc8581（内核驱动）
        │                         │
  qcom_adsp_pd_protocol    mca_qcom_subpmic_proxy  ──glink 属性读写──► ADSP 固件（PD 协议栈、HVDCP 脉冲、Buck/AICL 执行）
```

要点：**协议收发与 Buck/AICL 的执行在 ADSP；选哪个档、限多少电流、电荷泵用什么比例，由内核 MCA 策略决定并通过 glink 属性下发。**

## 证据

| 逻辑 | 内核侧决策 | ADSP 侧执行 | 证据 |
|---|---|---|---|
| 适配器类型 / MiPPS 认证 | strategy 按 `XM_CHARGER_TYPE_*` 分支；认证流程开关与结果经属性读写；`mca_pd_auth` 模块 | `PD_PROP_USB_REAL_TYPE`、`PD_PROP_ADAPTER_ID`、`PD_PROP_VERIFY_PROCESS`、`PD_PROP_PD_VERIFIED` | `mca_protocol/protocol_pd/qcom_tcpc/qcom_adsp_pd_protocol.c:180-253` |
| PD 固定档选择 | `stategy_buckchg_is_pdo_9v()` 在 PDO 列表里找 9 V 固定档；`set_fixed_pd_volt` | `PD_PROP_FIXED_PD_VOLT` | `mca_strategy/strategy_charger/mca_strategy_buckchg.c:941-972`；`qcom_adsp_pd_protocol.c:98-108` |
| PPS（APDO）电压/电流 | quickchg 计算目标后调 `protocol_class_set_adapter_volt_and_curr` | `PD_PROP_SELECT_PPS_PDO`；读 `PD_PROP_PDOS`、`PD_PROP_PPS_APDO_MAX`、`PD_PROP_PPS_MAX_CUR`、`PD_PROP_PPS_STATUS` | `mca_strategy_quickchg.c:388,1457`；`qcom_adsp_pd_protocol.c:75-150` |
| QC2/QC3 调压 | `protocol_qc_class` → subpmic proxy `qcom_subpmic_set_qc_volt` / `set_qc3_volt` | `SUBPMIC_PROP_QC_VOLT`、`SUBPMIC_PROP_QC3_VOLT`、`SUBPMIC_PROP_QC_VOLT_CMD`（DP/DM 脉冲由 ADSP/PMIC 执行，推断） | `mca_protocol/protocol_qc/mca_protocol_qc_class.c:78-124`；`mca_qcom_subpmic_proxy/mca_qcom_subpmic_proxy.c:65,235,270,628,752,1269` |
| 电荷泵开关与模式 | quickchg 选 `CP_MODE_FORWARD_1_1/2_1/4_1`，按 `cp_mode_switch_threshold` 切换 | 无（sc8581 走内核 I2C 驱动） | `mca_strategy_quickchg.c:513-516,590-608,658-686,821-871` |
| Buck 输入限流 ICL / AICL | buckchg 的 `input_limit_voter` 汇总各投票（`icl_limit`、`usbicl`、`sdpicl`、`volt_limit`、`input_suspend`…）后 `set_input_curr_lmt` | `SUBPMIC_PROP_INPUT_CURR_LIMIT`、`SUBPMIC_PROP_USB_AICL_CONT_THD`；AICL 算法本身在 PMIC/ADSP（推断） | `mca_strategy_buckchg.c:337-420,1574-1631`；`mca_qcom_subpmic_proxy.c:512-606` |
| 阶梯充电 / FFC / JEITA / 截止 | `mca_buckchg_jeita.c`、quickchg 阶梯表（来自 DT）、`strategy_fg` | `SUBPMIC_PROP_TERM_CURRENT`、`SUBPMIC_PROP_TERM_VOLT`、`SUBPMIC_PROP_CHARGE_CURRENT` | `mca_qcom_subpmic_proxy.c:543-597`；文件 `mca_strategy/strategy_charger/mca_buckchg_jeita.c` |
| 温控降档 | `mca_charger_thermal.c` 按温控档位查表，`mca_vote(voter, "mca_thermal", …)` | — | `mca_strategy/strategy_charger/mca_charger_thermal.c:182-245`；档位由谁写入见报告（SELinux 标签/进程证据） |

## 初读发现的值得在阶段 2 验证的点（不是结论）

1. **第三方 PD 认证等待期的临时限流**：`XM_CHARGER_TYPE_PD` 且开机 > 60 s、认证流程未结束时，投票 `icl_limit = STATEGY_INPUT_DEFAULT_VALUE (100)`，10 s 后 `strategy_buckchg_check_pdsecret_workfunc()` 撤销（`mca_strategy_buckchg.c:1015-1024,3066-3078`；`inc/mca_strategy_buckchg.h:23`）。**只影响插入后约 10 s，不是稳态限流**；阶段 2 需用日志确认实际持续时间。
2. **PD 固定档只认 9 V**：`stategy_buckchg_is_pdo_9v()` 只查找 9 V 固定 PDO。按安全红线第 3 条，不会新增原厂未使用的 12/15/20 V 档；需要验证的是「有 9 V 时是否稳定用上 9 V、电流上限是多少」。
3. ICL 投票的单位与各 client 的取值来自 DT（`/proc/device-tree` 下 mca 节点属性），**阶段 0 只采了 compatible，未导出 mca 节点全部属性** → 用户重新连接手机后补采（只读）。
