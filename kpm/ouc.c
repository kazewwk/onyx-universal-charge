/* SPDX-License-Identifier: GPL-2.0-or-later */
/*
 * Uses the SukiSU KernelPatch SDK (GPL-2.0-or-later headers).
 * SukiSU-Nova/SukiSU_KernelPatch_patch@1c5b608916357ac86a94cc736e235db1fac4a29d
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

KPM_NAME("ouc");
KPM_VERSION("0.1.0");
KPM_LICENSE("GPL v2");
KPM_AUTHOR("OUC contributors");
KPM_DESCRIPTION("Lease-scoped fixed PD, QC2 and QC3 Buck current defaults for onyx");

#define BUCK_MODULE "mca_strategy_buckchg:"
#define NS_PER_MS 1000000ULL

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

static unsigned int state_lock;
static struct ouc_limits limits;
static uint64_t deadline_ns;
static uint64_t apply_count;
static uint64_t skip_count;
static unsigned int monitor_calls;
static bool sig_ok;
static bool hooked;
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

static long ouc_control(const char *args, char __user *out_msg, int outlen)
{
    struct ouc_request request;
    enum ouc_command_kind kind = ouc_parse(args, &request);
    unsigned long flags;
    long result = 0;

    (void)out_msg;
    (void)outlen;
    if (kind == OUC_INVALID)
        return -EINVAL;
    if (kind == OUC_STATUS)
        return ouc_status();
    if (kind == OUC_SKIPS)
        return ouc_skips();

    flags = lock_state();
    if (stopping) {
        result = -ESHUTDOWN;
    } else if (kind == OUC_OFF || !request.limits.mask) {
        deadline_ns = 0;
        limits.mask = 0;
    } else {
        limits = request.limits;
        deadline_ns = mono_ns() + request.ttl_ms * NS_PER_MS;
    }
    unlock_state(flags);
    return result;
}

static long ouc_exit(void *reserved)
{
    volatile struct buck_defaults *info;
    unsigned long flags;
    unsigned int pending;

    (void)reserved;
    if (!hooked)
        return 0;

    flags = lock_state();
    stopping = true;
    deadline_ns = 0;
    limits.mask = 0;
    pending = monitor_calls;
    unlock_state(flags);

    /* Keep the after hook installed until any invocation that could have written has returned. */
    while (pending) {
        sleep_ms(10);
        flags = lock_state();
        pending = monitor_calls;
        unlock_state(flags);
    }
    if (sync_tasks) {
        /* Drain callbacks already read from the chain before releasing its trampoline. */
        hook_unwrap_remove(monitor_fn, before_monitor, after_monitor, 0);
        sync_tasks();
    }
    hook_unwrap(monitor_fn, before_monitor, after_monitor);

    info = *info_slot;
    if (info == initial_info && signature_matches(info, true, false))
        restore_factory(info);
    else
        pr_err("ouc: unload signature or pointer mismatch; skipped final restore\n");

    pr_info("ouc: monitor hook removed\n");
    return 0;
}

KPM_INIT(ouc_init);
KPM_CTL0(ouc_control);
KPM_EXIT(ouc_exit);
