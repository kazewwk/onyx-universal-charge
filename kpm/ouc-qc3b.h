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
 * The session is copied out of and back into the KPM's locked state; nothing
 * here sleeps or locks.
 *
 * Rules:
 *  - Readings are taken in every round that may act: leased, or above the
 *    session base. Down decisions (IBUS, power, IBAT, VBAT, cur > vmax,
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
 *    e.g. 8820) still reaches vmax exactly. Up room: IBUS + gain <= IBUS cap,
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
 *      up shortened to vmax (R + d, d < 200) requests R + d: 0 or 1 pulse,
 *        never above vmax;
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
 *    the step], and the step counts as not followed (no_follow).
 *  - Release: a down step whose check rolls the record back above its target
 *    (VBUS did not move 100 mV down and still shows more than the target)
 *    counts; any other checked down step clears the count. The second in a
 *    row releases the session (reason 21, also in every later round): the
 *    record keeps what the check gave, and no step of any kind follows (up,
 *    down, walk back, witness return) until the session resets (stale gap,
 *    type change, someone else moving cur_adp_volt). Unload does not wait
 *    for a released session.
 *  - Without readings: cur > vmax still steps down, and two failed reading
 *    rounds in a row while above base walk back to base. When only the layout
 *    witnesses fail (DT signature and QC3 B type still hold, same info), a
 *    raise of ours still walks back to base.
 *  - Re-anchor, at most once per session: stock sets cur_adp_volt to
 *    2 VBAT + delta_volt when it opens the path (Q:1699) and its relative QC3
 *    pulses never update it, so the record can sit well above the real VBUS
 *    and hold every up step (reasons 13, 14). Leased and regulating, at the
 *    session base with no step of ours yet, no check pending and good
 *    readings: when VBUS <= cur - 300 in two consecutive rounds that give the
 *    same anchor ouc_qc3b_grid(VBUS, cur, 5000) (the 200 mV grid through cur,
 *    nearest VBUS, ties down, never above cur nor below 5000), cur_adp_volt,
 *    expect and the base become the anchor that round (reason 20, no step;
 *    the next up step waits as after a step). Down only: a VBUS above the
 *    record stays reason 13. A session reset (stale, type change, someone
 *    else moving cur_adp_volt) allows it again.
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
    OUC_QC3B_GAIN_INIT_MA = 800,     /* expected IBUS rise per step */
    OUC_QC3B_GAIN_MIN_MA = 300,
    OUC_QC3B_GAIN_MAX_MA = 1200,
    OUC_QC3B_IBUS_DOWN_HYS_MA = 100, /* down above cap + 100; up while IBUS + gain <= cap */
    OUC_QC3B_POWER_UP_MARGIN_MW = 500, /* up while (VBUS + 200) x (IBUS + gain) <= pmax - 500 mW */
    OUC_QC3B_DOWN_REQ_MV = 199,      /* a down step requests target - 199 (header comment) */
    OUC_QC3B_VBAT_DOWN_MARGIN_MV = 30,
    OUC_QC3B_VBAT_UP_MARGIN_MV = 80,
    OUC_QC3B_VBUS_MATCH_MV = 300,    /* up only while |VBUS - cur_adp_volt| < 300 */
    OUC_QC3B_VBUS_OVER_MV = 200,     /* down while VBUS > vmax + 200, leased or not */
    OUC_QC3B_FOLLOW_MV = 100,        /* a step counts as followed when VBUS moved this much its way */
    OUC_QC3B_NO_FOLLOW_MAX = 2,      /* unfollowed steps in a row before up stops */
    OUC_QC3B_DOWN_FAILS_MAX = 2,     /* down steps in a row left above their target before release */
    OUC_QC3B_READ_FAILS_RETURN = 2,  /* failed reading rounds in a row before walking back */
    OUC_QC3B_COUNT_MAX = 1000,       /* saturation of the in-a-row counters */
    OUC_QC3B_ADP_MIN_MV = 5000,      /* set_volt floor (P:112-113) */
    OUC_QC3B_TEMP_CUR_MAX_MA = 20000,
    OUC_QC3B_EXIT_WAIT_MS = 12000,   /* unload waits this long for the walk back to base */
    OUC_QC3B_EXIT_POLL_MS = 100,
    OUC_QC3B_EXIT_IDLE_MS = 2000,    /* ... unless no round came for this long (monitor period 700 ms) */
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
    int no_follow;                   /* steps in a row VBUS did not follow */
    int down_fails;                  /* checked down steps in a row that left VBUS above their target */
    int released;                    /* no step of any kind until the session resets */
    int read_fails;                  /* reading rounds in a row that failed */
    int verify;                      /* the last step waits for its VBUS check */
    int step_from_mv;                /* cur_adp_volt before that step */
    int step_to_mv;
    int vbus_at_step_mv;             /* readings of the round that stepped */
    int ibus_at_step_ma;
    int anchor_mv;                   /* re-anchor candidate of round anchor_round, 0: none */
    int anchored;                    /* re-anchored in this session */
    unsigned int round;              /* hook rounds, wraps */
    unsigned int step_round;         /* round of the last step */
    unsigned int anchor_round;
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
};

struct ouc_qc3b_readings {
    int vbus_mv;                     /* platform_class_cp_get_bus_voltage */
    int ibus_ma;                     /* platform_class_cp_get_bus_current */
    int vbat_mv;                     /* strategy_class_fg_ops_get_voltage */
    int ibat_ma;                     /* -strategy_class_fg_ops_get_current / 1000 */
    int ibat_vote_ma;                /* div2_single effective result, 0: no vote */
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
    s->down_fails = 0;
    s->released = 0;
    s->read_fails = 0;
    s->verify = 0;
    s->step_from_mv = 0;
    s->step_to_mv = 0;
    s->vbus_at_step_mv = 0;
    s->ibus_at_step_ma = 0;
    s->anchor_mv = 0;
    s->anchored = 0;
    s->step_round = 0;
    s->anchor_round = 0;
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
}

/* The hook argument was not a usable pointer: nothing observed. */
static inline void ouc_qc3b_unseen(unsigned long long now_ns, struct ouc_qc3b_observed *o)
{
    o->now_ns = now_ns;
    o->info_addr = 0;
    o->layout_ok = o->qc3b = o->witness_ok = o->charging = o->regulating = 0;
    o->before_mv = o->cur_mv = o->fv_mv = o->delta_fv_mv = o->temp_max_cur_ma = 0;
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
        s->anchor_mv = 0;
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

static inline int ouc_qc3b_readings_sane(const struct ouc_qc3b_observed *o, const struct ouc_qc3b_readings *r)
{
    return r->vbus_mv >= 3000 && r->vbus_mv <= 12000 && r->ibus_ma >= 0 && r->ibus_ma <= 6000 &&
           r->vbat_mv >= 2500 && r->vbat_mv <= 5000 && r->ibat_ma >= -20000 && r->ibat_ma <= 20000 &&
           r->ibat_vote_ma >= 0 && o->fv_mv >= 3800 && o->fv_mv <= 4800 && o->delta_fv_mv >= 0 &&
           o->delta_fv_mv <= 500 && o->temp_max_cur_ma > 0 && o->temp_max_cur_ma <= OUC_QC3B_TEMP_CUR_MAX_MA;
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
 * should hold. A down step rolled back above its target counts towards the
 * release (header comment); any other checked down step clears the count.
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
    if (s->no_follow < OUC_QC3B_COUNT_MAX)
        ++s->no_follow;
    record = ouc_qc3b_grid(r->vbus_mv, s->step_from_mv, s->base_mv);
    if (!up) {
        if (record <= cur_mv) {
            s->down_fails = 0; /* VBUS shows the target or less: the step did its job */
        } else {
            if (s->down_fails < OUC_QC3B_COUNT_MAX)
                ++s->down_fails;
            if (s->down_fails >= OUC_QC3B_DOWN_FAILS_MAX)
                s->released = 1;
        }
    }
    return record;
}

/*
 * Re-anchor (header comment): returns the anchor to record this round, else
 * 0. A qualifying round without a matching candidate from the round right
 * before becomes the candidate; any other round clears it. Runs after the
 * gate passed (QC3 B, witnesses, regulating, stock did not step this round).
 */
static inline int ouc_qc3b_reanchor(struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                    const struct ouc_qc3b_lease *l, const struct ouc_qc3b_readings *r, int good)
{
    int cur = o->cur_mv;
    int prev = s->anchor_mv;
    int anchor;

    s->anchor_mv = 0;
    if (!l->active || !good || s->read_fails || s->verify || s->anchored || s->last_step_ns ||
        !s->base_mv || cur != s->base_mv || r->vbus_mv > cur - OUC_QC3B_VBUS_MATCH_MV)
        return 0;
    anchor = ouc_qc3b_grid(r->vbus_mv, cur, OUC_QC3B_ADP_MIN_MV);
    if (prev && prev == anchor && s->anchor_round + 1 == s->round)
        return anchor;
    s->anchor_mv = anchor;
    s->anchor_round = s->round;
    return 0;
}

/* Up target: one step, shortened to land exactly on vmax; 0 with less than 100 mV of room. */
static inline int ouc_qc3b_up_target(int cur_mv, int vmax_mv)
{
    int target = ouc_qc3b_min(cur_mv + OUC_QC3B_STEP_MV, vmax_mv);

    return target >= cur_mv + OUC_QC3B_STEP_MIN_MV ? target : 0;
}

/*
 * Up-step room, leased and nothing over a limit: 0 when every limit has room
 * for the up step, else the first one that has none (OUC_QC3B_R_HOLD_*).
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

    if (!next)
        return OUC_QC3B_R_HOLD_VMAX;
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
    {
        int anchor = ouc_qc3b_reanchor(s, o, l, r, good);

        if (anchor) {
            p->record_mv = anchor; /* ouc_qc3b_finish() moves the base; no step this round */
            p->reason = OUC_QC3B_R_RE_ANCHORED;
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
    if (p->record_mv) {
        s->expect_mv = p->record_mv;
        if (p->reason == OUC_QC3B_R_RE_ANCHORED) {
            s->base_mv = p->record_mv;
            s->anchored = 1;
            s->last_step_ns = now; /* the next up step waits as after a step */
            s->step_round = s->round;
        }
    } else if (p->reason == OUC_QC3B_R_RE_ANCHORED) {
        p->reason = OUC_QC3B_R_READ_FAILED; /* the kernel could not write the record */
    }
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

/* VBUS raised above the session base (status bit OUC_ST_QC3B_ACTIVE). */
static inline int ouc_qc3b_active(const struct ouc_qc3b_session *s, unsigned long long now)
{
    return ouc_qc3b_fresh(s, now) && s->base_mv && s->expect_mv > s->base_mv;
}

/*
 * dmesg diagnostic line (kpm/ouc.c qc3b_log_round): printed from the hook
 * when the reason changes (at most once per 2 s; a re-anchor always), and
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
    int vbat_mv, fv_mv, delta_fv_mv, gain_ma, no_follow, read_fails;
};

static inline void ouc_qc3b_log_init(struct ouc_qc3b_log *g)
{
    g->reason = -1;
    g->last_ns = 0;
}

/* Whether this round prints; records the print. `busy`: leased or above base. */
static inline int ouc_qc3b_log_due(struct ouc_qc3b_log *g, const struct ouc_qc3b_observed *o, int reason,
                                   int busy)
{
    unsigned long long now = o->now_ns ? o->now_ns : 1;
    int due;

    if (!o->witness_ok)
        return 0;
    if (reason != g->reason) /* a re-anchor (once per session) always prints */
        due = reason == OUC_QC3B_R_RE_ANCHORED || ouc_qc3b_elapsed(now, g->last_ns, OUC_QC3B_LOG_CHANGE_MS);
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
}

/*
 * Unload: worth waiting for the hook to walk back, i.e. raised, not released
 * (it would not step) and the regulation rounds (every 700 ms,
 * MCA_QUICK_CHG_FAST_INTERVAL) still coming.
 */
static inline int ouc_qc3b_drain_wait(const struct ouc_qc3b_session *s, unsigned long long now)
{
    return ouc_qc3b_active(s, now) && !s->released &&
           now - s->last_call_ns <= (unsigned long long)OUC_QC3B_EXIT_IDLE_MS * OUC_QC3B_NS_PER_MS;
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
