/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef OUC_MCA_H
#define OUC_MCA_H

/*
 * Read-mostly mirror of struct mca_quick_charge_info, the argument of the
 * quick charge strategy's mca_qc_quick_charge_regulation(). Plain C types
 * only, so the host tests compile the same layout and _Static_asserts.
 *
 * Source: drivers/power/supply/mca/mca_strategy/strategy_charger/inc/
 * mca_quick_charger.h ("QH"), struct mca_quick_charge_info (QH:451-579) and
 * struct mca_quick_charge_process_data (QH:365-432). Array sizes from the MCA
 * headers: FG_IC_MAX = FG_SITE_MAX = 4 (platform_fg_ic_ops.h), CHG_MODE_MAX = 3,
 * MCA_QUICK_CHG_CH_MAX = 2, MCA_QUICK_CHG_CP_MODE_MAX = 3, CP_ROLE_MAX = 3,
 * ADAPTER_CAP_MAX_NR = 7, struct adapter_power_cap = 5 ints (protocol_class.h).
 *
 * Kernel types before the DT block are GKI android15-6.6 arm64 KMI sizes with
 * CONFIG_ANDROID_KABI_RESERVE=y and CONFIG_ANDROID_VENDOR_OEM_DATA=y (both
 * default y) and no LOCKDEP, DEBUG_MUTEXES, DEBUG_SPINLOCK or PREEMPT_RT:
 *   work_struct 48 = data 8 + entry 16 + func 8 + 2 KABI u64
 *   timer_list  56 = entry 16 + expires 8 + function 8 + flags 4 (+4) + 2 KABI
 *   delayed_work 136 = work 48 + timer 56 + wq 8 + cpu 4 (+4) + 2 KABI
 *   notifier_block 24, mutex 48 = owner 8 + wait_lock 4 + osq 4 + wait_list 16
 *                                 + ANDROID_OEM_DATA_ARRAY(1, 2)
 * Only the fields after thermal_flip_voter are read, and that pointer is
 * 8-aligned whatever these sizes are, so everything from there on depends on
 * MCA headers only. The absolute offset is cross-checked at run time by a DT
 * value signature and by proc_data.thermal_cur, which the driver points at
 * info->thermal_cur[CHG_MODE_DIV2] for QC3 B (Q:846-863, Q:2153-2160).
 */

struct ouc_gki_delayed_work {
    unsigned long long opaque[17];
};

struct ouc_gki_notifier_block {
    unsigned long long opaque[3];
};

struct ouc_gki_mutex {
    unsigned long long opaque[6];
};

struct ouc_mca_volt_step_para {
    int volt_ratio;
    int cur_gap;
    int vstep_ratio;
};

struct ouc_mca_batt_para_info {
    int temp_para_size;
    void *temp_info;
};

struct ouc_mca_vfc_para {
    int support_cp_vfc;
    int vfc_para_size;
    int iout_fsw_map[15][2];
};

struct ouc_mca_adp_info {
    int adp_mode;
    int cap_info[5];
};

struct ouc_mca_ibus_queue {
    int data[20];
    int count;
    int index;
    unsigned int sum;
    int avg;
};

/* struct mca_quick_charge_process_data, QH:365-432 */
struct ouc_mca_proc_data {
    int adp_type;
    int charge_flag;
    int type_chg;
    int temp_hys_en;
    int parall_temp_hys_en[4];
    int total_err;
    int error_num[3];
    int cur_protocol;
    int work_mode;
    int cur_cp_mode;
    int cur_work_cp;
    int adp_mode;
    int adp_mode_power[3];
    int ui_power;
    int max_power;
    int quick_charge_type;
    int cur_adp_volt;
    int cur_adp_cur;
    int min_adp_volt;
    int max_adp_volt;
    int max_adp_curr;
    int max_ibat_final;
    int cur_max_ibat;
    int max_adap_ibat;
    int ratio;
    int delta_volt;
    int delta_ibat;
    int single_curr;
    int max_curr;
    int open_path;
    int multi_ibus_th;
    int again_multi_ibus_th;
    int dual_cp_count;
    int ibus_inc;
    int ibus_dec;
    int temp_max_cur[4];
    int temp_max_fv[4];
    int vbat[4];
    int parall_vbat[4];
    int ibat[4];
    int parall_ibat[4];
    int soc;
    int ibat_total;
    int vbus;
    int ibus;
    int adp_info_index[3];
    int cur_adp_index;
    void *thermal_cur;
    void *cp_path_enable;
    int temp_para_index[4];
    int parall_temp_para_index[4];
    int cur_stage[4];
    int parall_cur_stage[4];
    int ffc_flag;
    int parall_zone_changed[4];
    int zone_changed;
    int vfc_iout;
    int ibus_compensation;
    struct ouc_mca_adp_info adp_info[7];
    void *cur_volt_para[4];
    void *cur_volt_paraller[4];
    int secure_info[2];
    struct ouc_mca_ibus_queue ibus_queue;
    int sw_ocp_curr;
    unsigned char cp_iic_ok;
    unsigned char stop_charging;
};

/* DT block right after is_platform_qc (QH:502-513), parsed at Q:4535-4570. */
enum {
    OUC_MCA_DT_QC3_VBUS,            /* qc3_max_vbus_limit_mv */
    OUC_MCA_DT_QC3P5_VBUS,          /* qc3p5_max_vbus_limit_mv */
    OUC_MCA_DT_QC3_IBAT,            /* qc3_ibat_max_limit_ma */
    OUC_MCA_DT_QC3_IBUS,            /* qc3_max_ibus_limit_ma */
    OUC_MCA_DT_QC3P5_IBUS,          /* qc3p5_max_ibus_limit_ma */
    OUC_MCA_DT_QC3P5_IBAT,          /* qc3p5_max_ibat_limit_ma */
    OUC_MCA_DT_QC_TAPER_FCC,        /* qc_taper_fcc_ma */
    OUC_MCA_DT_PPS_TAPER_FCC,       /* pps_taper_fcc_ma */
    OUC_MCA_DT_PPS_MIDDLE_TAPER,    /* pps_middle_taper_fcc_ma */
    OUC_MCA_DT_PPS_HIGH_TAPER,      /* pps_high_taper_fcc_ma */
    OUC_MCA_DT_QC_TAPER_SOC,        /* qc_taper_soc_thr */
    OUC_MCA_DT_FV_HYS,              /* quick_chg_fv_hys */
    OUC_MCA_DT_COUNT,
};

static const int ouc_mca_dt_signature[OUC_MCA_DT_COUNT] = {
    9500, 10000, 5000, 2500, 2200, 4400, 3250, 2400, 2500, 2500, 89, 1,
};

/* struct mca_quick_charge_info up to proc_data; later fields are never read. */
struct ouc_mca_quick_charge_info {
    void *dev;
    void *input_suspend_voter;
    void *buck_input_voter;
    void *buck_charge_curr_voter;
    void *term_volt_voter;
    void *flip_charge_curr_voter;
    unsigned char master_batt_close;
    int base_close_curr;
    struct ouc_gki_delayed_work monitor_work;
    struct ouc_gki_delayed_work pps_ptf_work;
    struct ouc_gki_delayed_work vfc_work;
    struct ouc_gki_notifier_block shutdown_notifier;
    struct ouc_gki_mutex data_lock;
    void *voter[6];
    void *chg_disable_voter;
    void *chg_en_voter;
    void *single_chg_cur_voter;
    void *multi_chg_cur_voter;
    int support_ichg_cutoff_priority;
    int mult_to_single_count;
    int mult_to_single_cnt;
    void *thermal_flip_voter;
    int target_thermal_flip;
    int smartchg_delta_fv;          /* smartchg_data.delta_fv */
    int smartchg_delta_ichg;
    int smartchg_pwr_boost_state;
    int smartchg_fcc;
    int batt_type;
    int cp_type;
    int min_vbat;
    int max_vbat;
    int recharge_vbat;
    int die_temp_max;
    int adp_temp_max;
    int en_buck_parallel_chg;
    int fv_hys_delta_mv;
    int curr_terminate_ratio;
    int buck_icl_fcc_curr[2];
    int div_delta_ibat[3];
    int div_delta_volt[3];
    int div_single_curr[3];
    int div_max_curr[3];
    int open_path_th[3];
    int multi_ibus_th[3];
    int again_multi_ibus_th[3];
    int ibus_inc_hysteresis[3];
    int ibus_dec_hysteresis[3];
    int ibus_compensation[3];
    int support_mode;
    int max_power;
    int ui_max_power_limit;
    unsigned char is_platform_qc;
    int qc_dt[OUC_MCA_DT_COUNT];
    int qc_normal_charge_fv_max_mv;
    int qc3_taper_vol_hys;
    int qc3p5_taper_vol_hys;
    int pps_taper_vol_hys;
    int fc2_taper_timer;
    int hardware_cv;
    int support_cancel_compensation;
    int pmic_chg_need_fixed_volt;
    int max_vbat_threshold;
    int has_gbl_batt_para;
    unsigned char taper_done_no_retry;
    unsigned char pd_switch_to_pmic;
    struct ouc_mca_volt_step_para vstep_para[16];
    struct ouc_mca_batt_para_info batt_para[4];
    struct ouc_mca_batt_para_info base_flip_para[4];
    struct ouc_mca_vfc_para vfc_para;
    int online;
    int cur_support_mode;
    int thermal_cur[3][2];
    struct ouc_mca_proc_data proc_data;
};

#define OUC_MCA_OFF(field) __builtin_offsetof(struct ouc_mca_quick_charge_info, field)

_Static_assert(sizeof(struct ouc_gki_delayed_work) == 136, "GKI delayed_work");
_Static_assert(sizeof(struct ouc_gki_mutex) == 48, "GKI mutex");
_Static_assert(sizeof(struct ouc_mca_proc_data) == 752, "process data size");
_Static_assert(OUC_MCA_OFF(monitor_work) == 56, "monitor_work");
_Static_assert(OUC_MCA_OFF(data_lock) == 488, "data_lock");
_Static_assert(OUC_MCA_OFF(thermal_flip_voter) == 632, "thermal_flip_voter (8-aligned anchor)");
_Static_assert(OUC_MCA_OFF(smartchg_delta_fv) == 644, "smartchg_data.delta_fv");
_Static_assert(OUC_MCA_OFF(is_platform_qc) == 840, "is_platform_qc");
_Static_assert(OUC_MCA_OFF(qc_dt) == 844, "qc3_max_vbus_limit_mv");
_Static_assert(OUC_MCA_OFF(qc_dt[OUC_MCA_DT_FV_HYS]) == 888, "quick_chg_fv_hys");
_Static_assert(OUC_MCA_OFF(qc_normal_charge_fv_max_mv) == 892, "qc_normal_charge_fv_max_mv");
_Static_assert(OUC_MCA_OFF(vstep_para) == 936, "vstep_para");
_Static_assert(OUC_MCA_OFF(batt_para) == 1128, "batt_para");
_Static_assert(OUC_MCA_OFF(vfc_para) == 1256, "vfc_para");
_Static_assert(OUC_MCA_OFF(thermal_cur) == 1392, "thermal_cur");
_Static_assert(OUC_MCA_OFF(thermal_cur[1]) == 1400, "thermal_cur[CHG_MODE_DIV2]");
_Static_assert(OUC_MCA_OFF(proc_data) == 1416, "proc_data");
_Static_assert(OUC_MCA_OFF(proc_data.charge_flag) == 1420, "proc_data.charge_flag");
/* Safe exit: an int between adp_type (1416, read by the QC3 B check) and the witnessed cur_protocol (1464) */
_Static_assert(OUC_MCA_OFF(proc_data.total_err) == 1448, "proc_data.total_err");
_Static_assert(OUC_MCA_OFF(proc_data.error_num[2]) + 4 == OUC_MCA_OFF(proc_data.cur_protocol),
               "only ints between total_err and cur_protocol");
_Static_assert(OUC_MCA_OFF(proc_data.cur_protocol) == 1464, "proc_data.cur_protocol");
_Static_assert(OUC_MCA_OFF(proc_data.work_mode) == 1468, "proc_data.work_mode");
_Static_assert(OUC_MCA_OFF(proc_data.cur_cp_mode) == 1472, "proc_data.cur_cp_mode");
_Static_assert(OUC_MCA_OFF(proc_data.cur_adp_volt) == 1508, "proc_data.cur_adp_volt");
_Static_assert(OUC_MCA_OFF(proc_data.min_adp_volt) == 1516, "proc_data.min_adp_volt");
_Static_assert(OUC_MCA_OFF(proc_data.max_adp_curr) == 1524, "proc_data.max_adp_curr");
_Static_assert(OUC_MCA_OFF(proc_data.ratio) == 1540, "proc_data.ratio");
/* M3: an int between the witnessed ratio (1540) and thermal_cur pointer (1712), only ints in between */
_Static_assert(OUC_MCA_OFF(proc_data.temp_max_cur[0]) == 1584, "proc_data.temp_max_cur[FG_IC_MASTER]");
_Static_assert(OUC_MCA_OFF(proc_data.thermal_cur) == 1712, "proc_data.thermal_cur");
_Static_assert(OUC_MCA_OFF(proc_data.adp_info) == 1824, "proc_data.adp_info");
_Static_assert(OUC_MCA_OFF(proc_data.stop_charging) == 2165, "proc_data.stop_charging");

/* Values the driver uses for an open QC3 B charge pump path. */
enum {
    OUC_MCA_XM_CHARGER_TYPE_HVDCP3_B = 7,   /* enum xm_charger_type, protocol_class.h */
    OUC_MCA_ADAPTER_PROTOCOL_QC = 3,        /* enum adapter_protocol_type */
    OUC_MCA_MODE_DIV_2 = 2,                 /* MCA_QUICK_CHG_MODE_DIV_2 */
    OUC_MCA_CP_MODE_FORWARD_2_1 = 1,        /* enum mca_cp_charge_mode */
    OUC_MCA_STS_CHARGING = 1,               /* MCA_QUICK_CHG_STS_CHARGING */
    OUC_MCA_QC_MIN_ADP_VOLT = 5000,         /* MCA_QUICK_CHG_ADP_DEFAULT_VOLT, Q:2157 */
    OUC_MCA_QC_MAX_ADP_VOLT = 9500,         /* MCA_QUICK_CHG_ADP_QC_MAX_VOLT, Q:2158 */
    OUC_MCA_QC_MAX_ADP_CURR = 2500,         /* MCA_QUICK_CHG_ADP_QC_MAX_CURR, Q:2159 */
    /*
     * MCA_QUICK_CHG_MAX_ERR_COUNT (QH:120): pre charge check refuses to start
     * quick charge while proc_data.total_err is above it (Q:2096-2099).
     * total_err only grows (++), and only exit_charging on unplug clears it
     * with the rest of proc_data (Q:3494-3500, Q:3538-3540).
     */
    OUC_MCA_QC_MAX_ERR_COUNT = 10,
};

/* Plain copy of the fields one hook call looks at. */
struct ouc_mca_view {
    unsigned long info_addr;
    unsigned long thermal_cur_ptr;
    int dt[OUC_MCA_DT_COUNT];
    int is_platform_qc;
    int adp_type;
    int charge_flag;
    int cur_protocol;
    int work_mode;
    int cur_cp_mode;
    int ratio;
    int min_adp_volt;
    int max_adp_volt;
    int max_adp_curr;
    int cur_adp_volt;
    int stop_charging;
    int fv_mv;
    int delta_fv_mv;
    int temp_max_cur;               /* proc_data.temp_max_cur[FG_IC_MASTER], temperature zone IBAT cap */
    int total_err;                  /* proc_data.total_err */
};

static inline int ouc_mca_dt_ok(const struct ouc_mca_view *v)
{
    int i;

    for (i = 0; i < OUC_MCA_DT_COUNT; ++i) {
        if (v->dt[i] != ouc_mca_dt_signature[i])
            return 0;
    }
    return v->is_platform_qc == 0 || v->is_platform_qc == 1;
}

static inline int ouc_mca_is_qc3b(const struct ouc_mca_view *v)
{
    return v->is_platform_qc == 1 && v->adp_type == OUC_MCA_XM_CHARGER_TYPE_HVDCP3_B;
}

/* QC3 B process fields (Q:2153-2160, Q:845-863, Q:3561) must all agree. */
static inline int ouc_mca_witness_ok(const struct ouc_mca_view *v)
{
    return v->thermal_cur_ptr == v->info_addr + OUC_MCA_OFF(thermal_cur[1]) &&
           v->cur_protocol == OUC_MCA_ADAPTER_PROTOCOL_QC && v->work_mode == OUC_MCA_MODE_DIV_2 &&
           v->ratio == OUC_MCA_MODE_DIV_2 && v->cur_cp_mode == OUC_MCA_CP_MODE_FORWARD_2_1 &&
           v->min_adp_volt == OUC_MCA_QC_MIN_ADP_VOLT && v->max_adp_volt == OUC_MCA_QC_MAX_ADP_VOLT &&
           v->max_adp_curr == OUC_MCA_QC_MAX_ADP_CURR && (v->stop_charging == 0 || v->stop_charging == 1);
}

/*
 * The charge pump path is open and stock is regulating it: charge_flag is
 * CHARGING only between a successful open path (Q:2029) and stop (Q:549-550);
 * stop_charging or a failed regulation makes the monitor stop next (Q:3449-3462).
 */
static inline int ouc_mca_regulating(const struct ouc_mca_view *v, int stock_ret)
{
    return v->charge_flag == OUC_MCA_STS_CHARGING && v->stop_charging == 0 && stock_ret == 0;
}

#endif
