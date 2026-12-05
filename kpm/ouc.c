/* SPDX-License-Identifier: GPL-2.0-or-later */
/*
 * Uses the SukiSU KernelPatch SDK (GPL-2.0-or-later headers).
 * SukiSU-Nova/SukiSU_KernelPatch_patch@1c5b608916357ac86a94cc736e235db1fac4a29d
 *
 * Two lease-scoped hooks (commands in ouc-control.h):
 *  - Buck: strategy_buckchg_monitor_workfunc runs with the leased PD / QC2 /
 *    QC3 defaults written into g_buckchg_info and restored right after.
 *  - QC3 B (optional, docs/13_kpm_v2.md 2.2): after the stock
 *    mca_qc_quick_charge_regulation() round, step the adapter by up to 200 mV
 *    with one absolute request (protocol_class_qc_set_volt; a down step asks
 *    199 mV under its target) inside the leased VBUS, IBUS and power caps,
 *    checked against the measured VBUS; a session whose down steps VBUS does
 *    not follow is released to stock. Once one of our up steps went out the
 *    plug is tainted (a raise cannot be undone on device): when the lease
 *    ends (also on unload) or a battery / bus limit is crossed, the round
 *    makes stock leave the charge pump for the rest of the plug (safe exit:
 *    proc_data.total_err = 11 and a nonzero return value). A third hook,
 *    before stock's strategy event handler, clears the plug state on USB
 *    disconnect / connect (optional too). Decisions live in ouc-qc3b.h, the
 *    driver layout in ouc-mca.h. If any of its symbols is missing the Buck
 *    lease still works.
 *    Each decision is logged to dmesg as "ouc: qc3b r=..." when its reason
 *    changes (at most every 2 s) and every 30 s while leased, raised or
 *    tainted; a safe exit as "ouc: QC3 B safe exit (...)".
 */
#include <compiler.h>
#include <hook.h>
#include <kallsyms.h>
#include <kpmodule.h>
#include <kputils.h>
#include <linux/errno.h>
#include <linux/kernel.h>
#include <linux/printk.h>

#include "ouc-control.h"
#include "ouc-qc3b.h"

KPM_NAME("ouc");
KPM_VERSION(OUC_KPM_VERSION_STRING);
KPM_LICENSE("GPL v2");
KPM_AUTHOR("OUC contributors");
KPM_DESCRIPTION("Lease-scoped fixed PD, QC2 and QC3 Buck current defaults and QC3 B charge pump assist for onyx");

#define BUCK_MODULE "mca_strategy_buckchg:"
#define QUICK_MODULE "mca_strategy_quickchg:"
#define NS_PER_MS 1000000ULL
#define QC_PORT 0 /* TYPEC_PORT_0 */
#define CP_MASTER 0 /* CP_ROLE_MASTER */

enum {
    SIGNATURE_COUNT = 23,
    IN_PD = (24 - 12) / 4,
    IN_QC2 = (32 - 12) / 4,
    IN_QC3 = (36 - 12) / 4,
    CHG_PD = (60 - 12) / 4,
    CHG_QC2 = (68 - 12) / 4,
};

struct buck_defaults {
    void *dev;
    int32_t strategy_init_done;
    uint32_t values[SIGNATURE_COUNT];
};

_Static_assert(__builtin_offsetof(struct buck_defaults, dev) == 0, "device offset");
_Static_assert(__builtin_offsetof(struct buck_defaults, values) == 12, "signature offset");
_Static_assert(__builtin_offsetof(struct buck_defaults, values[22]) == 100, "signature end");

static const uint32_t factory[SIGNATURE_COUNT] = {
    0, 0,                                      /* support_multi_buck, batt_type */
    1500, 1600, 1500, 1200, 1600, 1600,        /* in_dcp through in_hvdcp3p5 */
    900, 500, 1000,                            /* in_cdp, in_sdp, in_float */
    2000, 3000, 2000, 2600, 3600, 3600,        /* chg_dcp through chg_hvdcp3p5 */
    900, 500, 1000, 2000, 15, 48,              /* chg_cdp through ffc_temp_high */
};

static volatile struct buck_defaults *volatile *info_slot;
static volatile struct buck_defaults *initial_info;
static void *monitor_fn;
static uint64_t (*mono_ns)(void);
static void (*sleep_ms)(unsigned int);
static void (*sync_tasks)(void);

/* QC3 B: exported MCA class functions plus the static regulation round. */
static void *regulation_fn;
static int (*qc_set_volt)(unsigned int port, int mv);
static int (*cp_bus_voltage)(unsigned int role, int *mv);
static int (*cp_bus_current)(unsigned int role, int *ma);
static int (*fg_voltage)(int *mv);
static int (*fg_current)(int *ua);
static int (*fg_soc)(void); /* optional: without it no SOC up gate and no SOC exit */
static void *(*find_votable)(const char *name);
static int (*votable_result)(void *votable);
static void *event_fn; /* static mca_quick_charge_process_event, the unplug hook */
/* Hook context only (the monitor work never runs twice at once). */
static void *div2_single;
static bool layout_logged;
static struct ouc_qc3b_log qc3b_log;

static unsigned int state_lock;
static struct ouc_limits limits;
static uint64_t deadline_ns;
static uint64_t apply_count;
static uint64_t skip_count;
static unsigned int monitor_calls;
static struct ouc_qc3b_limits qc3b_limits;
static uint64_t qc3b_deadline_ns;
static struct ouc_qc3b_session qc3b_session;
static struct ouc_qc3b_plug qc3b_plug; /* safe exit, per plug (ouc-qc3b.h) */
static unsigned int qc3b_plug_gen;     /* bumped by the unplug hook (qc3b_run drops an older copy) */
static unsigned int regulation_calls;
static unsigned int event_calls;
static bool sig_ok;
static bool hooked;
static bool qc_hooked;
static bool event_hooked;
static bool qc3b_draining; /* unload is walking VBUS back: no new qc3b lease */
static bool stopping;

/* Private ARM64 lock, following the SDK's IRQ-masked fallback in kp_spinlock.c. */
static unsigned long lock_state(void)
{
    unsigned long flags;

    asm volatile("mrs %0, daif\n\t"
                 "msr daifset, #2"
                 : "=r"(flags) : : "memory");
    while (__atomic_exchange_n(&state_lock, 1, __ATOMIC_ACQUIRE)) {
        while (__atomic_load_n(&state_lock, __ATOMIC_RELAXED))
            asm volatile("yield" : : : "memory");
    }
    return flags;
}

static void unlock_state(unsigned long flags)
{
    __atomic_store_n(&state_lock, 0, __ATOMIC_RELEASE);
    asm volatile("msr daif, %0" : : "r"(flags) : "memory");
}

static bool signature_matches(volatile struct buck_defaults *info, bool restore, bool report)
{
    uint32_t observed[SIGNATURE_COUNT];
    bool dev_ok, matches;
    unsigned int i;

    if (is_bad_address((void *)info) || ((uintptr_t)info & 7)) {
        if (report)
            pr_err("ouc: g_buckchg_info is null or invalid; signature unavailable\n");
        return false;
    }

    dev_ok = !is_bad_address(info->dev);
    matches = dev_ok;
    for (i = 0; i < SIGNATURE_COUNT; ++i) {
        if (restore && (i == IN_PD || i == CHG_PD || i == IN_QC2 || i == CHG_QC2 || i == IN_QC3))
            continue;
        observed[i] = info->values[i];
        if (observed[i] != factory[i])
            matches = false;
    }
    if (!matches && report) {
        pr_err("ouc: signature mismatch dev_ok=%d offsets 12..100:"
               " %u %u %u %u %u %u %u %u %u %u %u %u"
               " %u %u %u %u %u %u %u %u %u %u %u\n",
               dev_ok, observed[0], observed[1], observed[2], observed[3], observed[4], observed[5],
               observed[6], observed[7], observed[8], observed[9], observed[10], observed[11],
               observed[12], observed[13], observed[14], observed[15], observed[16], observed[17],
               observed[18], observed[19], observed[20], observed[21], observed[22]);
    }
    return matches;
}

static void restore_factory(volatile struct buck_defaults *info)
{
    info->values[IN_PD] = factory[IN_PD];
    info->values[CHG_PD] = factory[CHG_PD];
    info->values[IN_QC2] = factory[IN_QC2];
    info->values[CHG_QC2] = factory[CHG_QC2];
    info->values[IN_QC3] = factory[IN_QC3];
}

static void before_monitor(hook_fargs1_t *args, void *unused)
{
    volatile struct buck_defaults *info;
    unsigned long flags;

    (void)unused;
    args->local.data0 = 0;
    args->local.data1 = 0;

    flags = lock_state();
    if (stopping)
        goto out;

    args->local.data1 = 1;
    ++monitor_calls;
    info = *info_slot;
    sig_ok = info == initial_info && signature_matches(info, false, false);
    if (!sig_ok) {
        ++skip_count;
        goto out;
    }
    if (!limits.mask || mono_ns() >= deadline_ns)
        goto out;

    args->local.data0 = (uintptr_t)info;
    if (limits.mask & OUC_PD) {
        info->values[IN_PD] = limits.pd_in;
        info->values[CHG_PD] = limits.pd_chg;
    }
    if (limits.mask & OUC_QC2) {
        info->values[IN_QC2] = limits.qc2_in;
        info->values[CHG_QC2] = limits.qc2_chg;
    }
    if (limits.mask & OUC_QC3)
        info->values[IN_QC3] = limits.qc3_in;
    ++apply_count;

out:
    unlock_state(flags);
}

static void after_monitor(hook_fargs1_t *args, void *unused)
{
    unsigned long flags;

    (void)unused;
    if (!args->local.data1)
        return;

    flags = lock_state();
    if (args->local.data0)
        restore_factory((volatile struct buck_defaults *)(uintptr_t)args->local.data0);
    --monitor_calls;
    unlock_state(flags);
}

static void qc3b_view(volatile struct ouc_mca_quick_charge_info *info, struct ouc_mca_view *v)
{
    unsigned int i;

    v->info_addr = (unsigned long)(uintptr_t)info;
    v->thermal_cur_ptr = (unsigned long)(uintptr_t)info->proc_data.thermal_cur;
    for (i = 0; i < OUC_MCA_DT_COUNT; ++i)
        v->dt[i] = info->qc_dt[i];
    v->is_platform_qc = info->is_platform_qc;
    v->adp_type = info->proc_data.adp_type;
    v->charge_flag = info->proc_data.charge_flag;
    v->cur_protocol = info->proc_data.cur_protocol;
    v->work_mode = info->proc_data.work_mode;
    v->cur_cp_mode = info->proc_data.cur_cp_mode;
    v->ratio = info->proc_data.ratio;
    v->min_adp_volt = info->proc_data.min_adp_volt;
    v->max_adp_volt = info->proc_data.max_adp_volt;
    v->max_adp_curr = info->proc_data.max_adp_curr;
    v->cur_adp_volt = info->proc_data.cur_adp_volt;
    v->stop_charging = info->proc_data.stop_charging;
    v->fv_mv = info->qc_normal_charge_fv_max_mv;
    v->delta_fv_mv = info->smartchg_delta_fv;
    v->temp_max_cur = info->proc_data.temp_max_cur[0]; /* FG_IC_MASTER */
    v->total_err = info->proc_data.total_err;
}

/* Once per load, so a layout that differs on the device can be fixed from dmesg. */
static void qc3b_log_layout(const struct ouc_mca_view *v)
{
    pr_warn("ouc: QC3 B layout check failed, assist idle: dt %d %d %d %d %d %d %d %d %d %d %d %d"
            " qc=%d type=%d proto=%d mode=%d ratio=%d cp=%d adp=%d..%d/%d self=%d stop=%d flag=%d\n",
            v->dt[0], v->dt[1], v->dt[2], v->dt[3], v->dt[4], v->dt[5], v->dt[6], v->dt[7], v->dt[8],
            v->dt[9], v->dt[10], v->dt[11], v->is_platform_qc, v->adp_type, v->cur_protocol, v->work_mode,
            v->ratio, v->cur_cp_mode, v->min_adp_volt, v->max_adp_volt, v->max_adp_curr,
            v->thermal_cur_ptr == v->info_addr + OUC_MCA_OFF(thermal_cur[1]), v->stop_charging, v->charge_flag);
}

/* Sleeping reads (I2C / glink, votable mutex): never called with state_lock held. */
static int qc3b_read(struct ouc_qc3b_readings *r)
{
    int ua = 0;

    if (fg_soc)
        r->soc_pct = ouc_qc3b_soc(fg_soc()); /* as stock reads it, Q:155 and Q:256 */
    if (!div2_single)
        div2_single = find_votable("div2_single");
    if (!div2_single)
        return 0;
    if (cp_bus_voltage(CP_MASTER, &r->vbus_mv) || cp_bus_current(CP_MASTER, &r->ibus_ma) ||
        fg_voltage(&r->vbat_mv) || fg_current(&ua))
        return 0;
    r->ibat_ma = -(ua / 1000); /* as mca_quick_charge_update_ibat, Q:139-140 */
    r->ibat_vote_ma = votable_result(div2_single);
    return r->ibat_vote_ma >= 0;
}

/*
 * Diagnostic dmesg line (rate limits in ouc_qc3b_log_due()). Hook context
 * only, never under state_lock; printk does not sleep.
 */
static void qc3b_log_round(const struct ouc_qc3b_session *s, const struct ouc_qc3b_plug *g,
                           const struct ouc_qc3b_observed *seen, const struct ouc_qc3b_lease *lease,
                           const struct ouc_qc3b_readings *r, int reason)
{
    struct ouc_qc3b_diag d;
    int busy = lease->active || (s->base_mv && s->expect_mv > s->base_mv) || g->tainted;

    if (!ouc_qc3b_log_due(&qc3b_log, seen, reason, busy))
        return;
    ouc_qc3b_diag_fill(s, seen, lease, r, reason, &d);
    pr_info("ouc: qc3b r=%d cur=%d base=%d vmax=%d vbus=%d ibus=%d ibat=%d vote=%d tmax=%d cap=%d"
            " vbat=%d fv=%d dfv=%d gain=%d nf=%d rf=%d soc=%d plug=%d\n",
            d.reason, d.cur_mv, d.base_mv, d.vmax_mv, d.vbus_mv, d.ibus_ma, d.ibat_ma, d.vote_ma,
            d.temp_max_cur_ma, d.ibat_cap_ma, d.vbat_mv, d.fv_mv, d.delta_fv_mv, d.gain_ma, d.no_follow,
            d.read_fails, d.soc_pct, g->tainted ? (g->exited ? 2 : 1) : 0);
}

/* Once per exit (a plug exits again only when stock regulates in it again); never under state_lock. */
static void qc3b_log_exit(const struct ouc_qc3b_plug *g, const struct ouc_qc3b_observed *seen,
                          const struct ouc_qc3b_lease *lease, const struct ouc_qc3b_readings *r, int readings_ok,
                          int err_before)
{
    int cap = ouc_qc3b_ibat_cap(r->ibat_vote_ma, seen->temp_max_cur_ma);

    if (g->err_set)
        pr_warn("ouc: QC3 B safe exit (%s, #%d): vbus=%d ibus=%d vbat=%d ibat=%d cap=%d soc=%d fv=%d dfv=%d"
                " vmax=%d lease=%d rd=%d total_err %d -> %d, quick charge stops until unplug\n",
                ouc_qc3b_trigger_name(g->trigger), g->exits, r->vbus_mv, r->ibus_ma, r->vbat_mv, r->ibat_ma, cap,
                r->soc_pct, seen->fv_mv, seen->delta_fv_mv, ouc_qc3b_vmax(lease), lease->active, readings_ok,
                err_before, OUC_MCA_QC_MAX_ERR_COUNT + 1);
    else
        pr_warn("ouc: QC3 B safe exit (%s, #%d): vbus=%d ibus=%d vbat=%d ibat=%d cap=%d soc=%d fv=%d dfv=%d"
                " vmax=%d lease=%d rd=%d total_err not written (witness), quick charge stops this round\n",
                ouc_qc3b_trigger_name(g->trigger), g->exits, r->vbus_mv, r->ibus_ma, r->vbat_mv, r->ibat_ma, cap,
                r->soc_pct, seen->fv_mv, seen->delta_fv_mv, ouc_qc3b_vmax(lease), lease->active, readings_ok);
}

/*
 * After the stock round, in its workqueue context. Takes state_lock only to
 * copy state in and out. Returns the value the regulation round reports
 * instead of stock's (safe exit), 0 to keep stock's.
 */
static int qc3b_run(volatile struct ouc_mca_quick_charge_info *info, int before_mv, int stock_ret)
{
    struct ouc_qc3b_session session;
    struct ouc_qc3b_plug plug;
    struct ouc_qc3b_lease lease;
    struct ouc_qc3b_observed seen;
    struct ouc_qc3b_readings r;
    struct ouc_qc3b_plan plan;
    struct ouc_mca_view view;
    unsigned long flags;
    uint64_t now;
    int readings_ok = 0;
    int stepped = 0;
    int was_tainted, trigger;
    int ret = 0;
    unsigned int gen;

    r.vbus_mv = r.ibus_ma = r.vbat_mv = r.ibat_ma = r.ibat_vote_ma = 0;
    r.soc_pct = -1;

    flags = lock_state();
    now = mono_ns();
    session = qc3b_session;
    plug = qc3b_plug;
    gen = qc3b_plug_gen;
    lease.active = qc3b_deadline_ns > now;
    lease.limits = ouc_qc3b_clamp(qc3b_limits);
    unlock_state(flags);

    if (info) {
        qc3b_view(info, &view);
        ouc_qc3b_observe(&view, before_mv, stock_ret, now, &seen);
        if (!layout_logged && (!seen.layout_ok || (seen.qc3b && !seen.witness_ok))) {
            layout_logged = true;
            qc3b_log_layout(&view);
        }
    } else {
        ouc_qc3b_unseen(now, &seen);
    }
    was_tainted = plug.tainted;
    ouc_qc3b_plug_observe(&plug, &seen);
    if (was_tainted && !plug.tainted)
        pr_info("ouc: QC3 B new plug (%s), safe exit disarmed\n", seen.qc3b ? "total_err cleared" : "not QC3 B");
    ouc_qc3b_gate(&session, &seen, &lease, &plan);
    if (plan.need_readings || ouc_qc3b_plug_wants_readings(&plug, &seen))
        readings_ok = qc3b_read(&r);
    if (plan.need_readings)
        ouc_qc3b_decide(&session, &seen, &lease, &r, readings_ok, &plan);
    trigger = ouc_qc3b_safe_check(&plug, &seen, &lease, &r, readings_ok);
    if (trigger) {
        int err_before = 0, err_set = 0;

        ouc_qc3b_safe_plan(&plan); /* no step, no record write this round */
        /*
         * Still inside the monitor work: unplug and forced stops cancel it
         * synchronously before touching proc_data (Q:3488-3500), so the
         * witnessed layout holds for this write.
         */
        if (info && seen.witness_ok) {
            err_before = info->proc_data.total_err;
            if (err_before <= OUC_MCA_QC_MAX_ERR_COUNT)
                info->proc_data.total_err = OUC_MCA_QC_MAX_ERR_COUNT + 1;
            err_set = 1;
        }
        ouc_qc3b_safe_fire(&plug, trigger, err_set);
        if (!stock_ret)
            ret = OUC_QC3B_SAFE_RET; /* a failing stock round stops quick charge already */
        qc3b_log_exit(&plug, &seen, &lease, &r, readings_ok, err_before);
    }
    if (plan.record_mv) {
        /* VBUS did not follow our last step: record what it shows (never a step on top). */
        if (info && ouc_qc3b_record_safe(seen.cur_mv, plan.record_mv) &&
            info->proc_data.cur_adp_volt == seen.cur_mv)
            info->proc_data.cur_adp_volt = plan.record_mv;
        else
            plan.record_mv = 0;
    }
    if (plan.target_mv && info &&
        ouc_qc3b_request_safe(seen.cur_mv, plan.target_mv, plan.request_mv,
                              lease.active ? lease.limits.vmax_mv : 0)) {
        /*
         * Absolute request; sleeps ~50 ms per 200 mV while VBUS settles
         * (P:205-263). A down step requests 199 mV under its target so the
         * ADSP's truncating division sends one pulse (ouc-qc3b.h); the record
         * is always the target.
         */
        stepped = qc_set_volt(QC_PORT, plan.request_mv) == 0;
        if (stepped && info->proc_data.cur_adp_volt == seen.cur_mv)
            info->proc_data.cur_adp_volt = plan.target_mv;
    }
    ouc_qc3b_finish(&session, &seen, &plan, stepped, &r, readings_ok);
    was_tainted = plug.tainted;
    ouc_qc3b_plug_finish(&plug, &seen, &plan, stepped);
    if (!was_tainted && plug.tainted)
        pr_info("ouc: QC3 B plug raised (up step to %d mV went out), safe exit armed\n", plan.target_mv);

    flags = lock_state();
    /*
     * An unplug event during this round (stock's disconnect waits for the
     * round in cancel_delayed_work_sync, Q:3490) already started a new plug:
     * this copy belongs to the old one and must not bring its taint back.
     */
    if (gen == qc3b_plug_gen) {
        qc3b_session = session;
        qc3b_plug = plug;
    }
    if (plan.skip)
        ++skip_count;
    unlock_state(flags);

    qc3b_log_round(&session, &plug, &seen, &lease, &r, plan.reason);
    return ret;
}

static void before_regulation(hook_fargs1_t *args, void *unused)
{
    volatile struct ouc_mca_quick_charge_info *info =
        (volatile struct ouc_mca_quick_charge_info *)(uintptr_t)args->arg0;
    unsigned long flags;

    (void)unused;
    args->local.data0 = 0; /* info, 0 when unusable */
    args->local.data1 = 0; /* counted in regulation_calls */
    args->local.data2 = 0; /* cur_adp_volt on entry */

    flags = lock_state();
    if (!stopping) {
        ++regulation_calls;
        args->local.data1 = 1;
    }
    unlock_state(flags);
    if (!args->local.data1 || is_bad_address((void *)info) || ((uintptr_t)info & 7))
        return;
    args->local.data0 = (uintptr_t)info;
    args->local.data2 = (uint32_t)info->proc_data.cur_adp_volt;
}

static void after_regulation(hook_fargs1_t *args, void *unused)
{
    unsigned long flags;
    int ret;

    (void)unused;
    if (!args->local.data1)
        return;

    ret = qc3b_run((volatile struct ouc_mca_quick_charge_info *)(uintptr_t)args->local.data0,
                   (int)(uint32_t)args->local.data2, (int)args->ret);
    /*
     * Safe exit: the SDK's _transit4 runs the after callbacks on fargs and
     * then returns fargs.ret to the caller (kernel/base/hook.c), so the
     * monitor sees this value as the regulation result (Q:3448, Q:3452).
     */
    if (ret)
        args->ret = (uint64_t)(int64_t)ret;

    flags = lock_state();
    --regulation_calls;
    unlock_state(flags);
}

/*
 * Before stock's strategy event handler mca_quick_charge_process_event(event,
 * value, data) (Q:3502), from whatever context stock sends events in: a USB
 * disconnect or connect starts a new plug (ouc_qc3b_unplug()). Only our own
 * state under state_lock: no MCA field, `data` untouched, no sleep. On
 * disconnect stock then clears is_platform_qc (Q:433), so a round starting
 * later sees no QC3 B, and waits for a round already running before its
 * memset (Q:3490, Q:3538-3541); that round drops its copy (qc3b_plug_gen).
 */
static void before_event(hook_fargs3_t *args, void *unused)
{
    unsigned long flags;
    int event = (int)args->arg0;
    int cleared;

    (void)unused;
    if (!ouc_qc3b_plug_event(event))
        return;

    flags = lock_state();
    if (stopping) {
        unlock_state(flags);
        return;
    }
    ++event_calls;
    cleared = ouc_qc3b_unplug(&qc3b_session, &qc3b_plug, event);
    ++qc3b_plug_gen;
    unlock_state(flags);

    if (cleared)
        pr_info("ouc: QC3 B unplug, plug state cleared\n");

    flags = lock_state();
    --event_calls;
    unlock_state(flags);
}

/* Exported names are unique; prefer the owning module, then any. */
static unsigned long lookup_export(const char *qualified, const char *name)
{
    unsigned long addr = kallsyms_lookup_name(qualified);

    return addr ? addr : kallsyms_lookup_name(name);
}

#define EXPORTED(module, name) lookup_export(module ":" name, name)

static void qc3b_install(void)
{
    int err;

    ouc_qc3b_init(&qc3b_session);
    ouc_qc3b_plug_init(&qc3b_plug);
    ouc_qc3b_log_init(&qc3b_log);
    regulation_fn = (void *)kallsyms_lookup_name(QUICK_MODULE "mca_qc_quick_charge_regulation");
    qc_set_volt = (typeof(qc_set_volt))EXPORTED("mca_protocol_qc_class", "protocol_class_qc_set_volt");
    cp_bus_voltage = (typeof(cp_bus_voltage))EXPORTED("mca_platform_cp_class", "platform_class_cp_get_bus_voltage");
    cp_bus_current = (typeof(cp_bus_current))EXPORTED("mca_platform_cp_class", "platform_class_cp_get_bus_current");
    fg_voltage = (typeof(fg_voltage))EXPORTED("mca_strategy_fg_class", "strategy_class_fg_ops_get_voltage");
    fg_current = (typeof(fg_current))EXPORTED("mca_strategy_fg_class", "strategy_class_fg_ops_get_current");
    find_votable = (typeof(find_votable))EXPORTED("mca_common", "mca_find_votable");
    votable_result = (typeof(votable_result))EXPORTED("mca_common", "mca_get_effective_result");
    if (!regulation_fn || !qc_set_volt || !cp_bus_voltage || !cp_bus_current || !fg_voltage || !fg_current ||
        !find_votable || !votable_result) {
        pr_warn("ouc: QC3 B assist off, symbols missing (reg=%d volt=%d cp=%d/%d fg=%d/%d vote=%d/%d)\n",
                !!regulation_fn, !!qc_set_volt, !!cp_bus_voltage, !!cp_bus_current, !!fg_voltage,
                !!fg_current, !!find_votable, !!votable_result);
        return;
    }
    /* Exported next to get_voltage / get_current (mca_strategy_fg_class.c:63-70). */
    fg_soc = (typeof(fg_soc))EXPORTED("mca_strategy_fg_class", "strategy_class_fg_ops_get_soc");
    if (!fg_soc)
        pr_warn("ouc: strategy_class_fg_ops_get_soc missing: no SOC up gate, no SOC safe exit\n");

    err = hook_wrap1(regulation_fn, before_regulation, after_regulation, NULL);
    if (err) {
        pr_warn("ouc: QC3 B regulation hook failed (%d), assist off\n", err);
        return;
    }
    qc_hooked = true;
    pr_info("ouc: QC3 B regulation hook installed, lease off\n");

    /* Static, registered as the quick charge strategy's event callback (Q:5682); no after callback. */
    event_fn = (void *)kallsyms_lookup_name(QUICK_MODULE "mca_quick_charge_process_event");
    err = event_fn ? hook_wrap3(event_fn, before_event, NULL, NULL) : 0;
    if (!event_fn || err) {
        pr_warn("ouc: no unplug hook: a raised plug's safe exit can carry over to the next QC3 B plug"
                " (symbol=%d err=%d)\n",
                !!event_fn, err);
        return;
    }
    event_hooked = true;
    pr_info("ouc: QC3 B unplug hook installed\n");
}

static long ouc_init(const char *args, const char *event, void *reserved)
{
    int err;

    (void)args;
    (void)event;
    (void)reserved;
    if (!kallsyms_lookup_name) {
        pr_err("ouc: kallsyms_lookup_name unavailable\n");
        return -ENOENT;
    }

    info_slot = (typeof(info_slot))kallsyms_lookup_name(BUCK_MODULE "g_buckchg_info");
    monitor_fn = (void *)kallsyms_lookup_name(BUCK_MODULE "strategy_buckchg_monitor_workfunc");
    mono_ns = (typeof(mono_ns))kallsyms_lookup_name("ktime_get_mono_fast_ns");
    sleep_ms = (typeof(sleep_ms))kallsyms_lookup_name("msleep");
    sync_tasks = (typeof(sync_tasks))kallsyms_lookup_name("synchronize_rcu_tasks");
    if (!info_slot || !monitor_fn || !mono_ns || !sleep_ms) {
        pr_err("ouc: required symbols for Buck, clock or teardown unavailable\n");
        return -ENOENT;
    }

    initial_info = *info_slot;
    if (!signature_matches(initial_info, false, true))
        return -EINVAL;

    sig_ok = true;
    err = hook_wrap1(monitor_fn, before_monitor, after_monitor, NULL);
    if (err) {
        sig_ok = false;
        pr_err("ouc: monitor hook failed (%d)\n", err);
        return err < 0 ? err : -err;
    }

    hooked = true;
    pr_info("ouc: monitor hook installed, lease off\n");
    qc3b_install();
    return 0;
}

/*
 * ksud passes no output buffer (out_msg == NULL, outlen == 0) and prints the
 * return value, so status is a non-negative bit field (see ouc-control.h).
 * ctl0 runs under rcu_read_lock(): nothing here may sleep or touch user memory.
 */
static long ouc_status(void)
{
    unsigned long flags;
    uint64_t now;
    long word = 0;

    flags = lock_state();
    now = mono_ns();
    if (sig_ok)
        word |= OUC_ST_SIG_OK;
    if (hooked && !stopping)
        word |= OUC_ST_HOOKED;
    if (limits.mask && deadline_ns > now) {
        word |= OUC_ST_LEASE;
        if (limits.mask & OUC_PD)
            word |= OUC_ST_PD;
        if (limits.mask & OUC_QC2)
            word |= OUC_ST_QC2;
        if (limits.mask & OUC_QC3)
            word |= OUC_ST_QC3;
    }
    if (qc3b_deadline_ns > now)
        word |= OUC_ST_QC3B_LEASE;
    if (ouc_qc3b_active(&qc3b_session, now))
        word |= OUC_ST_QC3B_ACTIVE;
    word |= (long)(apply_count & OUC_ST_APPLY_MASK) << OUC_ST_APPLY_SHIFT;
    unlock_state(flags);
    return word;
}

static long ouc_skips(void)
{
    unsigned long flags;
    uint64_t skipped;

    flags = lock_state();
    skipped = skip_count;
    unlock_state(flags);
    return skipped > 0x7fffffffULL ? 0x7fffffffL : (long)skipped;
}

static long ouc_qc3b_status(void)
{
    unsigned long flags;
    long word;

    flags = lock_state();
    word = ouc_qc3b_report(&qc3b_session, mono_ns());
    unlock_state(flags);
    return word;
}

static long ouc_control(const char *args, char __user *out_msg, int outlen)
{
    struct ouc_request request;
    /* qc_hooked is final once init returns, before any control call. */
    enum ouc_command_kind kind = ouc_supported(ouc_parse(args, &request), qc_hooked);
    unsigned long flags;
    long result = 0;

    (void)out_msg;
    (void)outlen;
    switch (kind) {
    case OUC_INVALID:
        return -EINVAL;
    case OUC_STATUS:
        return ouc_status();
    case OUC_SKIPS:
        return ouc_skips();
    case OUC_QC3B_INFO:
        return ouc_qc3b_status();
    case OUC_VERSION:
        return OUC_KPM_VERSION_CODE;
    default:
        break;
    }

    flags = lock_state();
    if (stopping || (kind == OUC_QC3B && qc3b_draining)) {
        result = -ESHUTDOWN;
    } else if (kind == OUC_OFF) {
        deadline_ns = 0;
        limits.mask = 0;
        qc3b_deadline_ns = 0;
    } else if (kind == OUC_QC3B_OFF) {
        qc3b_deadline_ns = 0;
    } else if (kind == OUC_QC3B) {
        qc3b_limits = ouc_qc3b_clamp(request.qc3b);
        qc3b_deadline_ns = mono_ns() + request.ttl_ms * NS_PER_MS;
    } else if (!request.limits.mask) {
        deadline_ns = 0;
        limits.mask = 0;
    } else {
        limits = request.limits;
        deadline_ns = mono_ns() + request.ttl_ms * NS_PER_MS;
    }
    unlock_state(flags);
    return result;
}

/*
 * Unload, before `stopping`: end the QC3 B lease and give the regulation hook
 * up to OUC_QC3B_EXIT_WAIT_MS for what the lease end asks of it
 * (ouc_qc3b_drain_wait()): a tainted plug exits in its next round, total_err
 * 11 then stays in stock's state after the hooks are gone and keeps the
 * charge pump closed until unplug; an untainted session above its base walks
 * back (one step every other round). Sleeps without the lock; new qc3b
 * leases are refused meanwhile. Unplugged or stopped, rounds stop coming and
 * the wait ends 2 s after the last one.
 */
static void qc3b_drain(void)
{
    struct ouc_qc3b_session s;
    struct ouc_qc3b_plug g;
    unsigned long flags;
    unsigned int waited = 0;
    uint64_t now;
    int wait, raised;

    flags = lock_state();
    qc3b_draining = true;
    qc3b_deadline_ns = 0;
    wait = ouc_qc3b_drain_wait(&qc3b_session, &qc3b_plug, mono_ns());
    unlock_state(flags);

    while (wait && waited < OUC_QC3B_EXIT_WAIT_MS) {
        sleep_ms(OUC_QC3B_EXIT_POLL_MS);
        waited += OUC_QC3B_EXIT_POLL_MS;
        flags = lock_state();
        wait = ouc_qc3b_drain_wait(&qc3b_session, &qc3b_plug, mono_ns());
        unlock_state(flags);
    }
    flags = lock_state();
    now = mono_ns();
    s = qc3b_session;
    g = qc3b_plug;
    unlock_state(flags);

    raised = ouc_qc3b_active(&s, now) ? s.expect_mv - s.base_mv : 0;
    if (g.tainted && g.exited && g.err_set)
        pr_info("ouc: QC3 B safe exit done (%s), no quick charge until unplug\n", ouc_qc3b_trigger_name(g.trigger));
    else if (g.tainted && g.exited)
        pr_warn("ouc: QC3 B safe exit done (%s) without total_err, stock may reopen the charge pump\n",
                ouc_qc3b_trigger_name(g.trigger));
    else if (g.tainted)
        pr_warn("ouc: QC3 B raised plug not exited after %u ms (no regulation round), unloading without it\n",
                waited);
    else if (raised && s.released)
        pr_warn("ouc: QC3 B released %d mV above base (down steps not followed), left to stock regulation\n",
                raised);
    else if (raised)
        pr_warn("ouc: QC3 B still %d mV above base after %u ms, left to stock regulation\n", raised, waited);
    else if (waited)
        pr_info("ouc: QC3 B back at base after %u ms\n", waited);
}

static long ouc_exit(void *reserved)
{
    volatile struct buck_defaults *info;
    unsigned long flags;
    unsigned int pending;

    (void)reserved;
    if (!hooked)
        return 0;
    if (qc_hooked)
        qc3b_drain();

    flags = lock_state();
    stopping = true;
    deadline_ns = 0;
    limits.mask = 0;
    qc3b_deadline_ns = 0;
    pending = monitor_calls + regulation_calls + event_calls;
    unlock_state(flags);

    /*
     * Keep the after hooks installed until any invocation that could have
     * written has returned (the unplug hook counts while it runs). A raised
     * plug that qc3b_drain() could not make exit (no regulation round) is
     * left to stock (still within 9.5 V).
     */
    while (pending) {
        sleep_ms(10);
        flags = lock_state();
        pending = monitor_calls + regulation_calls + event_calls;
        unlock_state(flags);
    }
    if (sync_tasks) {
        /* Drain callbacks already read from the chain before releasing its trampoline. */
        hook_unwrap_remove(monitor_fn, before_monitor, after_monitor, 0);
        if (qc_hooked)
            hook_unwrap_remove(regulation_fn, before_regulation, after_regulation, 0);
        if (event_hooked)
            hook_unwrap_remove(event_fn, before_event, NULL, 0);
        sync_tasks();
    }
    hook_unwrap(monitor_fn, before_monitor, after_monitor);
    if (qc_hooked)
        hook_unwrap(regulation_fn, before_regulation, after_regulation);
    if (event_hooked)
        hook_unwrap(event_fn, before_event, NULL);

    info = *info_slot;
    if (info == initial_info && signature_matches(info, true, false))
        restore_factory(info);
    else
        pr_err("ouc: unload signature or pointer mismatch; skipped final restore\n");

    pr_info("ouc: hooks removed\n");
    return 0;
}

KPM_INIT(ouc_init);
KPM_CTL0(ouc_control);
KPM_EXIT(ouc_exit);
