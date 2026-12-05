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
 *   ouc_qc3b_target_safe() last check before protocol_class_qc_set_volt()
 *   ouc_qc3b_finish()   records the outcome in the session
 * The session is copied out of and back into the KPM's locked state; nothing
 * here sleeps or locks.
 */

#include "ouc-control.h"
#include "ouc-mca.h"

enum {
    OUC_QC3B_STEP_MV = 200,          /* one QC3 B step, MCA_QUICK_CHG_QC3B_DEFAULT_VSTEP */
    OUC_QC3B_INTERVAL_MS = 2000,     /* between two of our steps */
    OUC_QC3B_STALE_MS = 10000,       /* a longer gap between calls starts a new session */
    OUC_QC3B_GAIN_INIT_MA = 800,     /* expected IBUS rise per step */
    OUC_QC3B_GAIN_MIN_MA = 300,
    OUC_QC3B_GAIN_MAX_MA = 1200,
    OUC_QC3B_IBUS_DOWN_HYS_MA = 100,
    OUC_QC3B_VBAT_DOWN_MARGIN_MV = 30,
    OUC_QC3B_VBAT_UP_MARGIN_MV = 80,
    OUC_QC3B_FOLLOW_IBUS_MA = 100,   /* an up step counts as followed if IBUS rose this much */
    OUC_QC3B_FOLLOW_VBUS_MV = 50,    /* ... or VBUS did */
    OUC_QC3B_NO_FOLLOW_MAX = 2,      /* unfollowed up steps in a row before up stops */
    OUC_QC3B_ADP_MIN_MV = 5000,      /* set_volt floor (P:112-113) */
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
    int gain_ma;
    int gain_pending;                /* an up step waits for its IBUS rise */
    int ibus_at_step_ma;
    int vbus_at_step_mv;
    int no_follow;                   /* up steps in a row that moved neither IBUS nor VBUS */
    unsigned long long last_step_ns; /* 0: no step yet */
    unsigned long long last_call_ns; /* 0: never called */
    int vbus_mv;                     /* last reading, for qc3b-info */
    int ibus_ma;
    int reason;                      /* OUC_QC3B_R_* of the last round */
};

struct ouc_qc3b_observed {
    unsigned long long now_ns;
    int layout_ok;                   /* DT signature matched */
    int qc3b;                        /* is_platform_qc and adp_type == HVDCP3_B */
    int witness_ok;                  /* QC3 B process fields agree with the layout */
    int regulating;                  /* charge pump path open, stock regulating */
    int before_mv;                   /* cur_adp_volt on entry */
    int cur_mv;                      /* cur_adp_volt after the stock call */
    /*
     * The stock boost check's full-charge voltage: the regulation round sets
     * qc_normal_charge_fv_max_mv = temp_max_fv[FG_IC_MASTER] first and uses
     * it with smartchg_data.delta_fv (Q:2487-2491, Q:2558-2578).
     */
    int fv_mv;
    int delta_fv_mv;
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
    int target_mv;                   /* 0: no step this round */
    int need_readings;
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

static inline void ouc_qc3b_reset(struct ouc_qc3b_session *s)
{
    s->base_mv = 0;
    s->expect_mv = 0;
    s->gain_ma = OUC_QC3B_GAIN_INIT_MA;
    s->gain_pending = 0;
    s->ibus_at_step_ma = 0;
    s->vbus_at_step_mv = 0;
    s->no_follow = 0;
    s->last_step_ns = 0;
}

static inline void ouc_qc3b_init(struct ouc_qc3b_session *s)
{
    ouc_qc3b_reset(s);
    s->last_call_ns = 0;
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

static inline void ouc_qc3b_observe(const struct ouc_mca_view *v, int before_mv, int stock_ret,
                                    unsigned long long now_ns, struct ouc_qc3b_observed *o)
{
    o->now_ns = now_ns;
    o->before_mv = before_mv;
    o->cur_mv = v->cur_adp_volt;
    o->layout_ok = ouc_mca_dt_ok(v);
    o->qc3b = o->layout_ok && ouc_mca_is_qc3b(v);
    o->witness_ok = o->qc3b && ouc_mca_witness_ok(v);
    o->regulating = o->witness_ok && ouc_mca_regulating(v, stock_ret);
    o->fv_mv = v->fv_mv;
    o->delta_fv_mv = v->delta_fv_mv;
}

/* The hook argument was not a usable pointer: nothing observed. */
static inline void ouc_qc3b_unseen(unsigned long long now_ns, struct ouc_qc3b_observed *o)
{
    o->now_ns = now_ns;
    o->layout_ok = o->qc3b = o->witness_ok = o->regulating = 0;
    o->before_mv = o->cur_mv = o->fv_mv = o->delta_fv_mv = 0;
}

static inline void ouc_qc3b_gate(struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                 const struct ouc_qc3b_lease *l, struct ouc_qc3b_plan *p)
{
    p->reason = OUC_QC3B_R_NONE;
    p->target_mv = 0;
    p->need_readings = 0;
    p->skip = 0;

    /* The monitor runs every ~700 ms; a long gap means it stopped and restarted. */
    if (s->last_call_ns && !ouc_qc3b_fresh(s, o->now_ns))
        ouc_qc3b_reset(s);
    s->last_call_ns = o->now_ns ? o->now_ns : 1;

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
    if (!o->witness_ok) {
        p->reason = OUC_QC3B_R_SIGNATURE;
        p->skip = 1;
        return;
    }
    /* Something else (stop, open path, retry) moved the voltage since our last call: it owns it now. */
    if (s->expect_mv && o->before_mv != s->expect_mv)
        ouc_qc3b_reset(s);
    s->expect_mv = o->cur_mv;
    if (o->cur_mv != o->before_mv) {
        p->reason = OUC_QC3B_R_STOCK_STEPPED;
        return;
    }
    if (!o->regulating || o->cur_mv < OUC_QC3B_ADP_MIN_MV || o->cur_mv > OUC_QC3B_VMAX_MAX) {
        p->reason = OUC_QC3B_R_NOT_REGULATING;
        return;
    }
    if (!l->active) {
        if (!s->base_mv || o->cur_mv <= s->base_mv) {
            p->reason = OUC_QC3B_R_NO_LEASE;
            return;
        }
        if (!ouc_qc3b_elapsed(o->now_ns, s->last_step_ns, OUC_QC3B_INTERVAL_MS)) {
            p->reason = OUC_QC3B_R_INTERVAL;
            return;
        }
        p->reason = OUC_QC3B_R_RETURN;
        p->target_mv = ouc_qc3b_max(o->cur_mv - OUC_QC3B_STEP_MV, s->base_mv);
        return;
    }
    if (!s->base_mv)
        s->base_mv = o->cur_mv;
    if (!ouc_qc3b_elapsed(o->now_ns, s->last_step_ns, OUC_QC3B_INTERVAL_MS)) {
        p->reason = OUC_QC3B_R_INTERVAL;
        return;
    }
    p->need_readings = 1;
    p->reason = OUC_QC3B_R_READ_FAILED; /* until ouc_qc3b_decide() runs */
}

static inline int ouc_qc3b_readings_sane(const struct ouc_qc3b_observed *o, const struct ouc_qc3b_readings *r)
{
    return r->vbus_mv >= 3000 && r->vbus_mv <= 12000 && r->ibus_ma >= 0 && r->ibus_ma <= 6000 &&
           r->vbat_mv >= 2500 && r->vbat_mv <= 5000 && r->ibat_ma >= -20000 && r->ibat_ma <= 20000 &&
           r->ibat_vote_ma >= 0 && o->fv_mv >= 3800 && o->fv_mv <= 4800 && o->delta_fv_mv >= 0 &&
           o->delta_fv_mv <= 500;
}

/* Battery current ceiling: the div2_single vote (thermal, oucd) capped by the DT QC3 limit; 0 = no vote. */
static inline int ouc_qc3b_ibat_cap(int vote_ma)
{
    int dt_ma = ouc_mca_dt_signature[OUC_MCA_DT_QC3_IBAT];

    return vote_ma > 0 && vote_ma < dt_ma ? vote_ma : dt_ma;
}

static inline void ouc_qc3b_decide(struct ouc_qc3b_session *s, const struct ouc_qc3b_observed *o,
                                   const struct ouc_qc3b_lease *l, const struct ouc_qc3b_readings *r,
                                   int readings_ok, struct ouc_qc3b_plan *p)
{
    int vmax = ouc_qc3b_min(ouc_qc3b_min((int)l->limits.vmax_mv, OUC_QC3B_VMAX_MAX),
                            ouc_mca_dt_signature[OUC_MCA_DT_QC3_VBUS]);
    int ibus_cap = ouc_qc3b_min(ouc_qc3b_min((int)l->limits.ibus_ma, OUC_QC3B_IBUS_MAX),
                                ouc_mca_dt_signature[OUC_MCA_DT_QC3_IBUS]);
    long long pmax_uw = (long long)ouc_qc3b_min((int)l->limits.pmax_mw, OUC_QC3B_PMAX_MAX) * 1000;
    int cur = o->cur_mv;
    int ibat_cap, vbat_top, gain, next, bus_down, batt_down;

    p->target_mv = 0;
    if (!p->need_readings)
        return;
    p->need_readings = 0;
    if (!readings_ok || !ouc_qc3b_readings_sane(o, r)) {
        p->reason = OUC_QC3B_R_READ_FAILED;
        return;
    }

    if (s->gain_ma < OUC_QC3B_GAIN_MIN_MA || s->gain_ma > OUC_QC3B_GAIN_MAX_MA)
        s->gain_ma = OUC_QC3B_GAIN_INIT_MA;
    if (s->gain_pending) {
        int rise_ma = r->ibus_ma - s->ibus_at_step_ma;
        int rise_mv = r->vbus_mv - s->vbus_at_step_mv;

        s->gain_ma = ouc_qc3b_max(OUC_QC3B_GAIN_MIN_MA, ouc_qc3b_min(rise_ma, OUC_QC3B_GAIN_MAX_MA));
        /* An adapter that ignores the requests would only grow cur_adp_volt bookkeeping. */
        s->no_follow = rise_ma < OUC_QC3B_FOLLOW_IBUS_MA && rise_mv < OUC_QC3B_FOLLOW_VBUS_MV ? s->no_follow + 1 : 0;
        s->gain_pending = 0;
    }
    gain = s->gain_ma;
    ibat_cap = ouc_qc3b_ibat_cap(r->ibat_vote_ma);
    vbat_top = o->fv_mv - o->delta_fv_mv;

    bus_down = r->ibus_ma > ibus_cap + OUC_QC3B_IBUS_DOWN_HYS_MA ||
               (long long)r->vbus_mv * r->ibus_ma > pmax_uw || cur > vmax;
    batt_down = r->ibat_ma > ibat_cap || r->vbat_mv >= vbat_top - OUC_QC3B_VBAT_DOWN_MARGIN_MV;
    if (bus_down || batt_down) {
        p->reason = bus_down ? OUC_QC3B_R_DOWN_BUS : OUC_QC3B_R_DOWN_BATT;
        if (s->base_mv && cur > s->base_mv)
            p->target_mv = ouc_qc3b_max(cur - OUC_QC3B_STEP_MV, s->base_mv);
        return;
    }

    next = cur + OUC_QC3B_STEP_MV;
    if (s->no_follow < OUC_QC3B_NO_FOLLOW_MAX && r->ibus_ma + gain < ibus_cap && next <= vmax &&
        (long long)next * (r->ibus_ma + gain) <= pmax_uw && r->ibat_ma + 2 * gain < ibat_cap &&
        r->vbat_mv < vbat_top - OUC_QC3B_VBAT_UP_MARGIN_MV) {
        p->reason = OUC_QC3B_R_UP;
        p->target_mv = next;
        return;
    }
    p->reason = OUC_QC3B_R_HOLD;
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

static inline void ouc_qc3b_finish(struct ouc_qc3b_session *s, struct ouc_qc3b_plan *p, int stepped,
                                   unsigned long long now_ns, const struct ouc_qc3b_readings *r, int readings_ok)
{
    if (readings_ok) {
        s->vbus_mv = r->vbus_mv;
        s->ibus_ma = r->ibus_ma;
    }
    if (p->target_mv) {
        s->last_step_ns = now_ns ? now_ns : 1;
        s->gain_pending = 0;
        if (stepped) {
            s->expect_mv = p->target_mv;
            if (p->reason == OUC_QC3B_R_UP) {
                s->gain_pending = 1;
                s->ibus_at_step_ma = r->ibus_ma;
                s->vbus_at_step_mv = r->vbus_mv;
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

/* qc3b-info word; a session not seen for OUC_QC3B_STALE_MS reads as "no data". */
static inline long ouc_qc3b_report(const struct ouc_qc3b_session *s, unsigned long long now)
{
    if (!ouc_qc3b_fresh(s, now))
        return ouc_qc3b_info(0, 0, 0, OUC_QC3B_R_NONE);
    return ouc_qc3b_info(s->base_mv ? s->expect_mv - s->base_mv : 0, s->vbus_mv, s->ibus_ma, s->reason);
}

#endif
