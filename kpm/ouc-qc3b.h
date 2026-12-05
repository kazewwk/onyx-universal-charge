/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef OUC_QC3B_H
#define OUC_QC3B_H

/*
 * QC3 B charge pump assist (docs/13_kpm_v2.md 2.2): pure decision logic, no
 * kernel dependencies, so tests/qc3b_test.c runs it with host gcc.
 *
 * One call of the stock mca_qc_quick_charge_regulation() is one round:
 *   ouc_qc3b_observe()  driver fields (ouc_mca_view) -> gate inputs
 *   ouc_qc3b_gate()     everything decidable without sleeping reads
 *   ouc_qc3b_decide()   only when the gate asks for readings
 *   ouc_qc3b_record_safe() / ouc_qc3b_request_safe() last checks before the
 *                       kernel writes cur_adp_volt or calls set_volt
 *   ouc_qc3b_finish()   records the outcome in the session
 * and, per plug rather than per session (safe exit, below):
 *   ouc_qc3b_plug_observe()  before the gate: is this still the raised plug
 *   ouc_qc3b_safe_check()    after the decision: does the plug leave the CP
 *   ouc_qc3b_plug_finish()   an up step that went out taints the plug
 *   ouc_qc3b_unplug()        stock's USB disconnect / connect event: new plug
 * Session and plug are copied out of and back into the KPM's locked state;
 * nothing here sleeps or locks.
 *
 * Rules:
 *  - Readings are taken in every round that may act: leased, or above the
 *    session base, or the plug tainted (safe exit). Down decisions (IBUS, power, IBAT, VBAT, cur > vmax,
 *    VBUS > vmax + 200) and steps back to base ignore the 2 s interval; up
 *    steps keep it. A step in round n allows the next step in round n + 2 at
 *    the earliest, so the round in between always measures the last step.
 *  - Steps never go below the session base. Not raised, a down cause has
 *    nothing to step and reports the hold of the same limit, no step: cur >
 *    vmax or VBUS > vmax + 200 -> 14, IBUS -> 15, power -> 16, IBAT -> 17,
 *    VBAT -> 18 (e.g. a stock record above the lease vmax reads 14, not 12).
 *    Raised, it steps down as reason 9 / 10 / 12.
 *  - An up step targets min(cur + 200, vmax) and needs at least 100 mV of
 *    room (else reason 14), so an off-grid stock record (2 VBAT + delta_volt,
 *    e.g. 8820) still reaches vmax exactly. No up step at SOC >= 85 (reason
 *    23; skipped while SOC cannot be read). Up room: IBUS + gain <= IBUS cap,
 *    and (VBUS + 200) x (IBUS + gain) <= pmax - 500 mW, with the measured
 *    VBUS one pulse higher (a shortened step may still send a full pulse);
 *    the follow check (VBUS moved 100 mV its way) uses the target. Down
 *    steps, the walk back and every grid value stay on the grid through the
 *    record they start from.
 *  - Target and request: the target is the record a step writes to
 *    cur_adp_volt (and checks afterwards); the request is the value given to
 *    set_volt. protocol_class_qc_set_volt is an absolute request (P:205-263,
 *    qcom_subpmic_set_qc_volt): the ADSP keeps its own tracked voltage T,
 *    sends trunc((request - T) / 200) QC3 pulses (C division, toward zero)
 *    and moves T 200 mV per pulse. Stock reaches its record R with upward
 *    requests, so T is in (R - 200, R] at the session base, and each step
 *    keeps that for its target:
 *      up to R + 200 requests R + 200: exactly one pulse;
 *      up shortened to vmax (R + d, 100 <= d < 200) requests R + d: one
 *        pulse if T <= R + d - 200, else none, never above vmax; T does not
 *        move without a pulse, so a short step that sent none never will;
 *      down to R - 200 requests R - 399 (target - 199, never below 5000):
 *        exactly one pulse for every T in (R - 200, R]; requesting the
 *        target itself sends none unless T == R (0.2.2: on device VBUS never
 *        followed a down step);
 *      down shortened to the base (R - d) requests base - 199: one pulse if
 *        T > base, else none, VBUS being at the base already.
 *  - Measured VBUS is trusted over cur_adp_volt: no up step while they differ
 *    by 300 mV or more (reason 13). After a step, the next good readings must
 *    show VBUS moved 100 mV its way; else cur_adp_volt is rolled back to the
 *    200 mV grid value nearest the measured VBUS, within [base, record before
 *    the step]. An unfollowed full up step counts into no_follow (two in a
 *    row: reason 19); a followed up step clears it. Down steps never touch
 *    no_follow, only the release count below.
 *  - At top: an unfollowed short up step (target - record before it < 200,
 *    i.e. onto vmax) is rolled back as above but does not count into
 *    no_follow: it marks the session at top, and every later up check holds
 *    as reason 14 until the session resets. Retrying could not pulse.
 *  - Release: a down step whose check rolls the record back above its target
 *    (VBUS did not move 100 mV down and still shows more than the target)
 *    counts; any other checked down step clears the count. The second in a
 *    row releases the session (reason 21, also in every later round): the
 *    record keeps what the check gave, and no step of any kind follows (up,
 *    down, walk back, witness return) until the session resets (stale gap,
 *    type change, someone else moving cur_adp_volt). It does not stop the
 *    safe exit, which belongs to the plug.
 *  - Without readings: cur > vmax still steps down, and two failed reading
 *    rounds in a row while above base walk back to base. When only the layout
 *    witnesses fail (DT signature and QC3 B type still hold, same info), a
 *    raise of ours still walks back to base.
 *  - No re-anchor: besides a step's target, the record only goes back after
 *    an unfollowed step, to what T still tracks. Moving it to the measured
 *    VBUS without a request would break T in (R - 200, R], and the next up
 *    request could send no pulse or a down pulse. 0.2.1-0.2.2 did that for a
 *    stale high stock record (reason 20); 0.2.3 dropped it, the VBUS match
 *    rule (reason 13) guards the up steps instead.
 *  - Gain (expected IBUS rise per up step): 1100 at session start, then the
 *    IBUS rise a followed up step showed, kept within 900..1500 (on device
 *    1039 and 1095, both at the charger's ~2.37 A limit).
 *  - Safe exit (0.2.4): on device no down request ever moved VBUS (two runs,
 *    80+ requests, ours and stock's), and a raised plug sits at the charger's
 *    current limit with VBUS at 2 VBAT + ~205 mV, so the charge pump current
 *    no longer tapers and stock's taper exit (IBAT < 3250, Q:254-256) cannot
 *    trigger. A raise therefore lasts the whole plug, and safety comes from
 *    leaving the charge pump instead of lowering VBUS:
 *      taint: set when one of our up requests went out (set_volt returned 0).
 *        It belongs to the plug, not the session: stale gaps, stock moving
 *        cur_adp_volt, stock stopping and reopening the path keep it. The
 *        unplug clears it: the KPM hooks stock's strategy event handler
 *        (mca_quick_charge_process_event, Q:3502) and a USB disconnect or
 *        connect event (0x00 / 0x01) resets plug and session
 *        (ouc_qc3b_unplug()). Without that hook, and as a second line, it is
 *        cleared by a regulation round of another type (DT signature holding,
 *        not QC3 B), or, after an exit, by a witnessed round whose
 *        proc_data.total_err is back at 0, or at most 10 when the exit had
 *        raised it to 11: total_err only grows, and only the unplug clears it
 *        (memset of proc_data, Q:3494-3500), so that round is a new plug.
 *        Without the hook a raised plug unplugged before its exit stays
 *        tainted into the next QC3 B plug, which then exits at its first
 *        unleased round.
 *      triggers, tainted plugs only, in every round that sees QC3 B with the
 *        DT signature holding, released or not:
 *        the QC3 B lease has ended (qc3b off, off, TTL expiry, unload): a
 *        raise cannot be undone, so no return to base, no readings needed;
 *        with good readings, at once: SOC > 85; VBAT >= fv - delta_fv - 50;
 *        VBUS > vmax + 200; and each for 3 good rounds in a row (a round
 *        without good readings neither counts nor breaks the run): IBAT >
 *        IBAT cap + 200, IBUS > DT 2500 + 100, VBUS x IBUS > 23 W.
 *      action: total_err set to 11 (MCA_QUICK_CHG_MAX_ERR_COUNT + 1, only
 *        with the witnesses passing) and the regulation round returns
 *        nonzero (-125). The monitor then stops quick charge (Q:3452-3456,
 *        Q:3467-3468): CP off first, stock's default adapter request, the
 *        Buck charger finishes with CV; pre charge check refuses to restart
 *        while total_err > 10 (Q:2096-2099). Reason 22, the step planned in
 *        that round is dropped. The plug is marked exited and does not fire
 *        again, unless stock regulates in it again (the total_err write did
 *        not happen): every such round fires again, and stock gives up
 *        after more than 10 errors anyway.
 *      unload: ends the lease and waits (up to 12 s, while rounds keep
 *        coming) for the round that exits; total_err stays at 11 in stock's
 *        state after the hooks are gone, so stock keeps the CP closed until
 *        unplug.
 *    An untainted plug never exits; its rounds are untouched, and a lease end
 *    there still walks a raise (stock's own record move) back to base.
 */

#include "ouc-control.h"
#include "ouc-mca.h"

enum {
    OUC_QC3B_STEP_MV = 200,          /* one QC3 B step, MCA_QUICK_CHG_QC3B_DEFAULT_VSTEP */
    OUC_QC3B_STEP_MIN_MV = 100,      /* an up step shortened to land on vmax is at least this */
    OUC_QC3B_INTERVAL_MS = 2000,     /* before an up step, since our last step */
    OUC_QC3B_STEP_ROUNDS = 2,        /* a step in round n allows the next one in round n + 2 */
    OUC_QC3B_STALE_MS = 10000,       /* a longer gap between calls starts a new session */
    OUC_QC3B_READINGS_MS = 3000,     /* qc3b-info shows VBUS / IBUS only this long */
    OUC_QC3B_GAIN_INIT_MA = 1100,    /* expected IBUS rise per step */
    OUC_QC3B_GAIN_MIN_MA = 900,
    OUC_QC3B_GAIN_MAX_MA = 1500,
    OUC_QC3B_SOC_UP_MAX = 85,        /* no up step at SOC >= 85 */
    OUC_QC3B_IBUS_DOWN_HYS_MA = 100, /* down above cap + 100; up while IBUS + gain <= cap */
    OUC_QC3B_POWER_UP_MARGIN_MW = 500, /* up while (VBUS + 200) x (IBUS + gain) <= pmax - 500 mW */
    OUC_QC3B_DOWN_REQ_MV = 199,      /* a down step requests target - 199 (header comment) */
    OUC_QC3B_VBAT_DOWN_MARGIN_MV = 30,
    OUC_QC3B_VBAT_UP_MARGIN_MV = 80,
    OUC_QC3B_VBUS_MATCH_MV = 300,    /* up only while |VBUS - cur_adp_volt| < 300 */
    OUC_QC3B_VBUS_OVER_MV = 200,     /* down while VBUS > vmax + 200, leased or not */
    OUC_QC3B_FOLLOW_MV = 100,        /* a step counts as followed when VBUS moved this much its way */
    OUC_QC3B_NO_FOLLOW_MAX = 2,      /* unfollowed full up steps in a row before up stops */
    OUC_QC3B_DOWN_FAILS_MAX = 2,     /* down steps in a row left above their target before release */
    OUC_QC3B_READ_FAILS_RETURN = 2,  /* failed reading rounds in a row before walking back */
    OUC_QC3B_COUNT_MAX = 1000,       /* saturation of the in-a-row counters */
    OUC_QC3B_ADP_MIN_MV = 5000,      /* set_volt floor (P:112-113) */
    OUC_QC3B_TEMP_CUR_MAX_MA = 20000,
    OUC_QC3B_EXIT_WAIT_MS = 12000,   /* unload waits this long for the walk back to base */
    OUC_QC3B_EXIT_POLL_MS = 100,
    OUC_QC3B_EXIT_IDLE_MS = 2000,    /* ... unless no round came for this long (monitor period 700 ms) */
    /* safe exit of a tainted plug (header comment) */
    OUC_QC3B_SAFE_SOC = 85,          /* SOC above this */
    OUC_QC3B_SAFE_VBAT_MV = 50,      /* VBAT >= fv - delta_fv - 50 */
    OUC_QC3B_SAFE_IBAT_MA = 200,     /* IBAT > IBAT cap + 200 ... */
    OUC_QC3B_SAFE_IBUS_MA = 100,     /* IBUS > DT qc3_max_ibus + 100 ... */
    OUC_QC3B_SAFE_POWER_MW = 23000,  /* VBUS x IBUS > 23 W ... */
    OUC_QC3B_SAFE_ROUNDS = 3,        /* ... for this many good rounds in a row */
    OUC_QC3B_SAFE_RET = -125,        /* regulation return value on exit (-ECANCELED) */
};

/* What made a tainted plug leave the charge pump. */
enum {
    OUC_QC3B_TRIG_NONE,
    OUC_QC3B_TRIG_SOC,
    OUC_QC3B_TRIG_VBAT,
    OUC_QC3B_TRIG_VBUS,
    OUC_QC3B_TRIG_IBAT,
    OUC_QC3B_TRIG_IBUS,
    OUC_QC3B_TRIG_POWER,
    OUC_QC3B_TRIG_LEASE,             /* the QC3 B lease ended: off, qc3b off, TTL expiry, unload */
    OUC_QC3B_TRIG_AGAIN,             /* stock regulates again in a plug that already exited */
};

#define OUC_QC3B_NS_PER_MS 1000000ULL

struct ouc_qc3b_lease {
    int active;
    struct ouc_qc3b_limits limits;   /* already range-checked and clamped */
};

/* One plug-in's assist state; only the hook writes it. */
struct ouc_qc3b_session {
    int base_mv;                     /* 0: not assisting in this session */
    int expect_mv;                   /* cur_adp_volt we left behind, 0: none */
    unsigned long info_addr;         /* the witnessed info the base was taken from */
    int gain_ma;
    int no_follow;                   /* full up steps in a row VBUS did not follow */
    int at_top;                      /* a short up step onto vmax was not followed: no more up */
    int down_fails;                  /* checked down steps in a row that left VBUS above their target */
    int released;                    /* no step of any kind until the session resets */
    int read_fails;                  /* reading rounds in a row that failed */
    int verify;                      /* the last step waits for its VBUS check */
    int step_from_mv;                /* cur_adp_volt before that step */
    int step_to_mv;
    int vbus_at_step_mv;             /* readings of the round that stepped */
    int ibus_at_step_ma;
    unsigned int round;              /* hook rounds, wraps */
    unsigned int step_round;         /* round of the last step */
    unsigned long long last_step_ns; /* 0: no step in this session */
    unsigned long long last_call_ns; /* 0: never called */
    unsigned long long readings_ns;  /* last successful readings */
    int read_last;                   /* the last round took readings */
    int vbus_mv;                     /* last readings, for qc3b-info */
    int ibus_ma;
    int reason;                      /* OUC_QC3B_R_* of the last round */
};

struct ouc_qc3b_observed {
    unsigned long long now_ns;
    unsigned long info_addr;
    int layout_ok;                   /* DT signature matched */
    int qc3b;                        /* is_platform_qc and adp_type == HVDCP3_B */
    int witness_ok;                  /* QC3 B process fields agree with the layout */
    int charging;                    /* charge_flag, stop_charging and stock return say regulating */
    int regulating;                  /* charging and witness_ok */
    int before_mv;                   /* cur_adp_volt on entry */
    int cur_mv;                      /* cur_adp_volt after the stock call */
    /*
     * The stock boost check's full-charge voltage: the regulation round sets
     * qc_normal_charge_fv_max_mv = temp_max_fv[FG_IC_MASTER] first and uses
     * it with smartchg_data.delta_fv (Q:2487-2491, Q:2558-2578).
     */
    int fv_mv;
    int delta_fv_mv;
    int temp_max_cur_ma;             /* temperature zone IBAT cap (Q:1289) */
    int total_err;                   /* proc_data.total_err (trust it only with witness_ok) */
};

struct ouc_qc3b_readings {
    int vbus_mv;                     /* platform_class_cp_get_bus_voltage */
    int ibus_ma;                     /* platform_class_cp_get_bus_current */
    int vbat_mv;                     /* strategy_class_fg_ops_get_voltage */
    int ibat_ma;                     /* -strategy_class_fg_ops_get_current / 1000 */
    int ibat_vote_ma;                /* div2_single effective result, 0: no vote */
    int soc_pct;                     /* strategy_class_fg_ops_get_soc, -1: unknown (ouc_qc3b_soc()) */
};

/*
 * One plug-in's safe exit state (header comment). Not part of the session:
 * ouc_qc3b_reset() never touches it; ouc_qc3b_unplug() and
 * ouc_qc3b_plug_observe() clear it.
 */
struct ouc_qc3b_plug {
    int tainted;                     /* one of our up requests went out in this plug */
    int exited;                      /* the exit fired; a later round here fires again */
    int err_set;                     /* ... and left total_err above 10 */
    int trigger;                     /* OUC_QC3B_TRIG_* of the last exit */
    int exits;                       /* exits fired in this plug */
    int ibat_over;                   /* good rounds in a row over the IBAT exit limit */
    int ibus_over;
    int power_over;
};

struct ouc_qc3b_plan {
    int reason;
    int target_mv;                   /* 0: no step this round; else the record the step writes */
    int request_mv;                  /* set_volt value for target_mv, ouc_qc3b_request() */
    int record_mv;                   /* 0: keep cur_adp_volt; else roll it back to this (no step) */
    int need_readings;
    int readings_good;               /* readings succeeded and are sane */
    int skip;                        /* count into skips */
};

static inline int ouc_qc3b_min(int a, int b)
{
    return a < b ? a : b;
}

static inline int ouc_qc3b_max(int a, int b)
{
    return a > b ? a : b;
}

static inline int ouc_qc3b_abs(int a)
{
    return a < 0 ? -a : a;
}

static inline void ouc_qc3b_reset(struct ouc_qc3b_session *s)
{
    s->base_mv = 0;
    s->expect_mv = 0;
    s->info_addr = 0;
    s->gain_ma = OUC_QC3B_GAIN_INIT_MA;
    s->no_follow = 0;
    s->at_top = 0;
    s->down_fails = 0;
    s->released = 0;
    s->read_fails = 0;
    s->verify = 0;
    s->step_from_mv = 0;
    s->step_to_mv = 0;
    s->vbus_at_step_mv = 0;
    s->ibus_at_step_ma = 0;
    s->step_round = 0;
    s->last_step_ns = 0;
}

static inline void ouc_qc3b_init(struct ouc_qc3b_session *s)
{
    ouc_qc3b_reset(s);
    s->round = 0;
    s->last_call_ns = 0;
    s->readings_ns = 0;
    s->read_last = 0;
    s->vbus_mv = 0;
    s->ibus_ma = 0;
    s->reason = OUC_QC3B_R_NONE;
}

/* `then` == 0 means never: always elapsed. */
static inline int ouc_qc3b_elapsed(unsigned long long now, unsigned long long then, unsigned int ms)
{
    return then == 0 || now - then >= (unsigned long long)ms * OUC_QC3B_NS_PER_MS;
}

/* Seen within the last OUC_QC3B_STALE_MS. */
static inline int ouc_qc3b_fresh(const struct ouc_qc3b_session *s, unsigned long long now)
{
    return s->last_call_ns != 0 && now >= s->last_call_ns &&
           now - s->last_call_ns <= (unsigned long long)OUC_QC3B_STALE_MS * OUC_QC3B_NS_PER_MS;
}

/* At least one round without a step since the last step. */
static inline int ouc_qc3b_gap_ok(const struct ouc_qc3b_session *s)
{
    return s->last_step_ns == 0 || s->round - s->step_round >= OUC_QC3B_STEP_ROUNDS;
}

static inline int ouc_qc3b_cur_ok(const struct ouc_qc3b_observed *o)
{
    return o->cur_mv >= OUC_QC3B_ADP_MIN_MV && o->cur_mv <= OUC_QC3B_VMAX_MAX;
}

/*
 * set_volt value for a step from cur_mv to target_mv (header comment, ADSP
 * model): an up step requests its target, a down step 199 mV under it, never
 * below 5000.
 */
static inline int ouc_qc3b_request(int cur_mv, int target_mv)
{
    if (target_mv > cur_mv)
        return target_mv;
    return ouc_qc3b_max(target_mv - OUC_QC3B_DOWN_REQ_MV, OUC_QC3B_ADP_MIN_MV);
}

static inline void ouc_qc3b_step(struct ouc_qc3b_plan *p, int cur_mv, int target_mv)
{
    p->target_mv = target_mv;
    p->request_mv = ouc_qc3b_request(cur_mv, target_mv);
}

static inline void ouc_qc3b_observe(const struct ouc_mca_view *v, int before_mv, int stock_ret,
                                    unsigned long long now_ns, struct ouc_qc3b_observed *o)
{
    o->now_ns = now_ns;
    o->info_addr = v->info_addr;
    o->before_mv = before_mv;
    o->cur_mv = v->cur_adp_volt;
    o->layout_ok = ouc_mca_dt_ok(v);
    o->qc3b = o->layout_ok && ouc_mca_is_qc3b(v);
    o->witness_ok = o->qc3b && ouc_mca_witness_ok(v);
    o->charging = o->qc3b && ouc_mca_regulating(v, stock_ret);
    o->regulating = o->witness_ok && o->charging;
    o->fv_mv = v->fv_mv;
    o->delta_fv_mv = v->delta_fv_mv;
    o->temp_max_cur_ma = v->temp_max_cur;
    o->total_err = v->total_err;
}

/* The hook argument was not a usable pointer: nothing observed. */
static inline void ouc_qc3b_unseen(unsigned long long now_ns, struct ouc_qc3b_observed *o)
{
    o->now_ns = now_ns;
    o->info_addr = 0;
    o->layout_ok = o->qc3b = o->witness_ok = o->charging = o->regulating = 0;
    o->before_mv = o->cur_mv = o->fv_mv = o->delta_fv_mv = o->temp_max_cur_ma = o->total_err = 0;
}

/* strategy_class_fg_ops_get_soc() result as a percentage, -1 when it is not one (-1 is its error). */
static inline int ouc_qc3b_soc(int raw)
{
    return raw >= 0 && raw <= 100 ? raw : -1;
}

static inline void ouc_qc3b_gate(struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                 const struct ouc_qc3b_lease *l, struct ouc_qc3b_plan *p)
{
    p->reason = OUC_QC3B_R_NONE;
    p->target_mv = 0;
    p->request_mv = 0;
    p->record_mv = 0;
    p->need_readings = 0;
    p->readings_good = 0;
    p->skip = 0;

    /* The monitor runs every ~700 ms; a long gap means it stopped and restarted. */
    if (s->last_call_ns && !ouc_qc3b_fresh(s, o->now_ns))
        ouc_qc3b_reset(s);
    s->last_call_ns = o->now_ns ? o->now_ns : 1;
    ++s->round;

    if (!o->layout_ok) {
        p->reason = OUC_QC3B_R_SIGNATURE;
        p->skip = 1;
        return;
    }
    if (!o->qc3b) {
        ouc_qc3b_reset(s);
        p->reason = OUC_QC3B_R_NOT_QC3B;
        return;
    }
    /* Something else (stop, open path, retry) moved the voltage since our last call: it owns it now. */
    if (s->expect_mv && o->before_mv != s->expect_mv)
        ouc_qc3b_reset(s);
    s->expect_mv = o->cur_mv;
    if (o->cur_mv != o->before_mv) {
        s->verify = 0; /* the record is stock's now, not our step's */
        p->reason = OUC_QC3B_R_STOCK_STEPPED;
        return;
    }
    if (!o->witness_ok) {
        p->reason = OUC_QC3B_R_SIGNATURE;
        p->skip = 1;
        /*
         * DT signature and QC3 B type still hold on the info whose witnesses
         * passed when the base was taken: undo our raise, nothing more.
         */
        if (!s->released && s->base_mv && o->cur_mv > s->base_mv && o->info_addr == s->info_addr &&
            o->charging && ouc_qc3b_cur_ok(o) && ouc_qc3b_gap_ok(s)) {
            p->reason = OUC_QC3B_R_RETURN;
            ouc_qc3b_step(p, o->cur_mv, ouc_qc3b_max(o->cur_mv - OUC_QC3B_STEP_MV, s->base_mv));
        }
        return;
    }
    if (!o->regulating || !ouc_qc3b_cur_ok(o)) {
        p->reason = OUC_QC3B_R_NOT_REGULATING;
        return;
    }
    if (s->released) {
        p->reason = OUC_QC3B_R_RELEASED; /* no step, no readings until the session resets */
        return;
    }
    if (!l->active) {
        if (!s->base_mv || o->cur_mv <= s->base_mv) {
            p->reason = OUC_QC3B_R_NO_LEASE;
            return;
        }
    } else if (!s->base_mv) {
        s->base_mv = o->cur_mv;
        s->info_addr = o->info_addr;
    }
    p->need_readings = 1;
    p->reason = OUC_QC3B_R_READ_FAILED; /* until ouc_qc3b_decide() runs */
}

/* The getters' values (SOC may be unknown). */
static inline int ouc_qc3b_meter_sane(const struct ouc_qc3b_readings *r)
{
    return r->vbus_mv >= 3000 && r->vbus_mv <= 12000 && r->ibus_ma >= 0 && r->ibus_ma <= 6000 &&
           r->vbat_mv >= 2500 && r->vbat_mv <= 5000 && r->ibat_ma >= -20000 && r->ibat_ma <= 20000 &&
           r->ibat_vote_ma >= 0;
}

/* The driver values the battery limits come from. */
static inline int ouc_qc3b_view_sane(const struct ouc_qc3b_observed *o)
{
    return o->fv_mv >= 3800 && o->fv_mv <= 4800 && o->delta_fv_mv >= 0 && o->delta_fv_mv <= 500 &&
           o->temp_max_cur_ma > 0 && o->temp_max_cur_ma <= OUC_QC3B_TEMP_CUR_MAX_MA;
}

static inline int ouc_qc3b_readings_sane(const struct ouc_qc3b_observed *o, const struct ouc_qc3b_readings *r)
{
    return ouc_qc3b_meter_sane(r) && ouc_qc3b_view_sane(o);
}

/*
 * Battery current ceiling: the DT QC3 limit, lowered by the div2_single vote
 * (thermal, oucd; 0 = no vote) and by the temperature zone limit.
 */
static inline int ouc_qc3b_ibat_cap(int vote_ma, int temp_max_cur_ma)
{
    int cap = ouc_mca_dt_signature[OUC_MCA_DT_QC3_IBAT];

    if (vote_ma > 0 && vote_ma < cap)
        cap = vote_ma;
    if (temp_max_cur_ma > 0 && temp_max_cur_ma < cap)
        cap = temp_max_cur_ma;
    return cap;
}

/* VBUS ceiling: the lease, never above 9500 or the DT QC3 limit; 9500 without a lease. */
static inline int ouc_qc3b_vmax(const struct ouc_qc3b_lease *l)
{
    int vmax = ouc_qc3b_min(OUC_QC3B_VMAX_MAX, ouc_mca_dt_signature[OUC_MCA_DT_QC3_VBUS]);

    return l->active ? ouc_qc3b_min(vmax, (int)l->limits.vmax_mv) : vmax;
}

static inline int ouc_qc3b_ibus_cap(const struct ouc_qc3b_lease *l)
{
    return ouc_qc3b_min(ouc_qc3b_min((int)l->limits.ibus_ma, OUC_QC3B_IBUS_MAX),
                        ouc_mca_dt_signature[OUC_MCA_DT_QC3_IBUS]);
}

static inline long long ouc_qc3b_pmax_uw(const struct ouc_qc3b_lease *l)
{
    return (long long)ouc_qc3b_min((int)l->limits.pmax_mw, OUC_QC3B_PMAX_MAX) * 1000;
}

/*
 * The 200 mV grid value nearest `vbus_mv` on the grid through `from_mv` (the
 * record a step started from), never above from_mv nor below the base; a tie
 * goes down.
 */
static inline int ouc_qc3b_grid(int vbus_mv, int from_mv, int base_mv)
{
    int below = from_mv - vbus_mv;
    int record = from_mv;

    if (below > 0)
        record -= (below + OUC_QC3B_STEP_MV / 2) / OUC_QC3B_STEP_MV * OUC_QC3B_STEP_MV;
    return ouc_qc3b_max(record, ouc_qc3b_max(base_mv, OUC_QC3B_ADP_MIN_MV));
}

/*
 * Checks the last step against good readings; returns the record cur_adp_volt
 * should hold (header comment: no_follow, at top, release). An unfollowed
 * full up step counts into no_follow, an unfollowed short one marks the
 * session at top; a down step rolled back above its target counts towards
 * the release, any other checked down step clears that count.
 */
static inline int ouc_qc3b_verify(struct ouc_qc3b_session *s, int cur_mv, const struct ouc_qc3b_readings *r)
{
    int up = s->step_to_mv > s->step_from_mv;
    int moved = up ? r->vbus_mv - s->vbus_at_step_mv : s->vbus_at_step_mv - r->vbus_mv;
    int record;

    s->verify = 0;
    if (moved >= OUC_QC3B_FOLLOW_MV) {
        if (up) {
            s->no_follow = 0;
            s->gain_ma = ouc_qc3b_max(OUC_QC3B_GAIN_MIN_MA,
                                      ouc_qc3b_min(r->ibus_ma - s->ibus_at_step_ma, OUC_QC3B_GAIN_MAX_MA));
        } else {
            s->down_fails = 0;
        }
        return cur_mv;
    }
    /* An adapter that ignores the requests would only grow cur_adp_volt bookkeeping. */
    record = ouc_qc3b_grid(r->vbus_mv, s->step_from_mv, s->base_mv);
    if (up) {
        if (s->step_to_mv - s->step_from_mv < OUC_QC3B_STEP_MV)
            s->at_top = 1; /* T did not move: the same short request never pulses */
        else if (s->no_follow < OUC_QC3B_COUNT_MAX)
            ++s->no_follow;
    } else if (record <= cur_mv) {
        s->down_fails = 0; /* VBUS shows the target or less: the step did its job */
    } else {
        if (s->down_fails < OUC_QC3B_COUNT_MAX)
            ++s->down_fails;
        if (s->down_fails >= OUC_QC3B_DOWN_FAILS_MAX)
            s->released = 1;
    }
    return record;
}

/* Up target: one step, shortened to land exactly on vmax; 0 with less than 100 mV of room. */
static inline int ouc_qc3b_up_target(int cur_mv, int vmax_mv)
{
    int target = ouc_qc3b_min(cur_mv + OUC_QC3B_STEP_MV, vmax_mv);

    return target >= cur_mv + OUC_QC3B_STEP_MIN_MV ? target : 0;
}

/*
 * Up-step room, leased and nothing over a limit: 0 when every limit has room
 * for the up step, else the first one that has none (OUC_QC3B_R_HOLD_*); at
 * top holds as vmax before anything else, SOC >= 85 right after vmax.
 * The order only picks the reason; any failing term holds. Power is predicted
 * from the measured VBUS one pulse higher: on device an up step at IBUS 1512
 * predicted 8632 x 2312 = 19.96 W from the target, and gave 8681 x 2381 =
 * 20.7 W.
 */
static inline int ouc_qc3b_hold(const struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                const struct ouc_qc3b_lease *l, const struct ouc_qc3b_readings *r, int cur_mv,
                                int vmax_mv)
{
    int gain = s->gain_ma;
    int next = ouc_qc3b_up_target(cur_mv, vmax_mv);

    if (s->at_top || !next)
        return OUC_QC3B_R_HOLD_VMAX;
    if (r->soc_pct >= OUC_QC3B_SOC_UP_MAX) /* -1: unknown, no hold */
        return OUC_QC3B_R_HOLD_SOC;
    if (r->ibus_ma + gain > ouc_qc3b_ibus_cap(l))
        return OUC_QC3B_R_HOLD_IBUS;
    if ((long long)(r->vbus_mv + OUC_QC3B_STEP_MV) * (r->ibus_ma + gain) >
        ouc_qc3b_pmax_uw(l) - (long long)OUC_QC3B_POWER_UP_MARGIN_MW * 1000)
        return OUC_QC3B_R_HOLD_POWER;
    if (r->ibat_ma + 2 * gain >= ouc_qc3b_ibat_cap(r->ibat_vote_ma, o->temp_max_cur_ma))
        return OUC_QC3B_R_HOLD_IBAT;
    if (r->vbat_mv >= o->fv_mv - o->delta_fv_mv - OUC_QC3B_VBAT_UP_MARGIN_MV)
        return OUC_QC3B_R_HOLD_VBAT;
    if (s->no_follow >= OUC_QC3B_NO_FOLLOW_MAX)
        return OUC_QC3B_R_HOLD_NO_FOLLOW;
    return 0;
}

static inline void ouc_qc3b_decide(struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                   const struct ouc_qc3b_lease *l, const struct ouc_qc3b_readings *r,
                                   int readings_ok, struct ouc_qc3b_plan *p)
{
    int vmax = ouc_qc3b_vmax(l);
    int cur = o->cur_mv;
    int good, raised, down = OUC_QC3B_R_NONE, hold = OUC_QC3B_R_NONE;

    p->target_mv = 0;
    p->request_mv = 0;
    p->record_mv = 0;
    p->readings_good = 0;
    if (!p->need_readings)
        return;
    p->need_readings = 0;

    good = readings_ok && ouc_qc3b_readings_sane(o, r);
    p->readings_good = good;
    if (good)
        s->read_fails = 0;
    else if (s->read_fails < OUC_QC3B_COUNT_MAX)
        ++s->read_fails;

    if (good && s->verify) {
        int record = ouc_qc3b_verify(s, cur, r);

        if (record != cur) {
            p->record_mv = record; /* no step on top of a corrected record */
            p->reason = s->released ? OUC_QC3B_R_RELEASED : OUC_QC3B_R_VBUS_MISMATCH;
            return;
        }
    }

    /* The down cause, and the hold it reports when not raised (nothing to step down). */
    raised = s->base_mv && cur > s->base_mv;
    if (cur > vmax) { /* lowered lease vmax, or a stock record above it; needs no readings */
        down = s->base_mv > vmax ? OUC_QC3B_R_RETURN : OUC_QC3B_R_DOWN_BUS;
        hold = OUC_QC3B_R_HOLD_VMAX;
    } else if (good && r->vbus_mv > vmax + OUC_QC3B_VBUS_OVER_MV) {
        down = OUC_QC3B_R_DOWN_BUS;
        hold = OUC_QC3B_R_HOLD_VMAX;
    } else if (good && l->active && r->ibus_ma > ouc_qc3b_ibus_cap(l) + OUC_QC3B_IBUS_DOWN_HYS_MA) {
        down = OUC_QC3B_R_DOWN_BUS;
        hold = OUC_QC3B_R_HOLD_IBUS;
    } else if (good && l->active && (long long)r->vbus_mv * r->ibus_ma > ouc_qc3b_pmax_uw(l)) {
        down = OUC_QC3B_R_DOWN_BUS;
        hold = OUC_QC3B_R_HOLD_POWER;
    } else if (good && l->active && r->ibat_ma > ouc_qc3b_ibat_cap(r->ibat_vote_ma, o->temp_max_cur_ma)) {
        down = OUC_QC3B_R_DOWN_BATT;
        hold = OUC_QC3B_R_HOLD_IBAT;
    } else if (good && l->active && r->vbat_mv >= o->fv_mv - o->delta_fv_mv - OUC_QC3B_VBAT_DOWN_MARGIN_MV) {
        down = OUC_QC3B_R_DOWN_BATT;
        hold = OUC_QC3B_R_HOLD_VBAT;
    } else if (!l->active || (!good && raised && s->read_fails >= OUC_QC3B_READ_FAILS_RETURN)) {
        down = hold = OUC_QC3B_R_RETURN; /* only reached when raised: the gate stops an unleased base */
    }
    if (down) {
        if (!raised) {
            p->reason = hold;
            return;
        }
        p->reason = down;
        if (ouc_qc3b_gap_ok(s))
            ouc_qc3b_step(p, cur, ouc_qc3b_max(cur - OUC_QC3B_STEP_MV, s->base_mv));
        else
            p->reason = OUC_QC3B_R_INTERVAL;
        return;
    }
    if (!good) {
        p->reason = OUC_QC3B_R_READ_FAILED;
        return;
    }

    /* Leased, nothing over a limit: one step up if every limit has room for its effect. */
    if (s->gain_ma < OUC_QC3B_GAIN_MIN_MA || s->gain_ma > OUC_QC3B_GAIN_MAX_MA)
        s->gain_ma = OUC_QC3B_GAIN_INIT_MA;
    hold = ouc_qc3b_hold(s, o, l, r, cur, vmax);
    if (hold) {
        p->reason = hold;
        return;
    }
    if (ouc_qc3b_abs(r->vbus_mv - cur) >= OUC_QC3B_VBUS_MATCH_MV) {
        p->reason = OUC_QC3B_R_VBUS_MISMATCH;
        return;
    }
    if (!ouc_qc3b_gap_ok(s) || !ouc_qc3b_elapsed(o->now_ns, s->last_step_ns, OUC_QC3B_INTERVAL_MS)) {
        p->reason = OUC_QC3B_R_INTERVAL;
        return;
    }
    p->reason = OUC_QC3B_R_UP;
    ouc_qc3b_step(p, cur, ouc_qc3b_up_target(cur, vmax)); /* nonzero: ouc_qc3b_hold() passed */
}

/* Last check before writing a rolled-back record: 5000..9500, at most one step above cur. */
static inline int ouc_qc3b_record_safe(int cur_mv, int record_mv)
{
    return record_mv >= OUC_QC3B_ADP_MIN_MV && record_mv <= OUC_QC3B_VMAX_MAX &&
           record_mv <= cur_mv + OUC_QC3B_STEP_MV;
}

/* Last check before set_volt: one step from cur, 5000..9500, up steps never above vmax. */
static inline int ouc_qc3b_target_safe(int cur_mv, int target_mv, unsigned int vmax_mv)
{
    int delta = target_mv - cur_mv;
    int cap = vmax_mv < OUC_QC3B_VMAX_MAX ? (int)vmax_mv : OUC_QC3B_VMAX_MAX;

    if (target_mv < OUC_QC3B_ADP_MIN_MV || target_mv > OUC_QC3B_VMAX_MAX)
        return 0;
    if (delta == 0 || delta > OUC_QC3B_STEP_MV || delta < -OUC_QC3B_STEP_MV)
        return 0;
    return delta < 0 || target_mv <= cap;
}

/*
 * Last check before set_volt, on top of ouc_qc3b_target_safe(): an up step
 * requests exactly its target, a down step a value in
 * [max(5000, target - 199), target].
 */
static inline int ouc_qc3b_request_safe(int cur_mv, int target_mv, int request_mv, unsigned int vmax_mv)
{
    if (!ouc_qc3b_target_safe(cur_mv, target_mv, vmax_mv))
        return 0;
    if (target_mv > cur_mv)
        return request_mv == target_mv;
    return request_mv >= ouc_qc3b_max(OUC_QC3B_ADP_MIN_MV, target_mv - OUC_QC3B_DOWN_REQ_MV) &&
           request_mv <= target_mv;
}

/*
 * `p->record_mv` and `stepped` say what the kernel actually wrote: it clears
 * record_mv when it could not write it.
 */
static inline void ouc_qc3b_finish(struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                   struct ouc_qc3b_plan *p, int stepped, const struct ouc_qc3b_readings *r,
                                   int readings_ok)
{
    unsigned long long now = o->now_ns ? o->now_ns : 1;

    s->read_last = readings_ok;
    if (readings_ok) {
        s->vbus_mv = r->vbus_mv;
        s->ibus_ma = r->ibus_ma;
        s->readings_ns = now;
    }
    if (p->record_mv)
        s->expect_mv = p->record_mv;
    if (p->target_mv) {
        s->last_step_ns = now;
        s->step_round = s->round;
        s->verify = 0;
        if (stepped) {
            s->expect_mv = p->target_mv;
            /* Only a step with a measured VBUS before it can be checked. */
            if (p->readings_good) {
                s->verify = 1;
                s->step_from_mv = o->cur_mv;
                s->step_to_mv = p->target_mv;
                s->vbus_at_step_mv = r->vbus_mv;
                s->ibus_at_step_ma = r->ibus_ma;
            }
        } else {
            p->reason = OUC_QC3B_R_READ_FAILED;
        }
    }
    s->reason = p->reason;
}

static inline void ouc_qc3b_plug_init(struct ouc_qc3b_plug *g)
{
    g->tainted = 0;
    g->exited = 0;
    g->err_set = 0;
    g->trigger = OUC_QC3B_TRIG_NONE;
    g->exits = 0;
    g->ibat_over = 0;
    g->ibus_over = 0;
    g->power_over = 0;
}

/*
 * Plug boundary, before the gate (header comment, taint): a round of another
 * type, or after an exit a witnessed total_err the exit cannot have left,
 * starts a new plug. Without the DT signature nothing here is trusted and the
 * plug is kept.
 */
static inline void ouc_qc3b_plug_observe(struct ouc_qc3b_plug *g, const struct ouc_qc3b_observed *o)
{
    if (!o->layout_ok)
        return;
    if (!o->qc3b ||
        (g->exited && o->witness_ok &&
         (o->total_err == 0 || (g->err_set && o->total_err <= OUC_MCA_QC_MAX_ERR_COUNT))))
        ouc_qc3b_plug_init(g);
}

/* A tainted plug reads in every QC3 B round, whatever the session does, for the exit triggers. */
static inline int ouc_qc3b_plug_wants_readings(const struct ouc_qc3b_plug *g, const struct ouc_qc3b_observed *o)
{
    return g->tainted && o->qc3b;
}

static inline int ouc_qc3b_count(int count, int over)
{
    return over ? ouc_qc3b_min(count + 1, OUC_QC3B_COUNT_MAX) : 0;
}

/*
 * Safe exit triggers (header comment), after ouc_qc3b_decide(): the
 * OUC_QC3B_TRIG_* that makes this round exit, OUC_QC3B_TRIG_NONE to go on.
 * Updates the in-a-row counts. Untainted plugs never exit.
 */
static inline int ouc_qc3b_safe_check(struct ouc_qc3b_plug *g, const struct ouc_qc3b_observed *o,
                                      const struct ouc_qc3b_lease *l, const struct ouc_qc3b_readings *r,
                                      int readings_ok)
{
    int view;

    if (!g->tainted || !o->qc3b)
        return OUC_QC3B_TRIG_NONE;
    if (g->exited)
        return OUC_QC3B_TRIG_AGAIN;
    if (!l->active)
        return OUC_QC3B_TRIG_LEASE; /* off, qc3b off, TTL expiry, unload: no return to base after a raise */
    if (!readings_ok || !ouc_qc3b_meter_sane(r))
        return OUC_QC3B_TRIG_NONE;
    view = ouc_qc3b_view_sane(o); /* the VBAT and IBAT limits need fv, delta_fv, temp_max_cur */
    if (view) {
        int cap = ouc_qc3b_ibat_cap(r->ibat_vote_ma, o->temp_max_cur_ma);

        g->ibat_over = ouc_qc3b_count(g->ibat_over, r->ibat_ma > cap + OUC_QC3B_SAFE_IBAT_MA);
    }
    g->ibus_over = ouc_qc3b_count(g->ibus_over,
                                  r->ibus_ma > ouc_mca_dt_signature[OUC_MCA_DT_QC3_IBUS] + OUC_QC3B_SAFE_IBUS_MA);
    g->power_over = ouc_qc3b_count(g->power_over,
                                   (long long)r->vbus_mv * r->ibus_ma > (long long)OUC_QC3B_SAFE_POWER_MW * 1000);
    if (r->soc_pct > OUC_QC3B_SAFE_SOC)
        return OUC_QC3B_TRIG_SOC;
    if (view && r->vbat_mv >= o->fv_mv - o->delta_fv_mv - OUC_QC3B_SAFE_VBAT_MV)
        return OUC_QC3B_TRIG_VBAT;
    if (r->vbus_mv > ouc_qc3b_vmax(l) + OUC_QC3B_VBUS_OVER_MV)
        return OUC_QC3B_TRIG_VBUS;
    if (g->ibat_over >= OUC_QC3B_SAFE_ROUNDS)
        return OUC_QC3B_TRIG_IBAT;
    if (g->ibus_over >= OUC_QC3B_SAFE_ROUNDS)
        return OUC_QC3B_TRIG_IBUS;
    if (g->power_over >= OUC_QC3B_SAFE_ROUNDS)
        return OUC_QC3B_TRIG_POWER;
    return OUC_QC3B_TRIG_NONE;
}

/* The exit round steps nothing and writes no record: stock's stop takes the adapter from here. */
static inline void ouc_qc3b_safe_plan(struct ouc_qc3b_plan *p)
{
    p->reason = OUC_QC3B_R_EXITED;
    p->target_mv = 0;
    p->request_mv = 0;
    p->record_mv = 0;
}

/* Records an exit; `err_set`: total_err is above 10 now (written, or already). */
static inline void ouc_qc3b_safe_fire(struct ouc_qc3b_plug *g, int trigger, int err_set)
{
    g->exited = 1;
    g->err_set = err_set;
    g->trigger = trigger;
    g->exits = ouc_qc3b_min(g->exits + 1, OUC_QC3B_COUNT_MAX);
    g->ibat_over = 0;
    g->ibus_over = 0;
    g->power_over = 0;
}

/* After the step: an up request of ours that went out taints the plug. */
static inline void ouc_qc3b_plug_finish(struct ouc_qc3b_plug *g, const struct ouc_qc3b_observed *o,
                                        const struct ouc_qc3b_plan *p, int stepped)
{
    if (stepped && p->target_mv > o->cur_mv)
        g->tainted = 1;
}

/* Stock strategy events (include/mca/common/mca_event.h:25-26) that mean a new plug. */
enum {
    OUC_QC3B_EVENT_USB_DISCONNECT = 0x00,
    OUC_QC3B_EVENT_USB_CONNECT = 0x01,
};

static inline int ouc_qc3b_plug_event(int event)
{
    return event == OUC_QC3B_EVENT_USB_DISCONNECT || event == OUC_QC3B_EVENT_USB_CONNECT;
}

/*
 * The unplug hook (kpm/ouc.c before_event), before stock handles `event`: a
 * USB disconnect or connect starts a new plug, plug state and session from
 * scratch (qc3b-info reads "no data"). Returns 1 when that cleared a tainted
 * plug, else 0; any other event changes nothing.
 */
static inline int ouc_qc3b_unplug(struct ouc_qc3b_session *s, struct ouc_qc3b_plug *g, int event)
{
    int was_tainted = g->tainted;

    if (!ouc_qc3b_plug_event(event))
        return 0;
    ouc_qc3b_plug_init(g);
    ouc_qc3b_init(s);
    return was_tainted;
}

static inline const char *ouc_qc3b_trigger_name(int trigger)
{
    switch (trigger) {
    case OUC_QC3B_TRIG_SOC:
        return "soc";
    case OUC_QC3B_TRIG_VBAT:
        return "vbat";
    case OUC_QC3B_TRIG_VBUS:
        return "vbus";
    case OUC_QC3B_TRIG_IBAT:
        return "ibat";
    case OUC_QC3B_TRIG_IBUS:
        return "ibus";
    case OUC_QC3B_TRIG_POWER:
        return "power";
    case OUC_QC3B_TRIG_LEASE:
        return "lease end";
    case OUC_QC3B_TRIG_AGAIN:
        return "again";
    default:
        return "none";
    }
}

/* VBUS raised above the session base (status bit OUC_ST_QC3B_ACTIVE). */
static inline int ouc_qc3b_active(const struct ouc_qc3b_session *s, unsigned long long now)
{
    return ouc_qc3b_fresh(s, now) && s->base_mv && s->expect_mv > s->base_mv;
}

/*
 * dmesg diagnostic line (kpm/ouc.c qc3b_log_round): printed from the hook
 * when the reason changes (at most once per 2 s), and
 * every 30 s while leased or above base; only while QC3 B is observed with the
 * witnesses passing.
 */
enum {
    OUC_QC3B_LOG_CHANGE_MS = 2000,
    OUC_QC3B_LOG_HEARTBEAT_MS = 30000,
};

struct ouc_qc3b_log {
    int reason;                      /* last printed, -1: none yet */
    unsigned long long last_ns;      /* 0: never printed */
};

struct ouc_qc3b_diag {
    int reason, cur_mv, base_mv, vmax_mv;
    int vbus_mv, ibus_ma, ibat_ma, vote_ma, temp_max_cur_ma, ibat_cap_ma;
    int vbat_mv, fv_mv, delta_fv_mv, gain_ma, no_follow, read_fails, soc_pct;
};

static inline void ouc_qc3b_log_init(struct ouc_qc3b_log *g)
{
    g->reason = -1;
    g->last_ns = 0;
}

/* Whether this round prints; records the print. `busy`: leased, above base or the plug tainted. */
static inline int ouc_qc3b_log_due(struct ouc_qc3b_log *g, const struct ouc_qc3b_observed *o, int reason,
                                   int busy)
{
    unsigned long long now = o->now_ns ? o->now_ns : 1;
    int due;

    if (!o->witness_ok)
        return 0;
    if (reason != g->reason)
        due = ouc_qc3b_elapsed(now, g->last_ns, OUC_QC3B_LOG_CHANGE_MS);
    else
        due = busy && ouc_qc3b_elapsed(now, g->last_ns, OUC_QC3B_LOG_HEARTBEAT_MS);
    if (due) {
        g->reason = reason;
        g->last_ns = now;
    }
    return due;
}

/* The values behind one round's decision; readings read 0 when none were taken. */
static inline void ouc_qc3b_diag_fill(const struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                      const struct ouc_qc3b_lease *l, const struct ouc_qc3b_readings *r,
                                      int reason, struct ouc_qc3b_diag *d)
{
    d->reason = reason;
    d->cur_mv = o->cur_mv;
    d->base_mv = s->base_mv;
    d->vmax_mv = ouc_qc3b_vmax(l);
    d->vbus_mv = r->vbus_mv;
    d->ibus_ma = r->ibus_ma;
    d->ibat_ma = r->ibat_ma;
    d->vote_ma = r->ibat_vote_ma;
    d->temp_max_cur_ma = o->temp_max_cur_ma;
    d->ibat_cap_ma = ouc_qc3b_ibat_cap(r->ibat_vote_ma, o->temp_max_cur_ma);
    d->vbat_mv = r->vbat_mv;
    d->fv_mv = o->fv_mv;
    d->delta_fv_mv = o->delta_fv_mv;
    d->gain_ma = s->gain_ma;
    d->no_follow = s->no_follow;
    d->read_fails = s->read_fails;
    d->soc_pct = r->soc_pct;
}

/*
 * Unload, after it ended the lease: worth waiting while the regulation rounds
 * (every 700 ms, MCA_QUICK_CHG_FAST_INTERVAL) still come and the next one
 * has something to do: a tainted plug that has not exited yet exits (lease
 * end); an untainted session raised above its base (stock's own record
 * move) and not released walks back.
 */
static inline int ouc_qc3b_drain_wait(const struct ouc_qc3b_session *s, const struct ouc_qc3b_plug *g,
                                      unsigned long long now)
{
    int coming = ouc_qc3b_fresh(s, now) &&
                 now - s->last_call_ns <= (unsigned long long)OUC_QC3B_EXIT_IDLE_MS * OUC_QC3B_NS_PER_MS;

    if (g->tainted)
        return coming && !g->exited;
    return coming && ouc_qc3b_active(s, now) && !s->released;
}

/*
 * qc3b-info word; a session not seen for OUC_QC3B_STALE_MS reads as "no data",
 * VBUS / IBUS read 0 unless the last round took readings within 3 s.
 */
static inline long ouc_qc3b_report(const struct ouc_qc3b_session *s, unsigned long long now)
{
    int recent;

    if (!ouc_qc3b_fresh(s, now))
        return ouc_qc3b_info(0, 0, 0, OUC_QC3B_R_NONE);
    recent = s->read_last && s->readings_ns && now >= s->readings_ns &&
             now - s->readings_ns <= (unsigned long long)OUC_QC3B_READINGS_MS * OUC_QC3B_NS_PER_MS;
    return ouc_qc3b_info(s->base_mv ? s->expect_mv - s->base_mv : 0, recent ? s->vbus_mv : 0,
                         recent ? s->ibus_ma : 0, s->reason);
}

#endif
