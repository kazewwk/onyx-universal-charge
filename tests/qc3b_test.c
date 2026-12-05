/* SPDX-License-Identifier: GPL-2.0-or-later */
/*
 * Host test for the QC3 B assist decisions (kpm/ouc-qc3b.h) and the driver
 * layout mirror (kpm/ouc-mca.h, whose _Static_asserts compile here too):
 *   cc -std=gnu11 -Wall -Wextra -o t tests/qc3b_test.c && ./t
 * A small simulator plays the KPM hook (kpm/ouc.c qc3b_run) against a fake
 * driver: one sim_round() is one stock regulation call.
 */
#include <stdio.h>
#include <string.h>

#include "../kpm/ouc-qc3b.h"

static int failures;

#define EXPECT(cond, what)                                   \
    do {                                                     \
        if (!(cond)) {                                       \
            printf("FAIL %s (line %d)\n", what, __LINE__);  \
            ++failures;                                      \
        } else {                                             \
            printf("OK   %s\n", what);                      \
        }                                                    \
    } while (0)

#define MS(x) ((unsigned long long)(x) * OUC_QC3B_NS_PER_MS)
#define T0 MS(100000)
#define INFO_ADDR 0xffffff8012340000UL

struct sim {
    struct ouc_qc3b_session s;
    struct ouc_qc3b_lease lease;
    struct ouc_mca_view v;          /* fake driver state */
    struct ouc_qc3b_readings r;     /* what the getters return */
    struct ouc_qc3b_plan plan;      /* last round */
    unsigned long long now;
    int readings_ok;
    int set_volt_ok;
    int set_volt_calls;
    int stock_ret;
    int stock_delta_mv;             /* stock changes cur_adp_volt inside the call */
    int readings_taken;
};

static void sim_init(struct sim *m, int cur_mv)
{
    memset(m, 0, sizeof(*m));
    ouc_qc3b_init(&m->s);
    m->lease.active = 1;
    m->lease.limits.vmax_mv = 9000;
    m->lease.limits.ibus_ma = 2300;
    m->lease.limits.pmax_mw = 20000;

    m->v.info_addr = INFO_ADDR;
    m->v.thermal_cur_ptr = INFO_ADDR + 1400;
    memcpy(m->v.dt, ouc_mca_dt_signature, sizeof(m->v.dt));
    m->v.is_platform_qc = 1;
    m->v.adp_type = 7;
    m->v.charge_flag = 1;
    m->v.cur_protocol = 3;
    m->v.work_mode = 2;
    m->v.cur_cp_mode = 1;
    m->v.ratio = 2;
    m->v.min_adp_volt = 5000;
    m->v.max_adp_volt = 9500;
    m->v.max_adp_curr = 2500;
    m->v.cur_adp_volt = cur_mv;
    m->v.fv_mv = 4480;
    m->v.delta_fv_mv = 0;

    m->r.vbus_mv = cur_mv - 100;
    m->r.ibus_ma = 1000;
    m->r.vbat_mv = 4000;
    m->r.ibat_ma = 1900;
    m->r.ibat_vote_ma = 0;
    m->readings_ok = 1;
    m->set_volt_ok = 1;
    m->now = T0;
}

/* One stock regulation call with the hook around it, as kpm/ouc.c does it. */
static void sim_round(struct sim *m)
{
    struct ouc_qc3b_observed o;
    int before = m->v.cur_adp_volt;
    int stepped = 0, readings_ok = 0;
    unsigned int vmax = m->lease.active ? m->lease.limits.vmax_mv : 0;

    m->v.cur_adp_volt += m->stock_delta_mv;
    m->readings_taken = 0;
    ouc_qc3b_observe(&m->v, before, m->stock_ret, m->now, &o);
    ouc_qc3b_gate(&m->s, &o, &m->lease, &m->plan);
    if (m->plan.need_readings) {
        readings_ok = m->readings_ok;
        m->readings_taken = 1;
        ouc_qc3b_decide(&m->s, &o, &m->lease, &m->r, readings_ok, &m->plan);
    }
    if (m->plan.target_mv && ouc_qc3b_target_safe(o.cur_mv, m->plan.target_mv, vmax)) {
        ++m->set_volt_calls;
        stepped = m->set_volt_ok;
        if (stepped)
            m->v.cur_adp_volt = m->plan.target_mv;
    }
    ouc_qc3b_finish(&m->s, &m->plan, stepped, m->now, &m->r, readings_ok);
}

static void sim_after(struct sim *m, unsigned int ms)
{
    m->now += MS(ms);
    sim_round(m);
}

/* An assist session already in progress at `cur_mv` above `base_mv`, no step pending. */
static void sim_prime(struct sim *m, int base_mv, int cur_mv)
{
    sim_init(m, cur_mv);
    m->s.base_mv = base_mv;
    m->s.expect_mv = cur_mv;
    m->s.last_call_ns = T0 - MS(700);
    m->r.vbus_mv = cur_mv - 100;
}

static void test_layout(void)
{
    struct sim m;
    struct ouc_qc3b_observed o;

    sim_init(&m, 8400);
    EXPECT(ouc_mca_dt_ok(&m.v) && ouc_mca_is_qc3b(&m.v) && ouc_mca_witness_ok(&m.v) &&
               ouc_mca_regulating(&m.v, 0),
           "QC3 B view passes signature, witnesses and regulating");
    EXPECT(OUC_MCA_OFF(thermal_cur[1]) == 1400 && OUC_MCA_OFF(proc_data.cur_adp_volt) == 1508 &&
               OUC_MCA_OFF(is_platform_qc) == 840,
           "mirror offsets (also _Static_assert'ed)");
    m.v.dt[OUC_MCA_DT_QC3_IBUS] = 2000;
    EXPECT(!ouc_mca_dt_ok(&m.v), "one DT value off fails the signature");
    sim_init(&m, 8400);
    m.v.is_platform_qc = 2;
    EXPECT(!ouc_mca_dt_ok(&m.v), "a non-bool is_platform_qc fails the signature");
    sim_init(&m, 8400);
    m.v.thermal_cur_ptr += 8;
    EXPECT(!ouc_mca_witness_ok(&m.v), "thermal_cur pointing elsewhere fails the witness");
    sim_init(&m, 8400);
    m.v.work_mode = 1;
    EXPECT(!ouc_mca_witness_ok(&m.v), "div1 work mode fails the witness");
    sim_init(&m, 8400);
    m.v.stop_charging = 7;
    EXPECT(!ouc_mca_witness_ok(&m.v), "a non-bool stop_charging fails the witness");
    sim_init(&m, 8400);
    m.v.adp_type = 8;
    EXPECT(ouc_mca_dt_ok(&m.v) && !ouc_mca_is_qc3b(&m.v), "QC3.5 is not QC3 B");

    ouc_qc3b_unseen(T0, &o);
    EXPECT(!o.layout_ok && !o.qc3b && !o.regulating && o.cur_mv == 0, "unusable pointer observes nothing");
}

static void test_gates(void)
{
    struct sim m;

    sim_init(&m, 8400);
    m.lease.active = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NO_LEASE && m.s.base_mv == 0 && !m.set_volt_calls && !m.readings_taken,
           "no lease: reason 1, no base, no readings, no step");

    sim_prime(&m, 8400, 8600);
    m.v.adp_type = 6;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_QC3B && m.s.base_mv == 0 && m.s.expect_mv == 0 && !m.set_volt_calls,
           "QC3 A: reason 2 and the session is cleared");
    sim_prime(&m, 8400, 8600);
    m.v.is_platform_qc = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_QC3B && m.s.base_mv == 0, "not platform QC: reason 2");

    sim_prime(&m, 8400, 8600);
    m.v.dt[OUC_MCA_DT_QC_TAPER_SOC] = 90;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && m.plan.skip && m.s.base_mv == 8400 && !m.set_volt_calls,
           "DT signature mismatch: reason 3, counted as skip, session kept, no step");
    sim_prime(&m, 8400, 8600);
    m.lease.active = 0;
    m.v.thermal_cur_ptr = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && m.plan.skip && !m.set_volt_calls,
           "witness mismatch blocks even the return step");

    sim_prime(&m, 8400, 8600);
    m.v.charge_flag = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_REGULATING && !m.set_volt_calls, "charge_flag not CHARGING: reason 4");
    sim_prime(&m, 8400, 8600);
    m.v.stop_charging = 1;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_REGULATING && !m.set_volt_calls, "stop_charging set: reason 4");
    sim_prime(&m, 8400, 8600);
    m.stock_ret = -1;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_REGULATING && !m.set_volt_calls, "stock regulation failed: reason 4");
    sim_init(&m, 4900);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_REGULATING && m.s.base_mv == 0, "cur_adp_volt below 5 V: reason 4");
    sim_init(&m, 9600);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_REGULATING && m.s.base_mv == 0, "cur_adp_volt above 9.5 V: reason 4");

    sim_prime(&m, 8400, 8600);
    m.stock_delta_mv = 200;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_STOCK_STEPPED && !m.set_volt_calls && m.s.expect_mv == 8800 &&
               m.s.base_mv == 8400,
           "stock moved cur_adp_volt this call: reason 5, no step, session kept");
    m.stock_delta_mv = 0;
    sim_after(&m, 700);
    EXPECT(m.s.base_mv == 8400 && m.plan.reason != OUC_QC3B_R_STOCK_STEPPED,
           "the next call continues the same session");

    sim_init(&m, 8400);
    m.readings_ok = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && m.readings_taken && !m.set_volt_calls,
           "failed reading: reason 7, no step");
}

static void test_sanity(void)
{
    struct sim m;

    sim_init(&m, 8400);
    m.r.ibus_ma = -1;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && !m.set_volt_calls, "negative IBUS reads as failure");
    sim_init(&m, 8400);
    m.r.vbus_mv = 2000;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED, "VBUS 2 V reads as failure");
    sim_init(&m, 8400);
    m.r.ibat_vote_ma = -22;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED, "votable error reads as failure");
    sim_init(&m, 8400);
    m.v.fv_mv = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED, "fv 0 reads as failure");
    sim_init(&m, 8400);
    m.v.delta_fv_mv = 600;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED, "delta_fv 600 reads as failure");
    sim_init(&m, 8400);
    m.r.vbat_mv = 5200;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED, "VBAT 5.2 V reads as failure");
}

static void test_up_sequence(void)
{
    struct sim m;

    sim_init(&m, 8400);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8600 && m.s.base_mv == 8400 &&
               m.set_volt_calls == 1 && m.s.expect_mv == 8600 && m.s.gain_pending && m.s.ibus_at_step_ma == 1000,
           "first leased call: base 8400, one 200 mV step to 8600");
    EXPECT(ouc_qc3b_active(&m.s, m.now), "status ACTIVE once above base");
    EXPECT(ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(200, 8300, 1000, OUC_QC3B_R_UP), "qc3b-info after the step");

    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.set_volt_calls == 1 && !m.readings_taken,
           "700 ms later: reason 6, no readings");
    sim_after(&m, 1299);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.set_volt_calls == 1, "1999 ms after the step: still waiting");

    m.r.ibus_ma = 1500;
    m.r.vbus_mv = 8500;
    sim_after(&m, 1);
    EXPECT(m.s.gain_ma == 500, "measured IBUS rise 500 mA becomes the gain");
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8800 && m.set_volt_calls == 2,
           "2000 ms after the step: next step to 8800");

    m.r.ibus_ma = 1900;
    m.r.vbus_mv = 8700;
    sim_after(&m, 2000);
    EXPECT(m.s.gain_ma == 400 && m.plan.reason == OUC_QC3B_R_HOLD && m.v.cur_adp_volt == 8800 &&
               m.set_volt_calls == 2,
           "IBUS + gain reaches the cap: hold (reason 11)");
    EXPECT(m.s.base_mv == 8400, "base stays at the session start");
}

static void test_up_limits(void)
{
    struct sim m;

    sim_prime(&m, 8400, 9000);
    m.r.ibus_ma = 500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && !m.set_volt_calls, "at vmax 9000: hold");

    sim_prime(&m, 8400, 8800);
    m.r.ibus_ma = 500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000, "one step below vmax: up to exactly vmax");

    sim_prime(&m, 8400, 9000);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.r.ibus_ma = 1500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && !m.set_volt_calls, "9200 mV x 2300 mA > 20 W: hold");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.lease.limits.pmax_mw = 22000;
    m.r.ibus_ma = 1500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9200, "same with pmax 22 W: up");

    sim_prime(&m, 8400, 8600);
    m.r.vbat_mv = 4400;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && !m.set_volt_calls, "VBAT = fv - 80: hold");
    sim_prime(&m, 8400, 8600);
    m.r.vbat_mv = 4399;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "VBAT = fv - 81: up");
    sim_prime(&m, 8400, 8600);
    m.v.delta_fv_mv = 100;
    m.r.vbat_mv = 4300;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD, "smart charge delta_fv lowers the up margin");

    sim_prime(&m, 8400, 8600);
    m.r.ibat_vote_ma = 3500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD, "IBAT + 2 gain = div2_single vote: hold");
    sim_prime(&m, 8400, 8600);
    m.r.ibat_vote_ma = 3501;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "IBAT + 2 gain below the vote: up");
    sim_prime(&m, 8400, 8600);
    m.r.ibat_vote_ma = 6000;
    m.r.ibat_ma = 3400;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD, "a vote above the DT 5000 mA is capped at 5000");
    EXPECT(ouc_qc3b_ibat_cap(0) == 5000 && ouc_qc3b_ibat_cap(1200) == 1200 && ouc_qc3b_ibat_cap(9000) == 5000,
           "IBAT ceiling: no vote -> DT 5000, else min(vote, 5000)");
}

static void test_down(void)
{
    struct sim m;

    sim_prime(&m, 8400, 8800);
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600 && m.set_volt_calls == 1,
           "IBUS > cap + 100: down 200 mV (reason 9)");
    sim_prime(&m, 8400, 8800);
    m.r.vbus_mv = 8300; /* 8300 x 2400 = 19.92 W, under the power cap */
    m.r.ibus_ma = 2400;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && !m.set_volt_calls, "IBUS = cap + 100: hold");

    sim_prime(&m, 8400, 8800);
    m.r.vbus_mv = 8700;
    m.r.ibus_ma = 2300;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "VBUS x IBUS > 20 W: down");

    sim_prime(&m, 8400, 8800);
    m.r.ibat_ma = 5001;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BATT && m.v.cur_adp_volt == 8600, "IBAT > 5000: down (reason 10)");
    sim_prime(&m, 8400, 8800);
    m.r.ibat_vote_ma = 3000;
    m.r.ibat_ma = 3001;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BATT && m.v.cur_adp_volt == 8600,
           "IBAT above the thermal vote: down");
    sim_prime(&m, 8400, 8800);
    m.r.vbat_mv = 4450;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BATT && m.v.cur_adp_volt == 8600, "VBAT >= fv - 30: down");
    sim_prime(&m, 8400, 8800);
    m.r.vbat_mv = 4449;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && !m.set_volt_calls, "VBAT = fv - 31: hold");

    sim_prime(&m, 8400, 8800);
    m.r.ibus_ma = 2500;
    m.r.ibat_ma = 6000;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS, "bus and battery both over: reported as bus");

    sim_prime(&m, 8500, 8600);
    m.r.ibus_ma = 2500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8500, "down stops at base (100 mV step)");
    sim_prime(&m, 8600, 8600);
    m.r.ibus_ma = 2500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && !m.set_volt_calls && m.v.cur_adp_volt == 8600,
           "never below base: no step at base");

    sim_prime(&m, 8400, 8800);
    m.lease.limits.vmax_mv = 8500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "renewed with lower vmax: step down");
}

static void test_return(void)
{
    struct sim m;

    sim_init(&m, 8400);
    sim_round(&m);
    m.lease.active = 0;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.v.cur_adp_volt == 8600, "lease gone: waits out the interval");
    m.readings_ok = 0;
    sim_after(&m, 1300);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8400 && !m.readings_taken,
           "then steps back to base without readings (reason 12)");
    sim_after(&m, 2000);
    EXPECT(m.plan.reason == OUC_QC3B_R_NO_LEASE && m.v.cur_adp_volt == 8400 && m.set_volt_calls == 2,
           "at base: reason 1, no further steps");
    EXPECT(!ouc_qc3b_active(&m.s, m.now), "status ACTIVE clears at base");

    sim_prime(&m, 8400, 9000);
    m.lease.active = 0;
    sim_round(&m);
    EXPECT(m.v.cur_adp_volt == 8800, "return from 9000: 8800");
    sim_after(&m, 1999);
    EXPECT(m.v.cur_adp_volt == 8800 && m.plan.reason == OUC_QC3B_R_INTERVAL, "return waits 2 s per step");
    sim_after(&m, 1);
    EXPECT(m.v.cur_adp_volt == 8600, "return: 8600");
    sim_after(&m, 2000);
    EXPECT(m.v.cur_adp_volt == 8400 && m.plan.reason == OUC_QC3B_R_RETURN, "return: 8400 = base");
    sim_after(&m, 2000);
    EXPECT(m.set_volt_calls == 3 && m.plan.reason == OUC_QC3B_R_NO_LEASE, "three return steps in total");

    sim_prime(&m, 8400, 8600);
    m.lease.active = 0;
    m.lease.limits.vmax_mv = 0;
    sim_round(&m);
    EXPECT(m.v.cur_adp_volt == 8400, "return works with the lease limits cleared");
}

static void test_sessions(void)
{
    struct sim m;

    sim_init(&m, 8400);
    sim_round(&m);
    m.v.cur_adp_volt = 9000; /* stock stopped (9 V) between calls */
    sim_after(&m, 700);
    EXPECT(m.s.base_mv == 9000 && m.plan.reason != OUC_QC3B_R_INTERVAL,
           "someone else moved cur_adp_volt between calls: new session from the new value");

    sim_init(&m, 8400);
    sim_round(&m);
    sim_after(&m, 10000);
    EXPECT(m.s.base_mv == 8400, "10 s between calls is still the same session");
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 1100;
    sim_after(&m, 10001);
    EXPECT(m.s.base_mv == 8600 && m.s.gain_ma == OUC_QC3B_GAIN_INIT_MA,
           "a 10.001 s gap starts a new session (base, gain reset)");

    sim_init(&m, 8400);
    sim_round(&m);
    EXPECT(ouc_qc3b_report(&m.s, m.now + MS(10000)) != 0 && ouc_qc3b_active(&m.s, m.now + MS(10000)),
           "report fresh for 10 s");
    EXPECT(ouc_qc3b_report(&m.s, m.now + MS(10001)) == 0 && !ouc_qc3b_active(&m.s, m.now + MS(10001)),
           "stale report reads as no data after unplug");

    sim_init(&m, 8400);
    sim_round(&m);
    m.v.adp_type = 0;
    sim_after(&m, 700);
    EXPECT(!ouc_qc3b_active(&m.s, m.now) &&
               ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(0, 8300, 1000, OUC_QC3B_R_NOT_QC3B),
           "type change: base cleared, report shows reason 2");
}

static void test_gain(void)
{
    struct sim m;

    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 1100;
    sim_after(&m, 2000);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_MIN_MA, "small IBUS rise: gain clamps to 300");
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 700;
    sim_after(&m, 2000);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_MIN_MA, "IBUS fell: gain clamps to 300");
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 2900;
    sim_after(&m, 2000);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_MAX_MA && m.plan.reason == OUC_QC3B_R_DOWN_BUS,
           "big IBUS rise: gain clamps to 1200 (and the overshoot steps down)");
    sim_init(&m, 8400);
    sim_round(&m);
    m.readings_ok = 0;
    sim_after(&m, 2000);
    EXPECT(m.s.gain_pending, "a failed reading keeps the gain measurement pending");

    sim_prime(&m, 8400, 8600);
    m.s.gain_ma = 0;
    sim_round(&m);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_INIT_MA, "an invalid gain falls back to 800");

    sim_init(&m, 8400);
    m.set_volt_ok = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && m.v.cur_adp_volt == 8400 && m.s.expect_mv == 8400 &&
               !m.s.gain_pending && m.s.last_step_ns == T0,
           "set_volt failure: reason 7, cur_adp_volt untouched, interval restarts");
    m.set_volt_ok = 1;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL, "no retry inside the interval");
}

static void test_follow(void)
{
    struct sim m;

    /* An adapter that ignores the requests: IBUS and VBUS stay put after our steps. */
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 1050;
    m.r.vbus_mv = 8320;
    sim_after(&m, 2000);
    EXPECT(m.s.no_follow == 1 && m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8800,
           "one unfollowed up step: still steps");
    m.r.ibus_ma = 1099;
    m.r.vbus_mv = 8369;
    sim_after(&m, 2000);
    EXPECT(m.s.no_follow == 2 && m.plan.reason == OUC_QC3B_R_HOLD && m.v.cur_adp_volt == 8800,
           "two unfollowed up steps in a row: no more up steps");
    m.r.ibus_ma = 500;
    sim_after(&m, 2000);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && m.set_volt_calls == 2, "stays held for the session");
    m.r.ibus_ma = 2500;
    sim_after(&m, 2000);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "down steps still work");
    m.v.adp_type = 0;
    sim_after(&m, 700);
    EXPECT(m.s.no_follow == 0, "a new session forgets it");

    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 1050;
    m.r.vbus_mv = 8350;
    sim_after(&m, 2000);
    EXPECT(m.s.no_follow == 0 && m.plan.reason == OUC_QC3B_R_UP, "VBUS rose 50 mV: followed");
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 1100;
    m.r.vbus_mv = 8300;
    sim_after(&m, 2000);
    EXPECT(m.s.no_follow == 0 && m.plan.reason == OUC_QC3B_R_UP, "IBUS rose 100 mA: followed");
}

static void test_hard_caps(void)
{
    struct sim m;

    /* Even with limits past the compiled caps (kernel clamps first), decisions stay inside them. */
    sim_prime(&m, 8400, 9400);
    m.lease.limits.vmax_mv = 12000;
    m.lease.limits.ibus_ma = 4000;
    m.lease.limits.pmax_mw = 40000;
    m.r.ibus_ma = 500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && !m.set_volt_calls, "VBUS never above 9500");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.ibus_ma = 4000;
    m.lease.limits.pmax_mw = 22000;
    m.r.vbus_mv = 8000; /* 8000 x 2601 = 20.8 W, under the power cap */
    m.r.ibus_ma = 2601;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS, "IBUS cap never above 2500 (2601 > 2500 + 100)");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.ibus_ma = 4000;
    m.lease.limits.pmax_mw = 22000;
    m.r.vbus_mv = 8000;
    m.r.ibus_ma = 2600;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD && !m.set_volt_calls, "IBUS 2600 with a 4000 lease: hold, no up");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.lease.limits.pmax_mw = 40000;
    m.r.vbus_mv = 9000;
    m.r.ibus_ma = 2450;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS, "power cap never above 22 W");

    EXPECT(ouc_qc3b_target_safe(8400, 8600, 9000), "safe: one step up inside vmax");
    EXPECT(ouc_qc3b_target_safe(9300, 9100, 0), "safe: one step down without a lease");
    EXPECT(ouc_qc3b_target_safe(8500, 8400, 0), "safe: partial step down to base");
    EXPECT(ouc_qc3b_target_safe(8800, 9000, 12000), "safe: vmax above 9500 treated as 9500");
    EXPECT(!ouc_qc3b_target_safe(8400, 8800, 9500), "unsafe: two steps at once");
    EXPECT(!ouc_qc3b_target_safe(9400, 9600, 12000), "unsafe: above 9500");
    EXPECT(!ouc_qc3b_target_safe(9300, 9500, 9000), "unsafe: up past vmax");
    EXPECT(!ouc_qc3b_target_safe(8400, 8600, 0), "unsafe: up without a lease");
    EXPECT(!ouc_qc3b_target_safe(5100, 4900, 9000), "unsafe: below 5000");
    EXPECT(!ouc_qc3b_target_safe(8400, 8400, 9000), "unsafe: no change");
}

int main(void)
{
    test_layout();
    test_gates();
    test_sanity();
    test_up_sequence();
    test_up_limits();
    test_down();
    test_return();
    test_sessions();
    test_gain();
    test_follow();
    test_hard_caps();

    printf("%s (%d failure%s)\n", failures ? "FAILED" : "PASSED", failures, failures == 1 ? "" : "s");
    return failures != 0;
}
