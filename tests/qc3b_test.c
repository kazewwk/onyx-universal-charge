/* SPDX-License-Identifier: GPL-2.0-or-later */
/*
 * Host test for the QC3 B assist decisions (kpm/ouc-qc3b.h) and the driver
 * layout mirror (kpm/ouc-mca.h, whose _Static_asserts compile here too):
 *   cc -std=gnu11 -Wall -Wextra -o t tests/qc3b_test.c && ./t
 * A small simulator plays the KPM hook (kpm/ouc.c qc3b_run) against a fake
 * driver and adapter: one sim_round() is one stock regulation call. With
 * `adsp` set, VBUS follows the pulses of the ADSP truncation model for the
 * set_volt request instead of the target. The plug state (safe exit) and the
 * monitor's total_err count after a failed round are simulated too.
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
    struct ouc_qc3b_plug g;
    struct ouc_qc3b_lease lease;
    unsigned long long lease_until; /* nonzero: the lease is active before this time (TTL) */
    struct ouc_mca_view v;          /* fake driver state */
    struct ouc_qc3b_readings r;     /* what the getters return now */
    struct ouc_qc3b_plan plan;      /* last round */
    unsigned long long now;
    int readings_ok;
    int set_volt_ok;
    int set_volt_calls;
    int record_writes;
    int stock_ret;
    int stock_delta_mv;             /* stock changes cur_adp_volt inside the call */
    int readings_taken;
    int follow;                     /* the adapter follows: VBUS moves with each step */
    int ibus_per_step_ma;           /* ... and IBUS by this much per 200 mV */
    int adsp;                       /* VBUS moves by the ADSP pulses for the request, not by the target */
    int adsp_mv;                    /* ... the ADSP's tracked voltage T */
    int last_request_mv;            /* value of the last set_volt call */
    int ret;                        /* what the regulation round returned to the monitor */
    int trigger;                    /* safe exit trigger of the last round, OUC_QC3B_TRIG_NONE: none */
    int exits;                      /* safe exits fired */
};

/*
 * ADSP model (kpm/ouc-qc3b.h header comment): an absolute request sends
 * trunc((request - T) / 200) pulses, C division toward zero, and T moves
 * 200 mV per pulse. Returns the signed pulse count.
 */
static int adsp_request(int *t_mv, int request_mv)
{
    int pulses = (request_mv - *t_mv) / OUC_QC3B_STEP_MV;

    *t_mv += pulses * OUC_QC3B_STEP_MV;
    return pulses;
}

/* T stays inside (record - 200, record] (kpm/ouc-qc3b.h header comment). */
static int adsp_tracks(int t_mv, int record_mv)
{
    return t_mv > record_mv - OUC_QC3B_STEP_MV && t_mv <= record_mv;
}

static void sim_init(struct sim *m, int cur_mv)
{
    memset(m, 0, sizeof(*m));
    ouc_qc3b_init(&m->s);
    ouc_qc3b_plug_init(&m->g);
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
    m->v.temp_max_cur = 6000;

    m->r.vbus_mv = cur_mv - 100;
    m->r.ibus_ma = 1000;
    m->r.vbat_mv = 4000;
    m->r.ibat_ma = 1900;
    m->r.ibat_vote_ma = 0;
    m->r.soc_pct = 50;
    m->readings_ok = 1;
    m->set_volt_ok = 1;
    m->follow = 1;
    m->ibus_per_step_ma = 400;
    m->now = T0;
}

/* One stock regulation call with the hook around it, as kpm/ouc.c qc3b_run does it. */
static void sim_round(struct sim *m)
{
    struct ouc_qc3b_observed o;
    struct ouc_qc3b_readings got = m->r;
    int before = m->v.cur_adp_volt;
    int stepped = 0, readings_ok = 0;
    unsigned int vmax;

    if (m->lease_until)
        m->lease.active = m->now < m->lease_until;
    vmax = m->lease.active ? m->lease.limits.vmax_mv : 0;
    m->v.cur_adp_volt += m->stock_delta_mv;
    m->readings_taken = 0;
    m->ret = m->stock_ret;
    ouc_qc3b_observe(&m->v, before, m->stock_ret, m->now, &o);
    ouc_qc3b_plug_observe(&m->g, &o);
    ouc_qc3b_gate(&m->s, &o, &m->lease, &m->plan);
    if (m->plan.need_readings || ouc_qc3b_plug_wants_readings(&m->g, &o)) {
        readings_ok = m->readings_ok;
        m->readings_taken = 1;
    }
    if (m->plan.need_readings)
        ouc_qc3b_decide(&m->s, &o, &m->lease, &got, readings_ok, &m->plan);
    m->trigger = ouc_qc3b_safe_check(&m->g, &o, &m->lease, &got, readings_ok);
    if (m->trigger) {
        int err_set = 0;

        ouc_qc3b_safe_plan(&m->plan);
        if (o.witness_ok) {
            if (m->v.total_err <= OUC_MCA_QC_MAX_ERR_COUNT)
                m->v.total_err = OUC_MCA_QC_MAX_ERR_COUNT + 1;
            err_set = 1;
        }
        ouc_qc3b_safe_fire(&m->g, m->trigger, err_set);
        if (!m->stock_ret)
            m->ret = OUC_QC3B_SAFE_RET;
        ++m->exits;
    }
    if (m->plan.record_mv) {
        if (ouc_qc3b_record_safe(o.cur_mv, m->plan.record_mv) && m->v.cur_adp_volt == o.cur_mv) {
            m->v.cur_adp_volt = m->plan.record_mv;
            ++m->record_writes;
        } else {
            m->plan.record_mv = 0;
        }
    }
    if (m->plan.target_mv && ouc_qc3b_request_safe(o.cur_mv, m->plan.target_mv, m->plan.request_mv, vmax)) {
        ++m->set_volt_calls;
        m->last_request_mv = m->plan.request_mv;
        stepped = m->set_volt_ok;
        if (stepped) {
            int delta = m->plan.target_mv - o.cur_mv;

            if (m->adsp)
                delta = adsp_request(&m->adsp_mv, m->plan.request_mv) * OUC_QC3B_STEP_MV;
            if (m->follow) {
                m->r.vbus_mv += delta;
                m->r.ibus_ma += m->ibus_per_step_ma * delta / OUC_QC3B_STEP_MV;
            }
            if (m->v.cur_adp_volt == o.cur_mv)
                m->v.cur_adp_volt = m->plan.target_mv;
        }
    }
    ouc_qc3b_finish(&m->s, &o, &m->plan, stepped, &got, readings_ok);
    ouc_qc3b_plug_finish(&m->g, &o, &m->plan, stepped);
    if (m->ret)
        ++m->v.total_err; /* the monitor counts a failed regulation round (Q:3452-3453) */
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
    m->s.info_addr = INFO_ADDR;
    m->s.last_call_ns = T0 - MS(700);
    m->s.round = 10;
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
    EXPECT(OUC_MCA_OFF(proc_data.temp_max_cur[0]) == 1584 &&
               OUC_MCA_OFF(proc_data.temp_max_cur[0]) > OUC_MCA_OFF(proc_data.ratio) &&
               OUC_MCA_OFF(proc_data.temp_max_cur[0]) < OUC_MCA_OFF(proc_data.thermal_cur),
           "temp_max_cur sits between the witnessed ratio and thermal_cur");
    EXPECT(OUC_MCA_OFF(proc_data.total_err) == 1448 &&
               OUC_MCA_OFF(proc_data.total_err) > OUC_MCA_OFF(proc_data.adp_type) &&
               OUC_MCA_OFF(proc_data.total_err) < OUC_MCA_OFF(proc_data.cur_protocol) &&
               OUC_MCA_QC_MAX_ERR_COUNT == 10,
           "total_err sits between adp_type and the witnessed cur_protocol; stock gives up above 10");
    m.v.dt[OUC_MCA_DT_QC3_IBUS] = 2000;
    EXPECT(!ouc_mca_dt_ok(&m.v), "one DT value off fails the signature");
    sim_init(&m, 8400);
    m.v.is_platform_qc = 2;
    EXPECT(!ouc_mca_dt_ok(&m.v), "a non-bool is_platform_qc fails the signature");
    sim_init(&m, 8400);
    m.v.thermal_cur_ptr += 8;
    EXPECT(!ouc_mca_witness_ok(&m.v), "thermal_cur pointing elsewhere fails the witness");
    ouc_qc3b_observe(&m.v, 8400, 0, T0, &o);
    EXPECT(o.qc3b && !o.witness_ok && o.charging && !o.regulating && o.info_addr == INFO_ADDR,
           "a failed witness still observes the charging flags");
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
    EXPECT(!o.layout_ok && !o.qc3b && !o.charging && !o.regulating && o.cur_mv == 0,
           "unusable pointer observes nothing");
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

    /* M2: only the witnesses fail, DT signature and QC3 B type hold. */
    sim_prime(&m, 8400, 8600);
    m.lease.active = 0;
    m.v.thermal_cur_ptr = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.plan.skip && m.v.cur_adp_volt == 8400 &&
               m.set_volt_calls == 1 && !m.readings_taken,
           "witness mismatch: a raise of ours still walks back (reason 12, counted as skip)");
    EXPECT(m.plan.target_mv == 8400 && m.plan.request_mv == 8201 && m.last_request_mv == 8201,
           "... target 8400 is the record, set_volt gets target - 199 = 8201");
    sim_prime(&m, 8400, 8600);
    m.v.work_mode = 1;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8400,
           "witness mismatch while leased: walks back too, never up");
    sim_prime(&m, 8400, 9000);
    m.lease.active = 0;
    m.v.thermal_cur_ptr = 0;
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && m.v.cur_adp_volt == 8800 && m.set_volt_calls == 1,
           "witness-less walk back keeps a round between steps");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8600, "... then steps again");
    sim_prime(&m, 8400, 8600);
    m.v.thermal_cur_ptr = 0;
    m.v.charge_flag = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && !m.set_volt_calls, "witness mismatch, not charging: no step");
    sim_prime(&m, 8400, 8600);
    m.v.thermal_cur_ptr = 0;
    m.s.info_addr = INFO_ADDR + 64;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && !m.set_volt_calls,
           "witness mismatch on another info than the base's: no step");
    sim_prime(&m, 8400, 8400);
    m.v.thermal_cur_ptr = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && !m.set_volt_calls, "witness mismatch at base: no step");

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
    sim_round(&m);
    m.stock_delta_mv = 200;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_STOCK_STEPPED && !m.s.verify,
           "stock moving cur_adp_volt drops the check of our last step");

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
    sim_init(&m, 8400);
    m.v.temp_max_cur = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && !m.set_volt_calls, "temp_max_cur 0 reads as failure");
    sim_init(&m, 8400);
    m.v.temp_max_cur = 20001;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED, "temp_max_cur 20001 reads as failure");
    sim_init(&m, 8400);
    m.v.temp_max_cur = 20000;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "temp_max_cur 20000 is sane");
}

static void test_up_sequence(void)
{
    struct sim m;

    sim_init(&m, 8400);
    m.lease.limits.pmax_mw = 22000;
    m.r.ibus_ma = 500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8600 && m.s.base_mv == 8400 &&
               m.set_volt_calls == 1 && m.s.expect_mv == 8600 && m.s.verify && m.s.step_from_mv == 8400 &&
               m.s.step_to_mv == 8600 && m.s.vbus_at_step_mv == 8300 && m.s.ibus_at_step_ma == 500,
           "first leased call: base 8400, one 200 mV step to 8600, check pending");
    EXPECT(m.plan.request_mv == 8600 && m.last_request_mv == 8600, "an up step requests its target");
    EXPECT(ouc_qc3b_active(&m.s, m.now), "status ACTIVE once above base");
    EXPECT(ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(200, 8300, 500, OUC_QC3B_R_UP), "qc3b-info after the step");

    sim_after(&m, 700);
    EXPECT(m.readings_taken && !m.s.verify && m.s.no_follow == 0 && m.s.gain_ma == OUC_QC3B_GAIN_MIN_MA,
           "the very next round reads: VBUS +200 followed, IBUS +400 is the gain, at least 900");
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.set_volt_calls == 1, "... but no step in that round (reason 6)");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.readings_taken && m.set_volt_calls == 1,
           "1400 ms after the step: up still waits for 2 s");
    sim_after(&m, 599);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.set_volt_calls == 1, "1999 ms after the step: still waiting");
    sim_after(&m, 1);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8800 && m.set_volt_calls == 2,
           "2000 ms after the step: next step to 8800");

    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.s.gain_ma == 900, "checked again, gain 900");
    sim_after(&m, 1300);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000 && m.set_volt_calls == 3,
           "IBUS 1300 + gain 900 <= cap, (8700 + 200) x 2200 <= 21.5 W: step to vmax 9000");
    sim_after(&m, 2000);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && m.v.cur_adp_volt == 9000 && m.set_volt_calls == 3,
           "at vmax: hold (reason 14)");
    EXPECT(m.s.base_mv == 8400, "base stays at the session start");
}

static void test_up_limits(void)
{
    struct sim m;

    sim_prime(&m, 8400, 9000);
    m.r.ibus_ma = 500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.set_volt_calls, "at vmax 9000: hold");

    sim_prime(&m, 8400, 8800);
    m.r.ibus_ma = 500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000, "one step below vmax: up to exactly vmax");

    /* The last up step may be shortened to land on vmax: off-grid stock record 2 VBAT + delta_volt. */
    sim_init(&m, 8820);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000 && m.set_volt_calls == 1 &&
               m.s.base_mv == 8820 && m.s.verify && m.s.step_to_mv == 9000,
           "record 8820, vmax 9000: up to exactly 9000 (180 mV)");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.s.verify && m.s.no_follow == 0 && m.s.gain_ma == 900 &&
               m.set_volt_calls == 1,
           "VBUS +180 followed (IBUS +360, gain 900), then at vmax: hold");
    m.r.ibus_ma = 2401;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8820 && m.set_volt_calls == 2,
           "down from 9000 stops at base 8820");
    sim_init(&m, 8920);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.set_volt_calls, "record 8920, vmax 9000: hold (80 mV room)");
    sim_init(&m, 8900);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000, "record 8900, vmax 9000: up (100 mV room)");
    sim_init(&m, 9000);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.set_volt_calls, "record 9000, vmax 9000: hold");
    sim_init(&m, 8600);
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8800, "record 8600, vmax 9000: 8800 as before");
    sim_init(&m, 8820);
    m.lease.limits.pmax_mw = 19232;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000,
           "power checks VBUS one pulse up, shortened step too: (8720 + 200) x 2100 = 18.732 W fits 19.232 - 0.5 W");
    sim_init(&m, 8820);
    m.lease.limits.pmax_mw = 19231;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_POWER && !m.set_volt_calls, "... and holds at pmax 19.231 W");
    EXPECT(ouc_qc3b_up_target(8600, 9000) == 8800 && ouc_qc3b_up_target(8820, 9000) == 9000 &&
               ouc_qc3b_up_target(8900, 9000) == 9000 && ouc_qc3b_up_target(8901, 9000) == 0 &&
               ouc_qc3b_up_target(9000, 9000) == 0 && ouc_qc3b_up_target(9400, 9500) == 9500,
           "up target: min(cur + 200, vmax), at least 100 mV");

    sim_prime(&m, 8400, 9000);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.r.ibus_ma = 1200;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_POWER && !m.set_volt_calls, "(8900 + 200) mV x 2300 mA > 19.5 W: hold");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.lease.limits.pmax_mw = 22000;
    m.r.ibus_ma = 1200;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9200, "same with pmax 22 W: up");

    /* S2 (0.2.3): up while IBUS + gain <= cap, no up hysteresis (down stays above cap + 100). */
    sim_prime(&m, 8400, 8600);
    m.lease.limits.pmax_mw = 22000;
    m.r.ibus_ma = 1200;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "IBUS + gain = cap: up");
    sim_prime(&m, 8400, 8600);
    m.lease.limits.pmax_mw = 22000;
    m.r.ibus_ma = 1201;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS && !m.set_volt_calls, "IBUS + gain = cap + 1: hold (0.2.2 stepped)");

    sim_prime(&m, 8400, 8600);
    m.r.vbat_mv = 4400;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VBAT && !m.set_volt_calls, "VBAT = fv - 80: hold");
    sim_prime(&m, 8400, 8600);
    m.r.vbat_mv = 4399;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "VBAT = fv - 81: up");
    sim_prime(&m, 8400, 8600);
    m.v.delta_fv_mv = 100;
    m.r.vbat_mv = 4300;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VBAT, "smart charge delta_fv lowers the up margin");

    sim_prime(&m, 8400, 8600);
    m.r.ibat_vote_ma = 4100;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBAT, "IBAT + 2 gain = div2_single vote: hold");
    sim_prime(&m, 8400, 8600);
    m.r.ibat_vote_ma = 4101;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "IBAT + 2 gain below the vote: up");
    sim_prime(&m, 8400, 8600);
    m.r.ibat_vote_ma = 6000;
    m.r.ibat_ma = 3400;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBAT, "a vote above the DT 5000 mA is capped at 5000");

    /* M3: the temperature zone limit lowers the IBAT ceiling too. */
    sim_prime(&m, 8400, 8600);
    m.v.temp_max_cur = 4100;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBAT, "IBAT + 2 gain = temp_max_cur: hold");
    sim_prime(&m, 8400, 8600);
    m.v.temp_max_cur = 4101;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "IBAT + 2 gain below temp_max_cur: up");
    sim_prime(&m, 8400, 8600);
    m.v.temp_max_cur = 3000;
    m.r.ibat_ma = 3001;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BATT && m.v.cur_adp_volt == 8400, "IBAT above temp_max_cur: down");
    EXPECT(ouc_qc3b_ibat_cap(0, 6000) == 5000 && ouc_qc3b_ibat_cap(1200, 6000) == 1200 &&
               ouc_qc3b_ibat_cap(9000, 6000) == 5000 && ouc_qc3b_ibat_cap(0, 3000) == 3000 &&
               ouc_qc3b_ibat_cap(2000, 3000) == 2000 && ouc_qc3b_ibat_cap(4000, 3000) == 3000,
           "IBAT ceiling: min(DT 5000, vote if any, temp_max_cur)");

    /* I1: up only while the measured VBUS agrees with cur_adp_volt. */
    sim_prime(&m, 8400, 8600);
    m.r.vbus_mv = 8300;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && !m.set_volt_calls, "VBUS 300 mV under the record: reason 13");
    sim_prime(&m, 8400, 8600);
    m.r.vbus_mv = 8301;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "VBUS 299 mV under the record: up");
    sim_prime(&m, 8400, 8600);
    m.r.vbus_mv = 8900;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && !m.set_volt_calls, "VBUS 300 mV over the record: reason 13");
    sim_prime(&m, 8400, 8600);
    m.r.vbus_mv = 8899;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "VBUS 299 mV over the record: up");
    sim_prime(&m, 8400, 8800);
    m.r.vbus_mv = 8300;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "a VBUS mismatch still steps down");
    sim_prime(&m, 8400, 8800);
    m.lease.active = 0;
    m.r.vbus_mv = 8000;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8600, "a VBUS mismatch still walks back");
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
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS && !m.set_volt_calls, "IBUS = cap + 100: hold");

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
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VBAT && !m.set_volt_calls, "VBAT = fv - 31: hold");

    sim_prime(&m, 8400, 8800);
    m.r.ibus_ma = 2500;
    m.r.ibat_ma = 6000;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS, "bus and battery both over: reported as bus");

    sim_prime(&m, 8500, 8600);
    m.r.ibus_ma = 2500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8500 && m.last_request_mv == 8301,
           "down stops at base (100 mV step), requests base - 199");
    sim_prime(&m, 8600, 8600);
    m.r.ibus_ma = 2500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS && !m.set_volt_calls && m.v.cur_adp_volt == 8600,
           "never below base: no step at base, IBUS over the cap reads hold 15");

    sim_prime(&m, 8400, 8800);
    m.lease.limits.vmax_mv = 8500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "renewed with lower vmax: step down");

    /* M2 */
    sim_prime(&m, 8400, 8800);
    m.lease.limits.vmax_mv = 8500;
    m.readings_ok = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "cur > vmax steps down without readings");
    sim_prime(&m, 8800, 9000);
    m.lease.limits.vmax_mv = 8500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8800, "base above vmax: reason 12, not 9");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && m.v.cur_adp_volt == 8800 && m.set_volt_calls == 1,
           "base above vmax, at base: no step, reason 14 (0.2.1 said 12)");

    /* M1: measured VBUS over vmax + 200 */
    sim_prime(&m, 8400, 8800);
    m.r.vbus_mv = 9201;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "VBUS > vmax + 200: down (reason 9)");
    sim_prime(&m, 8400, 8800);
    m.lease.limits.pmax_mw = 22000; /* (9200 + 200) x (1000 + 1100) = 19.74 W fits */
    m.r.vbus_mv = 9200;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && !m.set_volt_calls, "VBUS = vmax + 200: no down, no up");
    sim_prime(&m, 8400, 8800);
    m.lease.active = 0;
    m.r.vbus_mv = 9701;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600,
           "no lease, VBUS > 9500 + 200: down (reason 9)");
    sim_prime(&m, 8400, 8800);
    m.lease.active = 0;
    m.r.vbus_mv = 9700;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8600, "no lease, VBUS = 9700: plain return");

    /* I2: down skips the 2 s interval but keeps a round between steps. */
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 2500;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.v.cur_adp_volt == 8600 &&
               m.s.gain_ma == OUC_QC3B_GAIN_MAX_MA && !m.exits,
           "overshoot right after an up step: measured, no step in that round");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8400 && m.set_volt_calls == 2,
           "next round (1.4 s after the up step): down");

    sim_prime(&m, 8400, 9000);
    m.ibus_per_step_ma = 0;
    m.r.ibus_ma = 2500;
    sim_round(&m);
    EXPECT(m.v.cur_adp_volt == 8800, "consecutive downs: 8800");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.v.cur_adp_volt == 8800, "consecutive downs: a round between");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "consecutive downs: 8600");
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.v.cur_adp_volt == 8400 && m.set_volt_calls == 3, "consecutive downs: 8400");
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS && m.v.cur_adp_volt == 8400 && m.set_volt_calls == 3,
           "consecutive downs: stop at base (reason 15)");

    sim_prime(&m, 8400, 8800);
    m.ibus_per_step_ma = 0;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    m.r.ibus_ma = 1000;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.v.cur_adp_volt == 8600, "after a down, up waits 2 s");
    sim_after(&m, 600);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8800, "... and steps at 2 s");
}

enum { D_CUR, D_VBUS, D_IBUS, D_POWER, D_IBAT, D_VBAT };

/* One leased round at 8800 (session base `base_mv`) with one down cause; returns the reason. */
static int down_round(struct sim *m, int base_mv, int cause)
{
    sim_prime(m, base_mv, 8800);
    m->lease.limits.pmax_mw = 22000;
    if (cause == D_CUR)
        m->lease.limits.vmax_mv = 8700;
    else if (cause == D_VBUS)
        m->r.vbus_mv = 9201;      /* > vmax 9000 + 200 */
    else if (cause == D_IBUS)
        m->r.ibus_ma = 2401;      /* > 2300 + 100 */
    else if (cause == D_POWER) {
        m->lease.limits.pmax_mw = 20000;
        m->r.ibus_ma = 2300;      /* 8700 x 2300 = 20.01 W, IBUS under cap + 100 */
    } else if (cause == D_IBAT)
        m->r.ibat_ma = 5001;
    else
        m->r.vbat_mv = 4450;      /* fv 4480 - 30 */
    sim_round(m);
    return m->plan.reason;
}

/* 0.2.2: a down cause with nothing to step down (not raised) reports the hold of the same limit. */
static void test_unraised_down(void)
{
    static const struct {
        int cause, down, hold;
        const char *raised, *unraised;
    } cases[] = {
        { D_CUR, OUC_QC3B_R_DOWN_BUS, OUC_QC3B_R_HOLD_VMAX, "raised, cur > vmax: down 9", "at base, cur > vmax: 14" },
        { D_VBUS, OUC_QC3B_R_DOWN_BUS, OUC_QC3B_R_HOLD_VMAX, "raised, VBUS > vmax + 200: down 9",
          "at base, VBUS > vmax + 200: 14" },
        { D_IBUS, OUC_QC3B_R_DOWN_BUS, OUC_QC3B_R_HOLD_IBUS, "raised, IBUS over: down 9", "at base, IBUS over: 15" },
        { D_POWER, OUC_QC3B_R_DOWN_BUS, OUC_QC3B_R_HOLD_POWER, "raised, power over: down 9",
          "at base, power over: 16" },
        { D_IBAT, OUC_QC3B_R_DOWN_BATT, OUC_QC3B_R_HOLD_IBAT, "raised, IBAT over: down 10", "at base, IBAT over: 17" },
        { D_VBAT, OUC_QC3B_R_DOWN_BATT, OUC_QC3B_R_HOLD_VBAT, "raised, VBAT at fv - 30: down 10",
          "at base, VBAT at fv - 30: 18" },
    };
    struct sim m;
    unsigned int i;

    for (i = 0; i < sizeof(cases) / sizeof(cases[0]); ++i) {
        EXPECT(down_round(&m, 8400, cases[i].cause) == cases[i].down && m.v.cur_adp_volt == 8600 &&
                   m.set_volt_calls == 1 && m.plan.target_mv == 8600 && m.last_request_mv == 8401,
               cases[i].raised);
        EXPECT(down_round(&m, 8800, cases[i].cause) == cases[i].hold && !m.plan.target_mv && !m.set_volt_calls &&
                   m.v.cur_adp_volt == 8800,
               cases[i].unraised);
    }

    /* Field case (0.2.1 run 2): stock record 2 x 4.41 V + 300 = 9126 above the lease vmax 9000. */
    sim_init(&m, 9126);
    m.v.fv_mv = 4500;
    m.r.vbus_mv = 8930;
    m.r.vbat_mv = 4406;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.plan.target_mv && !m.set_volt_calls && m.s.base_mv == 9126 &&
               m.v.cur_adp_volt == 9126,
           "field case: cur = base 9126 > vmax 9000, good readings: 14, no step (0.2.1 said 12)");
    m.r.ibus_ma = 700;
    m.r.ibat_ma = 1200;
    m.r.vbat_mv = 4438;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.set_volt_calls, "... stays 14 as IBUS and IBAT fall");
    m.readings_ok = 0;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.set_volt_calls, "... and without readings");

    sim_init(&m, 9126);
    m.lease.limits.vmax_mv = 9500;
    m.v.fv_mv = 4500;
    m.r.vbus_mv = 8930;
    m.r.vbat_mv = 4406;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9326 && m.set_volt_calls == 1,
           "same with vmax 9500: up to 9326 ((8930 + 200) x 2100 <= 19.5 W, IBAT 4100 < 5000, VBAT 4406 < 4420)");

    /* Raised above a base over vmax: walks back as 12, then holds as 14 at base. */
    sim_prime(&m, 9126, 9326);
    m.v.fv_mv = 4500;
    m.r.vbat_mv = 4406;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 9126 && m.set_volt_calls == 1,
           "raised 9326 over base 9126 > vmax 9000: back to base (12)");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && m.v.cur_adp_volt == 9126 && m.set_volt_calls == 1,
           "at base: 14");
}

static void test_return(void)
{
    struct sim m;
    unsigned int elapsed = 0;

    /* 0.2.4: after an up step of ours the lease end exits instead (test_lease_end). */
    sim_init(&m, 8400);
    sim_round(&m);
    m.lease.active = 0;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_EXITED && m.trigger == OUC_QC3B_TRIG_LEASE && m.v.cur_adp_volt == 8600 &&
               m.set_volt_calls == 1,
           "lease gone right after an up step: safe exit, no return step");

    /* Untainted (a record stock moved above the base): the walk back is unchanged. */
    sim_prime(&m, 8400, 8600);
    m.lease.active = 0;
    m.readings_ok = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8400 && !m.exits && !m.ret,
           "untainted, lease gone: steps back to base, readings or not (reason 12), no exit");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_NO_LEASE && m.v.cur_adp_volt == 8400 && m.set_volt_calls == 1 &&
               !m.readings_taken,
           "at base: reason 1, no readings, no further steps");
    EXPECT(!ouc_qc3b_active(&m.s, m.now), "status ACTIVE clears at base");

    sim_prime(&m, 8400, 9000);
    m.lease.active = 0;
    sim_round(&m);
    EXPECT(m.v.cur_adp_volt == 8800 && m.plan.reason == OUC_QC3B_R_RETURN && m.plan.request_mv == 8601 &&
               m.last_request_mv == 8601,
           "return from 9000: record 8800, request 8601");
    sim_after(&m, 700);
    EXPECT(m.v.cur_adp_volt == 8800 && m.plan.reason == OUC_QC3B_R_INTERVAL, "return keeps a round between steps");
    sim_after(&m, 700);
    EXPECT(m.v.cur_adp_volt == 8600, "return: 8600 (no 2 s interval)");
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.v.cur_adp_volt == 8400 && m.plan.reason == OUC_QC3B_R_RETURN, "return: 8400 = base");
    sim_after(&m, 700);
    EXPECT(m.set_volt_calls == 3 && m.plan.reason == OUC_QC3B_R_NO_LEASE, "three return steps in total");

    sim_prime(&m, 8400, 8600);
    m.lease.active = 0;
    m.lease.limits.vmax_mv = 0;
    sim_round(&m);
    EXPECT(m.v.cur_adp_volt == 8400, "return works with the lease limits cleared");

    /* I4: unload waits up to 12 s; the largest raise (base 8000, 9400) walks back well inside it. */
    sim_prime(&m, 8000, 9400);
    m.lease.active = 0;
    m.ibus_per_step_ma = 0;
    sim_round(&m);
    while (ouc_qc3b_active(&m.s, m.now) && elapsed < 20000) {
        sim_after(&m, 700);
        elapsed += 700;
    }
    EXPECT(m.v.cur_adp_volt == 8000 && m.set_volt_calls == 7 && elapsed <= OUC_QC3B_EXIT_WAIT_MS,
           "7 return steps from 9400 to 8000 inside the 12 s unload wait");
    EXPECT(!ouc_qc3b_drain_wait(&m.s, &m.g, m.now), "at base: unload stops waiting");
    sim_prime(&m, 8400, 9000);
    m.lease.active = 0;
    sim_round(&m);
    EXPECT(ouc_qc3b_drain_wait(&m.s, &m.g, m.now + MS(2000)), "raised, rounds coming: unload waits");
    EXPECT(!ouc_qc3b_drain_wait(&m.s, &m.g, m.now + MS(2001)) && ouc_qc3b_active(&m.s, m.now + MS(2001)),
           "no round for 2 s (unplugged, stopped): unload stops waiting");
}

static void test_read_failures(void)
{
    struct sim m;

    /* M2: two failed reading rounds in a row while above base start the walk back. */
    sim_prime(&m, 8400, 8800);
    m.readings_ok = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && !m.set_volt_calls && m.s.read_fails == 1,
           "one failed reading: reason 7, no step");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8600 && m.s.read_fails == 2,
           "two in a row above base: walk back (reason 12)");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.v.cur_adp_volt == 8600, "walk back keeps a round between");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8400, "walk back reaches base");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && m.set_volt_calls == 2, "at base: reason 7, no step");
    m.readings_ok = 1;
    sim_after(&m, 700);
    EXPECT(m.s.read_fails == 0 && m.plan.reason != OUC_QC3B_R_READ_FAILED, "readings back: normal decisions");

    sim_init(&m, 8400);
    m.readings_ok = 0;
    sim_round(&m);
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && !m.set_volt_calls && m.s.read_fails == 3,
           "failing at base: never steps");
}

static void test_sessions(void)
{
    struct sim m;

    sim_init(&m, 8400);
    sim_round(&m);
    m.v.cur_adp_volt = 9000; /* stock stopped (9 V) between calls */
    sim_after(&m, 700);
    EXPECT(m.s.base_mv == 9000 && m.plan.reason != OUC_QC3B_R_INTERVAL && !m.s.verify,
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
    EXPECT(!ouc_qc3b_active(&m.s, m.now) && ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(0, 0, 0, OUC_QC3B_R_NOT_QC3B),
           "type change: base cleared, report shows reason 2 without readings");
}

static void test_report(void)
{
    struct sim m;

    /* M8: VBUS / IBUS only from the last round's readings, at most 3 s old. */
    sim_init(&m, 8400);
    sim_round(&m);
    EXPECT(ouc_qc3b_report(&m.s, m.now + MS(3000)) == ouc_qc3b_info(200, 8300, 1000, OUC_QC3B_R_UP),
           "readings shown for 3 s");
    EXPECT(ouc_qc3b_report(&m.s, m.now + MS(3001)) == ouc_qc3b_info(200, 0, 0, OUC_QC3B_R_UP),
           "older readings read as 0, the rest stays");
    sim_after(&m, 700);
    EXPECT(ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(200, 8500, 1400, OUC_QC3B_R_HOLD_POWER),
           "each reading round refreshes them (gain 900: 8700 x 2300 > 19.5 W holds)");
    m.stock_delta_mv = 200;
    sim_after(&m, 700);
    EXPECT(m.readings_taken && ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(400, 8500, 1400, OUC_QC3B_R_STOCK_STEPPED),
           "a tainted plug reads in every round, stock stepping too");
    m.stock_delta_mv = 0;
    m.readings_ok = 0;
    sim_after(&m, 700);
    EXPECT(m.readings_taken && ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(400, 0, 0, OUC_QC3B_R_READ_FAILED),
           "a failed reading shows 0");
    sim_prime(&m, 8400, 8600);
    m.stock_delta_mv = 200;
    sim_round(&m);
    EXPECT(!m.readings_taken && ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(400, 0, 0, OUC_QC3B_R_STOCK_STEPPED),
           "an untainted round without readings shows 0");
}

static void test_gain(void)
{
    struct sim m;

    EXPECT(OUC_QC3B_GAIN_INIT_MA == 1100 && OUC_QC3B_GAIN_MIN_MA == 900 && OUC_QC3B_GAIN_MAX_MA == 1500,
           "gain: 1100 at session start, learned within 900..1500");
    sim_init(&m, 8400);
    EXPECT(m.s.gain_ma == 1100, "gain: a new session expects 1100");
    m.ibus_per_step_ma = 0;
    sim_round(&m);
    m.r.ibus_ma = 1100;
    sim_after(&m, 700);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_MIN_MA, "small IBUS rise: gain clamps to 900");
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 1999;
    sim_after(&m, 700);
    EXPECT(m.s.gain_ma == 999, "IBUS +999: gain 999");
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 700;
    sim_after(&m, 700);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_MIN_MA, "IBUS fell: gain clamps to 900");
    sim_init(&m, 8400);
    sim_round(&m);
    m.r.ibus_ma = 2900;
    sim_after(&m, 700);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_MAX_MA && m.plan.reason == OUC_QC3B_R_INTERVAL,
           "big IBUS rise: gain clamps to 1500");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8400, "... and the overshoot steps down");

    sim_init(&m, 8400);
    sim_round(&m);
    m.readings_ok = 0;
    sim_after(&m, 700);
    EXPECT(m.s.verify, "a failed reading keeps the step check pending");
    m.readings_ok = 1;
    sim_after(&m, 700);
    EXPECT(!m.s.verify && m.s.gain_ma == 900 && m.s.no_follow == 0, "the next good reading checks it");

    sim_prime(&m, 8400, 8600);
    m.s.gain_ma = 0;
    sim_round(&m);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_INIT_MA && m.plan.reason == OUC_QC3B_R_UP,
           "an invalid gain falls back to 1100");
    sim_prime(&m, 8400, 8600);
    m.s.gain_ma = 1501;
    sim_round(&m);
    EXPECT(m.s.gain_ma == OUC_QC3B_GAIN_INIT_MA, "a gain above 1500 falls back to 1100");

    sim_init(&m, 8400);
    m.set_volt_ok = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_READ_FAILED && m.v.cur_adp_volt == 8400 && m.s.expect_mv == 8400 &&
               !m.s.verify && m.s.last_step_ns == T0 && m.set_volt_calls == 1,
           "set_volt failure: reason 7, cur_adp_volt untouched, nothing to check, interval restarts");
    m.set_volt_ok = 1;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.set_volt_calls == 1, "no retry in the next round");
}

static void test_follow(void)
{
    struct sim m;

    /* M1: an adapter that ignores the requests; VBUS stays put after our steps. */
    sim_init(&m, 8400);
    m.follow = 0;
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 8400 && m.s.expect_mv == 8400 &&
               m.record_writes == 1 && m.s.no_follow == 1 && m.set_volt_calls == 1 && !ouc_qc3b_active(&m.s, m.now),
           "unfollowed up step: record rolled back to 8400, reason 13, counted");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.v.cur_adp_volt == 8400, "then the usual 2 s wait");
    sim_after(&m, 600);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8600 && m.set_volt_calls == 2,
           "one unfollowed step does not stop up");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 8400 && m.s.no_follow == 2,
           "second unfollowed step rolled back too");
    sim_after(&m, 1400);
    sim_after(&m, 2000);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_NO_FOLLOW && m.set_volt_calls == 2, "two in a row: no more up steps");

    sim_prime(&m, 8400, 8800);
    m.s.no_follow = 2;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "down steps still work");

    sim_prime(&m, 8400, 8600);
    m.s.no_follow = 1;
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.s.no_follow == 0 && m.v.cur_adp_volt == 8800, "a followed up step clears the count");

    /* An unfollowed down step: the record goes back up, never above the record before it. */
    sim_prime(&m, 8400, 8800);
    m.follow = 0;
    m.r.vbus_mv = 8790;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.v.cur_adp_volt == 8600 && m.set_volt_calls == 1, "down step to 8600");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 8800 && m.s.no_follow == 0 &&
               m.s.down_fails == 1 && m.set_volt_calls == 1,
           "VBUS still 8790: record back to 8800, no step on top (even with IBUS over), no_follow untouched");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.set_volt_calls == 2 && m.s.down_fails == 1 && !m.s.released,
           "next round steps down again (one down left above its target)");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_RELEASED && m.v.cur_adp_volt == 8800 && m.s.down_fails == 2 &&
               m.s.released && m.set_volt_calls == 2,
           "second unfollowed down: released (reason 21), record back to 8800, no step");

    sim_init(&m, 8400);
    m.follow = 0;
    sim_round(&m);
    m.r.vbus_mv = 8399;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.s.no_follow == 1, "VBUS +99 mV: not followed");
    sim_init(&m, 8400);
    m.follow = 0;
    sim_round(&m);
    m.r.vbus_mv = 8400;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && m.s.no_follow == 0 && m.v.cur_adp_volt == 8600,
           "VBUS +100 mV: followed");

    EXPECT(ouc_qc3b_grid(8500, 8800, 8000) == 8400 && ouc_qc3b_grid(8550, 8800, 8000) == 8600 &&
               ouc_qc3b_grid(8701, 8800, 8000) == 8800,
           "rollback grid: nearest 200 mV value");
    EXPECT(ouc_qc3b_grid(8700, 8800, 8000) == 8600, "rollback grid: a tie goes down");
    EXPECT(ouc_qc3b_grid(9000, 8800, 8000) == 8800, "rollback grid: never above the record before the step");
    EXPECT(ouc_qc3b_grid(7000, 8800, 8400) == 8400 && ouc_qc3b_grid(3000, 5400, 0) == 5000,
           "rollback grid: never below base or 5000");
    EXPECT(ouc_qc3b_record_safe(8600, 8400) && ouc_qc3b_record_safe(8600, 8800) &&
               !ouc_qc3b_record_safe(8600, 8801) && !ouc_qc3b_record_safe(5200, 4800) &&
               !ouc_qc3b_record_safe(9400, 9600),
           "record write check: 5000..9500, at most one step above cur");
}

enum { H_VMAX = 1, H_IBUS = 2, H_POWER = 4, H_IBAT = 8, H_VBAT = 16, H_NO_FOLLOW = 32, H_ALL = 63 };

/*
 * One leased round at 8600 (base 8400) with room for an up step everywhere
 * except the given hold terms, nothing over a down limit. Returns the
 * reason, or -1 if it stepped.
 */
static int hold_round(unsigned int terms)
{
    struct sim m;

    sim_prime(&m, 8400, terms & H_VMAX ? 8920 : 8600); /* 8920: under 100 mV to vmax 9000 */
    m.lease.limits.pmax_mw = terms & H_POWER ? 15000 : 22000;
    if (terms & H_IBUS)
        m.r.ibus_ma = 1600;        /* 1600 + 1100 > 2300 */
    if (terms & H_IBAT)
        m.r.ibat_vote_ma = 3000;   /* 1900 + 2 x 1100 >= 3000 */
    if (terms & H_VBAT)
        m.r.vbat_mv = 4400;        /* >= 4480 - 0 - 80, under the 4450 down gate */
    if (terms & H_NO_FOLLOW)
        m.s.no_follow = 2;
    sim_round(&m);
    return m.set_volt_calls ? -1 : m.plan.reason;
}

static void test_hold_reasons(void)
{
    unsigned int terms;
    int wrong = 0, eleven = 0;

    EXPECT(hold_round(0) == -1, "hold cases: with room everywhere the round steps up");
    EXPECT(hold_round(H_VMAX) == OUC_QC3B_R_HOLD_VMAX, "under 100 mV to vmax: reason 14");
    EXPECT(hold_round(H_IBUS) == OUC_QC3B_R_HOLD_IBUS, "IBUS + gain > cap: reason 15");
    EXPECT(hold_round(H_POWER) == OUC_QC3B_R_HOLD_POWER, "(VBUS + 200) x (IBUS + gain) > pmax - 500 mW: reason 16");
    EXPECT(hold_round(H_IBAT) == OUC_QC3B_R_HOLD_IBAT, "IBAT + 2 gain >= IBAT cap: reason 17");
    EXPECT(hold_round(H_VBAT) == OUC_QC3B_R_HOLD_VBAT, "VBAT >= fv - delta_fv - 80: reason 18");
    EXPECT(hold_round(H_NO_FOLLOW) == OUC_QC3B_R_HOLD_NO_FOLLOW, "two unfollowed steps: reason 19");

    EXPECT(hold_round(H_VMAX | H_IBUS) == OUC_QC3B_R_HOLD_VMAX, "vmax and IBUS: vmax first");
    EXPECT(hold_round(H_IBUS | H_POWER) == OUC_QC3B_R_HOLD_IBUS, "IBUS and power: IBUS first");
    EXPECT(hold_round(H_POWER | H_IBAT) == OUC_QC3B_R_HOLD_POWER, "power and IBAT: power first");
    EXPECT(hold_round(H_IBAT | H_VBAT) == OUC_QC3B_R_HOLD_IBAT, "IBAT and VBAT: IBAT first");
    EXPECT(hold_round(H_VBAT | H_NO_FOLLOW) == OUC_QC3B_R_HOLD_VBAT, "VBAT and no-follow: VBAT first");
    EXPECT(hold_round(H_VMAX | H_NO_FOLLOW) == OUC_QC3B_R_HOLD_VMAX, "no-follow is checked last");
    EXPECT(hold_round(H_ALL) == OUC_QC3B_R_HOLD_VMAX, "all six: vmax");

    for (terms = 1; terms <= H_ALL; ++terms) {
        int reason = hold_round(terms);

        if (reason != OUC_QC3B_R_HOLD_VMAX + __builtin_ctz(terms))
            ++wrong;
        if (reason == OUC_QC3B_R_HOLD)
            ++eleven;
    }
    EXPECT(wrong == 0, "all 63 combinations report their first term");
    EXPECT(eleven == 0, "reason 11 is no longer emitted");
}

static void test_diag_log(void)
{
    struct ouc_qc3b_log g;
    struct ouc_qc3b_observed o;
    struct ouc_qc3b_diag d;
    struct sim m;

    sim_init(&m, 8400);
    ouc_qc3b_observe(&m.v, 8400, 0, T0, &o);
    ouc_qc3b_log_init(&g);
    EXPECT(ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_HOLD_VMAX, 1), "log: first QC3 B round prints");
    o.now_ns = T0 + MS(700);
    EXPECT(!ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_HOLD_VMAX, 1), "log: same reason, no print");
    o.now_ns = T0 + MS(1999);
    EXPECT(!ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_INTERVAL, 1), "log: a change within 2 s waits");
    o.now_ns = T0 + MS(2000);
    EXPECT(ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_INTERVAL, 1), "log: ... and prints 2 s after the last line");
    o.now_ns = T0 + MS(31999);
    EXPECT(!ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_INTERVAL, 1), "log: no heartbeat before 30 s");
    o.now_ns = T0 + MS(32000);
    EXPECT(ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_INTERVAL, 1), "log: 30 s heartbeat while leased or above base");
    o.now_ns = T0 + MS(62000);
    EXPECT(!ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_INTERVAL, 0), "log: no heartbeat when idle");
    EXPECT(ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_NO_LEASE, 0), "log: a change prints when idle too");
    o.now_ns = T0 + MS(70000);
    o.witness_ok = 0;
    EXPECT(!ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_SIGNATURE, 1) && g.reason == OUC_QC3B_R_NO_LEASE,
           "log: nothing while the witnesses fail");
    ouc_qc3b_unseen(T0 + MS(80000), &o);
    EXPECT(!ouc_qc3b_log_due(&g, &o, OUC_QC3B_R_SIGNATURE, 1), "log: nothing without QC3 B");

    sim_prime(&m, 8400, 8600);
    m.r.ibat_vote_ma = 3000;
    m.v.temp_max_cur = 2800;
    m.s.no_follow = 1;
    m.s.read_fails = 1;
    ouc_qc3b_observe(&m.v, 8600, 0, T0, &o);
    ouc_qc3b_diag_fill(&m.s, &o, &m.lease, &m.r, OUC_QC3B_R_HOLD_IBAT, &d);
    EXPECT(d.reason == 17 && d.cur_mv == 8600 && d.base_mv == 8400 && d.vmax_mv == 9000 && d.vbus_mv == 8500 &&
               d.ibus_ma == 1000 && d.ibat_ma == 1900 && d.vote_ma == 3000 && d.temp_max_cur_ma == 2800 &&
               d.ibat_cap_ma == 2800 && d.vbat_mv == 4000 && d.fv_mv == 4480 && d.delta_fv_mv == 0 &&
               d.gain_ma == 1100 && d.no_follow == 1 && d.read_fails == 1 && d.soc_pct == 50,
           "diag line fields, cap = min(5000, vote, temp_max_cur)");
    m.lease.active = 0;
    ouc_qc3b_diag_fill(&m.s, &o, &m.lease, &m.r, OUC_QC3B_R_RETURN, &d);
    EXPECT(d.vmax_mv == 9500, "diag vmax without a lease: 9500");
}

/* Stale stock record (2 VBAT + delta_volt at open path) well above the measured VBUS. */
static void sim_stale(struct sim *m, int cur_mv, int vbus_mv)
{
    sim_init(m, cur_mv);
    m->r.vbus_mv = vbus_mv;
    m->r.ibus_ma = 300;
    m->r.ibat_ma = 400;
    m->r.vbat_mv = 4262;
}

/* 0.2.3: a stale high stock record is never moved without a request (0.2.1-0.2.2 re-anchored it, reason 20). */
static void test_no_reanchor(void)
{
    struct sim m;
    int i, twenty = 0;

    sim_stale(&m, 9000, 8550);
    sim_round(&m);
    for (i = 0; i < 6; ++i) {
        sim_after(&m, 700);
        twenty += m.plan.reason == OUC_QC3B_R_RE_ANCHORED;
    }
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && m.v.cur_adp_volt == 9000 && m.s.base_mv == 9000 &&
               !m.record_writes && !m.set_volt_calls && !twenty,
           "stale record 9000 at vmax 9000, VBUS 8550: holds 14, the record is never moved");
    sim_stale(&m, 9000, 8550);
    m.lease.limits.vmax_mv = 9500;
    sim_round(&m);
    for (i = 0; i < 6; ++i) {
        sim_after(&m, 700);
        twenty += m.plan.reason == OUC_QC3B_R_RE_ANCHORED;
    }
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 9000 && !m.record_writes &&
               !m.set_volt_calls && !twenty,
           "same with vmax 9500: VBUS 450 mV under the record, reason 13, no up step, no record move");
    sim_stale(&m, 9000, 8701);
    m.lease.limits.vmax_mv = 9500;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9200 && m.last_request_mv == 9200,
           "VBUS 299 mV under the record: the match rule lets the up step through");
}

/* 0.2.3: an unfollowed short up step onto vmax marks the session at top (14), not no_follow (19). */
static void test_at_top(void)
{
    struct sim m;
    int i, other = 0;

    sim_init(&m, 8820);
    m.follow = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000 && m.last_request_mv == 9000,
           "at top: short step 8820 -> vmax 9000 (180 mV)");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 8820 && m.record_writes == 1 &&
               m.s.at_top && m.s.no_follow == 0,
           "at top: not followed, record back to 8820, at top, no_follow unchanged");
    for (i = 0; i < 10; ++i) {
        sim_after(&m, 700);
        other += m.plan.reason != OUC_QC3B_R_HOLD_VMAX;
    }
    EXPECT(!other && m.set_volt_calls == 1 && m.s.no_follow == 0,
           "at top: reason 14 every round after, no further up step, never 19");

    sim_init(&m, 8820);
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.s.at_top && m.v.cur_adp_volt == 9000,
           "at top: a followed short step is not at top (14 from the 100 mV rule)");
    sim_init(&m, 8400);
    m.follow = 0;
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.s.no_follow == 1 && !m.s.at_top, "at top: an unfollowed full step still counts into no_follow");

    sim_prime(&m, 8400, 8600);
    m.s.at_top = 1;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !m.set_volt_calls,
           "at top: holds 14 before every other check, room or not");
    sim_prime(&m, 8400, 8600);
    m.s.at_top = 1;
    m.r.ibus_ma = 1600;
    m.r.vbat_mv = 4400;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX, "at top: 14 even with IBUS and VBAT holds");
    sim_prime(&m, 8400, 8800);
    m.s.at_top = 1;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "at top: down steps still work");
    sim_prime(&m, 8400, 8600);
    m.s.at_top = 1;
    sim_after(&m, 10001);
    EXPECT(!m.s.at_top && m.plan.reason == OUC_QC3B_R_UP, "at top: a session reset clears it");
}

/* 0.2.3: only up steps count into no_follow. */
static void test_no_follow_up_only(void)
{
    struct sim m;

    sim_prime(&m, 8400, 8800);
    m.follow = 0;
    m.r.vbus_mv = 8790;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 8800 && m.s.no_follow == 0 &&
               m.s.down_fails == 1,
           "unfollowed down: rolled back, down_fails 1, no_follow 0");
    m.r.ibus_ma = 1000;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9000, "then a full up step");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 8800 && m.s.no_follow == 1 &&
               m.s.down_fails == 1,
           "unfollowed up after an unfollowed down: no_follow 1, not 2");
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.s.no_follow == 1, "... so up tries again (0.2.2 rules: 19)");

    sim_prime(&m, 8400, 8800);
    m.s.no_follow = 1;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.s.no_follow == 1 && m.s.down_fails == 0 && m.v.cur_adp_volt == 8600,
           "a followed down does not clear no_follow");
}

/* ADSP model walks from a stock record to vmax 9500: 14 at the top, never a permanent 19. */
static void test_adsp_walk(void)
{
    static const struct {
        int base, t, top, t_top, calls, at_top;
        const char *what;
    } cases[] = {
        /* field run 3: 9432 -> 9500 is 68 mV, under the 100 mV minimum: never attempted */
        { 8432, 8400, 9432, 9400, 5, 0, "walk 8432 (T 8400): up to 9432, then 14 without a short step" },
        /* 9400 -> 9500 requested from T 9368: no pulse, at top */
        { 8400, 8368, 9400, 9368, 6, 1, "walk 8400 (T 8368): short step 9500 sends no pulse, at top, 14" },
        /* 9400 -> 9500 requested from T 9250: one pulse, T 9450 */
        { 8400, 8250, 9500, 9450, 6, 0, "walk 8400 (T 8250): short step 9500 pulses, T 9450, 14 at vmax" },
    };
    struct sim m;
    unsigned int c;
    int i;

    for (c = 0; c < sizeof(cases) / sizeof(cases[0]); ++c) {
        int nineteen = 0;

        sim_init(&m, cases[c].base);
        m.adsp = 1;
        m.adsp_mv = cases[c].t;
        m.lease.limits.vmax_mv = 9500;
        m.lease.limits.pmax_mw = 22000;
        m.r.vbus_mv = cases[c].t + 68; /* VBUS reads T + 68 as on device */
        m.r.ibus_ma = 500;
        m.ibus_per_step_ma = 100;
        sim_round(&m);
        for (i = 0; i < 40; ++i) {
            sim_after(&m, 700);
            nineteen += m.plan.reason == OUC_QC3B_R_HOLD_NO_FOLLOW;
        }
        EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && !nineteen && m.s.no_follow == 0 &&
                   m.v.cur_adp_volt == cases[c].top && m.adsp_mv == cases[c].t_top && m.adsp_mv <= 9500 &&
                   m.set_volt_calls == cases[c].calls && m.s.at_top == cases[c].at_top &&
                   adsp_tracks(m.adsp_mv, m.v.cur_adp_volt),
               cases[c].what);
    }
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
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 9500, "vmax 12000 is 9500: a 100 mV last step");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && m.v.cur_adp_volt == 9500 && m.set_volt_calls == 1,
           "VBUS never above 9500");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.vmax_mv = 12000;
    m.r.vbus_mv = 9701;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8800, "measured VBUS over 9700: down");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.ibus_ma = 4000;
    m.lease.limits.pmax_mw = 22000;
    m.r.vbus_mv = 8000; /* 8000 x 2601 = 20.8 W, under the power cap */
    m.r.ibus_ma = 2601;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS, "IBUS cap never above 2500 (2601 > 2500 + 100)");
    sim_prime(&m, 8400, 9000);
    m.lease.limits.vmax_mv = 9500; /* room above 9000, so IBUS is the first limit */
    m.lease.limits.ibus_ma = 4000;
    m.lease.limits.pmax_mw = 22000;
    m.r.vbus_mv = 8000;
    m.r.ibus_ma = 2600;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS && !m.set_volt_calls, "IBUS 2600 with a 4000 lease: hold, no up");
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
    EXPECT(ouc_qc3b_target_safe(8820, 9000, 9000), "safe: shortened up step onto vmax");
    EXPECT(!ouc_qc3b_target_safe(8820, 9020, 9000), "unsafe: a full step past vmax");
    EXPECT(!ouc_qc3b_target_safe(8400, 8800, 9500), "unsafe: two steps at once");
    EXPECT(!ouc_qc3b_target_safe(9400, 9600, 12000), "unsafe: above 9500");
    EXPECT(!ouc_qc3b_target_safe(9300, 9500, 9000), "unsafe: up past vmax");
    EXPECT(!ouc_qc3b_target_safe(8400, 8600, 0), "unsafe: up without a lease");
    EXPECT(!ouc_qc3b_target_safe(5100, 4900, 9000), "unsafe: below 5000");
    EXPECT(!ouc_qc3b_target_safe(8400, 8400, 9000), "unsafe: no change");

    EXPECT(ouc_qc3b_request_safe(8400, 8600, 8600, 9000) && !ouc_qc3b_request_safe(8400, 8600, 8599, 9000) &&
               !ouc_qc3b_request_safe(8400, 8600, 8601, 9000) && !ouc_qc3b_request_safe(8400, 8600, 8401, 9000),
           "request check: an up step requests exactly its target");
    EXPECT(ouc_qc3b_request_safe(8800, 8600, 8401, 9000) && ouc_qc3b_request_safe(8800, 8600, 8600, 0) &&
               ouc_qc3b_request_safe(8800, 8600, 8500, 0),
           "request check: a down step requests within [target - 199, target]");
    EXPECT(!ouc_qc3b_request_safe(8800, 8600, 8400, 9000) && !ouc_qc3b_request_safe(8800, 8600, 8601, 9000),
           "request check: a down request below target - 199 or above the target is refused");
    EXPECT(ouc_qc3b_request_safe(5200, 5000, 5000, 0) && !ouc_qc3b_request_safe(5200, 5000, 4999, 0) &&
               ouc_qc3b_request_safe(5300, 5100, 5000, 0) && !ouc_qc3b_request_safe(5300, 5100, 4901, 0),
           "request check: never below 5000");
    EXPECT(!ouc_qc3b_request_safe(8400, 8800, 8800, 9500) && !ouc_qc3b_request_safe(9300, 9500, 9500, 9000) &&
               !ouc_qc3b_request_safe(8400, 8400, 8400, 9000) && !ouc_qc3b_request_safe(8800, 8400, 8201, 9000),
           "request check: refuses whatever the target check refuses");
}

/* The ADSP truncation model against the requests ouc_qc3b_request() makes. */
static void test_adsp_model(void)
{
    static const int records[] = { 5400, 8264, 8432, 8632, 8800, 9100, 9300 };
    unsigned int i;
    int t, up_bad = 0, down_bad = 0, old_down_moved = 0, short_bad = 0, short_pulses = 0;

    EXPECT(ouc_qc3b_request(8432, 8632) == 8632 && ouc_qc3b_request(9326, 9500) == 9500,
           "request: an up step (shortened too) requests its target");
    EXPECT(ouc_qc3b_request(8632, 8432) == 8233 && ouc_qc3b_request(8600, 8500) == 8301 &&
               ouc_qc3b_request(5200, 5000) == 5000 && ouc_qc3b_request(5300, 5100) == 5000,
           "request: a down step requests target - 199, never below 5000");

    /* Field run 3: stock record 8432, T 8400. */
    t = 8400;
    EXPECT(adsp_request(&t, ouc_qc3b_request(8432, 8632)) == 1 && t == 8600, "field: up 8432 -> 8632, T 8600");
    EXPECT(adsp_request(&t, ouc_qc3b_request(8632, 8432)) == -1 && t == 8400, "field: down 8632 -> 8432, T 8400");
    EXPECT(adsp_request(&t, ouc_qc3b_request(8432, 8632)) == 1 && t == 8600, "field: up again, T 8600");
    EXPECT(adsp_request(&t, ouc_qc3b_request(8632, 8432)) == -1 && t == 8400, "field: down again, T 8400");
    t = 8600;
    EXPECT(adsp_request(&t, 8432) == 0 && t == 8600, "0.2.2 requested the target 8432 from T 8600: no pulse");

    /* Every T the invariant allows: up and down give exactly one pulse and keep the invariant. */
    for (i = 0; i < sizeof(records) / sizeof(records[0]); ++i) {
        int r = records[i], t0;

        for (t0 = r - OUC_QC3B_STEP_MV + 1; t0 <= r; ++t0) {
            t = t0;
            if (adsp_request(&t, ouc_qc3b_request(r, r + OUC_QC3B_STEP_MV)) != 1 ||
                !adsp_tracks(t, r + OUC_QC3B_STEP_MV))
                ++up_bad;
            t = t0;
            if (adsp_request(&t, ouc_qc3b_request(r, r - OUC_QC3B_STEP_MV)) != -1 ||
                !adsp_tracks(t, r - OUC_QC3B_STEP_MV))
                ++down_bad;
            t = t0;
            if (adsp_request(&t, r - OUC_QC3B_STEP_MV) != 0)
                ++old_down_moved;
        }
    }
    EXPECT(up_bad == 0, "every T in (R - 200, R]: up to R + 200 is one pulse, T in (R, R + 200]");
    EXPECT(down_bad == 0, "every T in (R - 200, R]: down requesting R - 399 is one pulse, T in (R - 400, R - 200]");
    EXPECT(old_down_moved == (int)(sizeof(records) / sizeof(records[0])),
           "requesting the down target itself moves only when T == R");
    t = 8432;
    EXPECT(adsp_request(&t, ouc_qc3b_request(8432, 8632)) == 1 && t == 8632 &&
               adsp_request(&t, ouc_qc3b_request(8632, 8432)) == -1 && t == 8432,
           "boundary T == R: up and down one pulse each");
    t = 8432 - 199;
    EXPECT(adsp_request(&t, ouc_qc3b_request(8432, 8632)) == 1 && t == 8433 &&
               adsp_request(&t, ouc_qc3b_request(8632, 8432)) == -1 && t == 8233,
           "boundary T == R - 199: up and down one pulse each");

    /* Shortened up 9326 -> vmax 9500, then down to the base 9326: T never above 9500. */
    for (t = 9326 - OUC_QC3B_STEP_MV + 1; t <= 9326; ++t) {
        int tt = t, pulses = adsp_request(&tt, ouc_qc3b_request(9326, 9500));

        if (tt > 9500 || pulses < 0 || pulses > 1 || !adsp_tracks(tt, 9500))
            ++short_bad;
        short_pulses += pulses;
        /* Followed: the record is 9500 and the next down goes back to the base. */
        if (pulses == 1 && (adsp_request(&tt, ouc_qc3b_request(9500, 9326)) != -1 || !adsp_tracks(tt, 9326)))
            ++short_bad;
        /* Not followed: the KPM rolls the record back to 9326, which T still tracks. */
        if (pulses == 0 && !adsp_tracks(tt, 9326))
            ++short_bad;
    }
    EXPECT(short_bad == 0, "shortened up to vmax 9500 from 9326: 0 or 1 pulse, T <= 9500, the base down tracks");
    EXPECT(short_pulses == 174, "... one pulse exactly for T <= 9300 (174 of 200 values)");
}

/* Field run 3 replayed against the ADSP model: up and down alternate and every down moves VBUS. */
static void test_adsp_sim(void)
{
    struct sim m;

    sim_init(&m, 8432);
    m.adsp = 1;
    m.adsp_mv = 8400;
    m.lease.limits.vmax_mv = 9500;
    m.r.vbus_mv = 8468;            /* VBUS reads T + 68 */
    m.r.ibus_ma = 1000;
    m.ibus_per_step_ma = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.last_request_mv == 8632 && m.adsp_mv == 8600 &&
               m.v.cur_adp_volt == 8632 && m.r.vbus_mv == 8668,
           "adsp: up requests 8632, T 8600, record 8632");
    m.r.ibus_ma = 2401;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.last_request_mv == 8233 && m.adsp_mv == 8400 &&
               m.v.cur_adp_volt == 8432 && m.r.vbus_mv == 8468,
           "adsp: down requests 8233, T 8400, record 8432, VBUS moved");
    m.r.ibus_ma = 800;             /* 800 + gain 1401 <= 2300 */
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_INTERVAL && !m.s.verify && m.s.no_follow == 0 && m.s.down_fails == 0,
           "adsp: the down checks as followed");
    sim_after(&m, 1400);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.adsp_mv == 8600 && m.v.cur_adp_volt == 8632,
           "adsp: up again, T 8600");
    m.r.ibus_ma = 2401;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.adsp_mv == 8400 && m.v.cur_adp_volt == 8432,
           "adsp: down again, T 8400");
    sim_after(&m, 700);
    EXPECT(m.s.no_follow == 0 && m.s.down_fails == 0 && !m.s.released && m.set_volt_calls == 4 &&
               adsp_tracks(m.adsp_mv, m.v.cur_adp_volt),
           "adsp: four steps, all followed, T tracks the record, never released");

    /* Shortened last up to vmax 9500 and back down to the base 9326. */
    sim_init(&m, 9326);
    m.adsp = 1;
    m.adsp_mv = 9200;
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.pmax_mw = 22000;
    m.r.vbus_mv = 9250;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.last_request_mv == 9500 && m.adsp_mv == 9400 &&
               m.v.cur_adp_volt == 9500,
           "adsp: shortened up to 9500, T 9400");
    m.r.ibus_ma = 2401;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.last_request_mv == 9127 && m.adsp_mv == 9200 &&
               m.v.cur_adp_volt == 9326,
           "adsp: down to the base 9326 requests 9127, T 9200");
    m.adsp_mv = 9310;              /* T in (9300, 9326]: the shortened step sends no pulse */
    m.r.ibus_ma = 800;             /* 800 + gain 1401 <= 2300 */
    m.r.vbus_mv = 9340;            /* 110 mV under VBUS at the down step: followed */
    sim_after(&m, 700);
    sim_after(&m, 1400);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.adsp_mv == 9310 && m.v.cur_adp_volt == 9500, "adsp: T 9310, no pulse");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 9326 && m.s.no_follow == 0 &&
               m.s.at_top && m.s.down_fails == 0 && adsp_tracks(m.adsp_mv, m.v.cur_adp_volt),
           "adsp: short step not followed, record back to 9326 (T tracks it), at top, no_follow untouched");
    sim_after(&m, 2100);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX && m.set_volt_calls == 3, "adsp: at top holds 14, no retry");
}

/* 0.2.3: two down steps in a row left above their target release the session. */
static void test_release(void)
{
    struct sim m;
    int i, steps = 0, others = 0;

    sim_prime(&m, 8432, 8632);
    m.follow = 0;
    m.r.vbus_mv = 8681;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8432 && m.last_request_mv == 8233,
           "release: down to 8432 requests 8233");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_VBUS_MISMATCH && m.v.cur_adp_volt == 8632 && m.s.down_fails == 1 &&
               !m.s.released,
           "release: VBUS still 8681, record back to 8632, one down failed");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.set_volt_calls == 2, "release: down again");
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_RELEASED && m.s.released && m.v.cur_adp_volt == 8632 &&
               m.s.expect_mv == 8632 && m.set_volt_calls == 2,
           "release: second failed down, reason 21, the record keeps what VBUS shows");
    EXPECT(ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(200, 8681, 2401, OUC_QC3B_R_RELEASED),
           "release: qc3b-info reason 21");

    for (i = 0; i < 10; ++i) {
        sim_after(&m, 700);
        steps += m.set_volt_calls != 2;
        others += m.plan.reason != OUC_QC3B_R_RELEASED || m.readings_taken;
    }
    EXPECT(!steps && !others, "release: reason 21 every round, no readings, no step with IBUS over");
    m.r.ibus_ma = 500;
    m.r.vbus_mv = 8600;
    sim_after(&m, 2000);
    EXPECT(m.plan.reason == OUC_QC3B_R_RELEASED && m.set_volt_calls == 2, "release: no up step either");
    m.lease.active = 0;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_RELEASED && m.set_volt_calls == 2 && m.v.cur_adp_volt == 8632,
           "release: no walk back when the lease ends");
    m.v.thermal_cur_ptr = 0;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && m.set_volt_calls == 2, "release: no witness return");
    m.v.thermal_cur_ptr = INFO_ADDR + 1400;
    m.lease.limits.vmax_mv = 8500;
    m.lease.active = 1;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_RELEASED && m.set_volt_calls == 2, "release: no down for cur > vmax");
    EXPECT(ouc_qc3b_active(&m.s, m.now) && !ouc_qc3b_drain_wait(&m.s, &m.g, m.now),
           "release: still raised (status ACTIVE), untainted: unload does not wait");

    /* The existing reset paths end the release. */
    m.lease.limits.vmax_mv = 9000;
    m.v.cur_adp_volt = 8800; /* someone else moved the record between calls */
    sim_after(&m, 700);
    EXPECT(!m.s.released && m.s.down_fails == 0 && m.s.base_mv == 8800 && m.plan.reason != OUC_QC3B_R_RELEASED,
           "release: someone else moving cur_adp_volt resets the session");
    sim_prime(&m, 8432, 8632);
    m.s.released = 1;
    m.s.down_fails = 2;
    sim_after(&m, 10001);
    EXPECT(!m.s.released && m.s.down_fails == 0, "release: a stale gap resets it");
    sim_prime(&m, 8432, 8632);
    m.s.released = 1;
    m.v.adp_type = 6;
    sim_round(&m);
    EXPECT(!m.s.released && m.plan.reason == OUC_QC3B_R_NOT_QC3B, "release: a type change resets it");
    sim_prime(&m, 8432, 8632);
    m.s.released = 1;
    m.stock_delta_mv = 200;
    sim_round(&m);
    EXPECT(m.s.released && m.plan.reason == OUC_QC3B_R_STOCK_STEPPED, "release: stock stepping in its call keeps it");

    /* A followed down clears the count. */
    sim_prime(&m, 8400, 9000);
    m.follow = 0;
    m.ibus_per_step_ma = 0;
    m.r.vbus_mv = 8990;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.s.down_fails == 1 && m.v.cur_adp_volt == 9000, "count: one failed down");
    m.follow = 1;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.s.down_fails == 0 && m.v.cur_adp_volt == 8800 && !m.s.released, "count: a followed down clears it");
    m.follow = 0;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.s.down_fails == 1 && !m.s.released && m.v.cur_adp_volt == 8800, "count: the next failed down is 1 again");

    /* Unfollowed up steps never count. */
    sim_init(&m, 8400);
    m.follow = 0;
    for (i = 0; i < 12; ++i)
        sim_after(&m, 700);
    EXPECT(m.s.no_follow == 2 && m.s.down_fails == 0 && !m.s.released && m.plan.reason == OUC_QC3B_R_HOLD_NO_FOLLOW,
           "count: two unfollowed up steps hold (19), no release");

    /* A down that did not move 100 mV but leaves VBUS at its target does not count. */
    sim_prime(&m, 8400, 8800);
    m.follow = 0;
    m.r.vbus_mv = 8650;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    m.r.vbus_mv = 8560;
    sim_after(&m, 700);
    EXPECT(m.s.no_follow == 0 && m.s.down_fails == 0 && m.v.cur_adp_volt == 8600 &&
               m.plan.reason == OUC_QC3B_R_INTERVAL,
           "count: VBUS 90 mV lower, at the target grid value: no rollback, no count");
}

/* 0.2.3 up margins: IBUS without the +50, power from VBUS + 200 with 500 mW left. */
static void test_up_margins(void)
{
    struct sim m;

    /* Field run 3: VBUS 8468, IBUS 1512, gain 800 stepped to 8681 x 2381 = 20.7 W. */
    sim_prime(&m, 8432, 8432);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.r.vbus_mv = 8468;
    m.r.ibus_ma = 1512;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS && !m.set_volt_calls,
           "field: IBUS 1512 + gain 1100 > 2500: hold (0.2.2 stepped)");
    sim_prime(&m, 8432, 8432);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.r.vbus_mv = 8468;
    m.r.ibus_ma = 1149; /* 8668 x 2249 = 19.494 W */
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "8668 x 2249 = 19.494 W <= 19.5 W: up");
    sim_prime(&m, 8432, 8432);
    m.lease.limits.vmax_mv = 9500;
    m.lease.limits.ibus_ma = 2500;
    m.r.vbus_mv = 8468;
    m.r.ibus_ma = 1150; /* 8668 x 2250 = 19.503 W */
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_POWER, "8668 x 2250 = 19.503 W: hold");
    sim_prime(&m, 8432, 8432);
    m.lease.limits.vmax_mv = 9500;
    m.r.vbus_mv = 8468;
    m.r.ibus_ma = 1201;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS, "IBUS cap 2300: 1201 + 1100 > 2300, hold (0.2.2: <= 2350)");
    sim_prime(&m, 8400, 8600);
    m.lease.limits.pmax_mw = 20000;
    m.r.vbus_mv = 8800; /* VBUS above the record: power uses VBUS, not the target */
    m.r.ibus_ma = 1000; /* 9000 x 2100 = 18.9 W; the target 8800 would give 18.48 W */
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "VBUS 8800 over record 8600: 9000 x 2100 = 18.9 W, up");
    sim_prime(&m, 8400, 8600);
    m.lease.limits.pmax_mw = 19399;
    m.r.vbus_mv = 8800;
    m.r.ibus_ma = 1000;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_POWER, "... 18.9 W > 19.399 - 0.5 W: hold (the target would fit)");

    /* Down rules unchanged: power down only above pmax, IBUS down above cap + 100. */
    sim_prime(&m, 8400, 8800);
    m.r.vbus_mv = 8696;
    m.r.ibus_ma = 2300; /* 20.0008 W */
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS, "power just over 20 W: down");
    sim_prime(&m, 8400, 8800);
    m.r.vbus_mv = 8695;
    m.r.ibus_ma = 2300; /* 19.9985 W */
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_IBUS && !m.set_volt_calls,
           "power 19.9985 W, IBUS 2300 at the cap: no down, IBUS hold first");
    EXPECT(ouc_qc3b_pmax_uw(&m.lease) - OUC_QC3B_POWER_UP_MARGIN_MW * 1000LL == 19500000LL,
           "up power limit: 20 W lease leaves 19.5 W");
}

/* 0.2.4: no up step at SOC >= 85. */
static void test_soc_gate(void)
{
    struct sim m;

    sim_prime(&m, 8400, 8600);
    m.r.soc_pct = 85;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_SOC && !m.set_volt_calls, "SOC 85: no up step (reason 23)");
    sim_prime(&m, 8400, 8600);
    m.r.soc_pct = 84;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.v.cur_adp_volt == 8800, "SOC 84: up");
    sim_prime(&m, 8400, 8600);
    m.r.soc_pct = -1;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP, "SOC unknown: no SOC hold");
    sim_prime(&m, 8400, 8920);
    m.r.soc_pct = 90;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_VMAX, "SOC hold comes after vmax");
    sim_prime(&m, 8400, 8600);
    m.r.soc_pct = 90;
    m.r.ibus_ma = 1600;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_HOLD_SOC, "... and before IBUS");
    sim_prime(&m, 8400, 8800);
    m.r.soc_pct = 90;
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.v.cur_adp_volt == 8600, "SOC does not stop down steps");
    EXPECT(ouc_qc3b_soc(0) == 0 && ouc_qc3b_soc(85) == 85 && ouc_qc3b_soc(100) == 100 && ouc_qc3b_soc(-1) == -1 &&
               ouc_qc3b_soc(101) == -1 && ouc_qc3b_soc(-22) == -1,
           "SOC getter: 0..100, anything else unknown");
}

/* A plug tainted by one followed up step 8400 -> 8600 and its check; then VBUS / IBUS stay as the test sets them. */
static void sim_tainted(struct sim *m)
{
    sim_init(m, 8400);
    m->lease.limits.pmax_mw = 22000;
    sim_round(m);
    sim_after(m, 700);
    m->follow = 0;
}

/* 0.2.4: the taint belongs to the plug. */
static void test_taint(void)
{
    struct sim m;

    sim_init(&m, 8400);
    EXPECT(!m.g.tainted, "taint: a new plug is clean");
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_UP && m.g.tainted && !m.g.exited && !m.exits,
           "taint: an up request that went out taints the plug");
    sim_init(&m, 8400);
    m.set_volt_ok = 0;
    sim_round(&m);
    EXPECT(m.set_volt_calls == 1 && !m.g.tainted, "taint: a failed set_volt does not");
    sim_init(&m, 8400);
    m.follow = 0;
    sim_round(&m);
    EXPECT(m.g.tainted, "taint: an unfollowed up step does (the request went out)");
    sim_prime(&m, 8400, 8800);
    m.r.ibus_ma = 2401;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_DOWN_BUS && m.set_volt_calls == 1 && !m.g.tainted,
           "taint: a down step does not");

    sim_tainted(&m);
    sim_after(&m, 10001);
    EXPECT(m.s.base_mv == 8600 && m.g.tainted && !m.exits, "taint: a stale gap resets the session, not the plug");
    m.v.cur_adp_volt = 9000;
    sim_after(&m, 700);
    EXPECT(m.s.base_mv == 9000 && m.g.tainted && !m.exits,
           "taint: stock moving cur_adp_volt resets the session, not the plug");
    m.v.charge_flag = 0;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_REGULATING && m.g.tainted && m.readings_taken,
           "taint: kept while stock is not regulating, and it reads in every round");
    m.v.charge_flag = 1;
    m.v.cur_adp_volt = 8400;
    sim_after(&m, 700);
    EXPECT(m.g.tainted && !m.exits, "taint: kept when stock reopens the path in the same plug");
    m.v.adp_type = 6;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_NOT_QC3B && !m.g.tainted && !m.exits, "taint: a QC3 A round clears it");
    sim_tainted(&m);
    m.v.dt[OUC_MCA_DT_QC3_IBUS] = 2000;
    m.lease.active = 0;
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_SIGNATURE && m.g.tainted && !m.exits,
           "taint: without the DT signature nothing is trusted: kept, no exit");

    /* After an exit, total_err tells the next plug. */
    sim_tainted(&m);
    m.r.soc_pct = 90;
    sim_after(&m, 700);
    EXPECT(m.g.exited && m.g.err_set && m.v.total_err == OUC_MCA_QC_MAX_ERR_COUNT + 2,
           "taint: exit wrote 11, the monitor counted it to 12");
    m.v.total_err = 0;
    m.v.cur_adp_volt = 8400;
    m.lease.active = 0;
    m.r.soc_pct = 50;
    sim_after(&m, 60000);
    EXPECT(!m.g.tainted && !m.g.exited && m.trigger == OUC_QC3B_TRIG_NONE && !m.ret && m.exits == 1 &&
               m.plan.reason == OUC_QC3B_R_NO_LEASE,
           "taint: total_err 0 after an exit is a new plug: disarmed (no lease end exit)");
    sim_tainted(&m);
    m.r.soc_pct = 90;
    sim_after(&m, 700);
    m.v.total_err = 4;
    m.lease.active = 0;
    m.r.soc_pct = 50;
    sim_after(&m, 60000);
    EXPECT(!m.g.tainted && m.trigger == OUC_QC3B_TRIG_NONE && m.exits == 1,
           "taint: after an exit that wrote 11, total_err 4 is a new plug too");
    sim_tainted(&m);
    m.r.soc_pct = 90;
    sim_after(&m, 700);
    m.v.total_err = 0;
    m.v.thermal_cur_ptr = 0;
    sim_after(&m, 700);
    EXPECT(m.g.tainted && m.trigger == OUC_QC3B_TRIG_AGAIN && m.exits == 2,
           "taint: total_err 0 without the witnesses is not trusted: fires again");
}

/* 0.2.4: each trigger, tainted only; IBAT, IBUS and power need 3 good rounds in a row. */
static void test_safe_triggers(void)
{
    struct sim m;
    int i;

    sim_tainted(&m);
    EXPECT(m.g.tainted && !m.exits && m.v.cur_adp_volt == 8600 && m.r.vbus_mv == 8500 && m.r.ibus_ma == 1400,
           "triggers: tainted plug at 8600, VBUS 8500, IBUS 1400, no exit");

    m.r.soc_pct = 85;
    sim_after(&m, 700);
    EXPECT(!m.exits && !m.ret && m.plan.reason == OUC_QC3B_R_HOLD_SOC, "SOC 85: up holds, no exit");
    m.r.soc_pct = 86;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_SOC && m.plan.reason == OUC_QC3B_R_EXITED &&
               m.ret == OUC_QC3B_SAFE_RET && m.set_volt_calls == 1,
           "SOC 86: exit at once, reason 22, return -125");
    EXPECT(ouc_qc3b_report(&m.s, m.now) == ouc_qc3b_info(200, 8500, 1400, OUC_QC3B_R_EXITED),
           "exit: qc3b-info reason 22");

    sim_tainted(&m);
    m.r.vbat_mv = 4429;
    sim_after(&m, 700);
    EXPECT(!m.exits && m.plan.reason == OUC_QC3B_R_HOLD_VBAT, "VBAT = fv - 51: no exit (up holds)");
    m.r.vbat_mv = 4430;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_VBAT, "VBAT = fv - delta_fv - 50: exit at once");
    sim_tainted(&m);
    m.v.delta_fv_mv = 100;
    m.r.vbat_mv = 4330;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_VBAT, "smart charge delta_fv lowers the VBAT exit");

    sim_tainted(&m);
    m.r.vbus_mv = 9200;
    sim_after(&m, 700);
    EXPECT(!m.exits, "VBUS = vmax + 200: no exit");
    m.r.vbus_mv = 9201;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_VBUS && m.set_volt_calls == 1 && m.v.cur_adp_volt == 8600,
           "VBUS > vmax + 200: exit at once, the down step planned in that round is dropped");
    sim_tainted(&m);
    m.lease.limits.vmax_mv = 9500;
    m.r.vbus_mv = 9700;
    sim_after(&m, 700);
    EXPECT(!m.exits, "vmax 9500, VBUS 9700: no exit");
    m.r.vbus_mv = 9701;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_VBUS, "vmax 9500, VBUS 9701: exit");

    sim_tainted(&m);
    m.r.ibat_ma = 5201;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(!m.exits && m.g.ibat_over == 2, "IBAT > cap 5000 + 200 for two rounds: not yet");
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_IBAT, "... the third good round in a row exits");
    sim_tainted(&m);
    m.r.ibat_ma = 5201;
    sim_after(&m, 700);
    sim_after(&m, 700);
    m.r.ibat_ma = 5200;
    sim_after(&m, 700);
    EXPECT(!m.exits && m.g.ibat_over == 0, "IBAT: a good round at cap + 200 breaks the run");
    m.r.ibat_ma = 5201;
    sim_after(&m, 700);
    m.readings_ok = 0;
    sim_after(&m, 700);
    EXPECT(!m.exits && m.g.ibat_over == 1, "IBAT: a round without readings neither counts nor breaks it");
    m.readings_ok = 1;
    sim_after(&m, 700);
    EXPECT(!m.exits && m.g.ibat_over == 2, "IBAT: second good round");
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_IBAT, "IBAT: third good round exits");
    sim_tainted(&m);
    m.r.ibat_vote_ma = 3000;       /* oucd thermal or stock vote */
    m.r.ibat_ma = 3201;
    for (i = 0; i < 3; ++i)
        sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_IBAT, "IBAT over the div2_single vote + 200: exit");
    sim_tainted(&m);
    m.v.temp_max_cur = 2000;       /* stock temperature zone */
    m.r.ibat_ma = 2200;
    for (i = 0; i < 5; ++i)
        sim_after(&m, 700);
    EXPECT(!m.exits, "IBAT = temp_max_cur + 200: no exit");
    m.r.ibat_ma = 2201;
    for (i = 0; i < 3; ++i)
        sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_IBAT, "IBAT over temp_max_cur + 200: exit");

    sim_tainted(&m);
    m.r.ibus_ma = 2600;
    for (i = 0; i < 5; ++i)
        sim_after(&m, 700);
    EXPECT(!m.exits, "IBUS = 2500 + 100: no exit");
    m.r.ibus_ma = 2601;
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(!m.exits && m.g.ibus_over == 2, "IBUS over for two rounds: not yet");
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_IBUS, "IBUS > 2600 for three good rounds: exit");

    sim_tainted(&m);
    m.r.vbus_mv = 9000;
    m.r.ibus_ma = 2555;            /* 22.995 W */
    for (i = 0; i < 5; ++i)
        sim_after(&m, 700);
    EXPECT(!m.exits && m.s.released, "22.995 W: no exit (the session released meanwhile, still read)");
    sim_tainted(&m);
    m.r.vbus_mv = 9000;
    m.r.ibus_ma = 2556;            /* 23.004 W, IBUS under 2600, VBUS under vmax + 200 */
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(!m.exits && m.g.power_over == 2, "power over 23 W for two rounds: not yet");
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_POWER, "VBUS x IBUS > 23 W for three good rounds: exit");

    sim_tainted(&m);
    m.s.released = 1;
    m.r.soc_pct = 90;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_SOC && m.readings_taken, "a released session still exits");

    /* Untainted: nothing exits, whatever the readings. */
    sim_prime(&m, 8400, 8600);
    m.r.soc_pct = 95;
    m.r.vbat_mv = 4470;
    m.r.vbus_mv = 9300;
    m.r.ibus_ma = 2700;
    m.r.ibat_ma = 6000;
    for (i = 0; i < 5; ++i)
        sim_after(&m, 700);
    m.lease.active = 0;
    for (i = 0; i < 3; ++i)
        sim_after(&m, 700);
    EXPECT(!m.exits && !m.g.tainted && !m.ret && m.v.total_err == 0,
           "untainted: every trigger and a lease end, no exit, no total_err, no return override");
    EXPECT(strcmp(ouc_qc3b_trigger_name(OUC_QC3B_TRIG_LEASE), "lease end") == 0 &&
               strcmp(ouc_qc3b_trigger_name(OUC_QC3B_TRIG_AGAIN), "again") == 0 &&
               strcmp(ouc_qc3b_trigger_name(OUC_QC3B_TRIG_SOC), "soc") == 0,
           "trigger names for the exit log line");
}

/* 0.2.4: a lease end on a tainted plug exits instead of returning to base. */
static void test_lease_end(void)
{
    struct sim m;

    sim_init(&m, 8400);
    sim_round(&m);
    m.lease.active = 0;            /* qc3b off / off */
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_LEASE && m.plan.reason == OUC_QC3B_R_EXITED &&
               m.ret == OUC_QC3B_SAFE_RET && m.v.total_err == OUC_MCA_QC_MAX_ERR_COUNT + 2 &&
               m.set_volt_calls == 1 && m.v.cur_adp_volt == 8600,
           "lease end: off on a tainted plug exits in the next round, no return step");
    sim_tainted(&m);
    m.lease_until = m.now + MS(1000);
    sim_after(&m, 700);
    EXPECT(!m.exits && m.lease.active, "lease end: before the TTL runs out, no exit");
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_LEASE && !m.lease.active,
           "lease end: TTL expiry (oucd stopped renewing) exits in the next round");
    sim_tainted(&m);
    m.v.cur_adp_volt = 9000;       /* stock moved the record: new session at 9000 */
    sim_after(&m, 700);
    m.lease.active = 0;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_LEASE && m.s.base_mv == 9000,
           "lease end: exits at the session base too (a tainted plug has nothing to return)");

    sim_prime(&m, 8400, 8400);
    m.lease.active = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_NO_LEASE && !m.exits && !m.ret && m.v.total_err == 0 && !m.readings_taken,
           "lease end: off on an untainted plug: no exit, no return override");
    sim_prime(&m, 8400, 8600);
    m.lease.active = 0;
    sim_round(&m);
    EXPECT(m.plan.reason == OUC_QC3B_R_RETURN && m.v.cur_adp_volt == 8400 && !m.exits && !m.ret,
           "lease end: an untainted session above its base (stock's record) still walks back");
    sim_prime(&m, 8400, 8400);
    m.r.soc_pct = 90;              /* no up step: stays untainted */
    m.lease_until = T0 + MS(500);
    sim_round(&m);
    sim_after(&m, 700);
    EXPECT(m.plan.reason == OUC_QC3B_R_NO_LEASE && !m.lease.active && !m.g.tainted && !m.exits && !m.ret,
           "lease end: TTL expiry on an untainted plug: no exit");

    /* Unload ends the lease and waits for the exit round. */
    sim_tainted(&m);
    m.lease.active = 0;
    EXPECT(ouc_qc3b_drain_wait(&m.s, &m.g, m.now + MS(700)), "unload: a tainted plug not exited yet is waited for");
    EXPECT(!ouc_qc3b_drain_wait(&m.s, &m.g, m.now + MS(2001)), "unload: ... unless no round came for 2 s");
    sim_after(&m, 700);
    EXPECT(m.trigger == OUC_QC3B_TRIG_LEASE && !ouc_qc3b_drain_wait(&m.s, &m.g, m.now),
           "unload: the next round exits, the wait ends");
    sim_tainted(&m);
    m.v.cur_adp_volt = 9000;
    sim_after(&m, 700);
    EXPECT(!ouc_qc3b_active(&m.s, m.now) && ouc_qc3b_drain_wait(&m.s, &m.g, m.now + MS(100)),
           "unload: waits for a tainted plug at the session base too");
}

/* 0.2.4: what an exit does, and when it fires again. */
static void test_safe_action(void)
{
    struct sim m;

    sim_tainted(&m);
    m.r.soc_pct = 90;
    m.stock_ret = -5;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.ret == -5 && m.g.err_set && m.v.total_err == OUC_MCA_QC_MAX_ERR_COUNT + 2,
           "action: a failing stock round keeps its own return value, total_err still 11 (+1)");

    sim_tainted(&m);
    m.r.soc_pct = 90;
    m.v.thermal_cur_ptr = 0;
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.ret == OUC_QC3B_SAFE_RET && !m.g.err_set && m.v.total_err == 1 &&
               m.set_volt_calls == 1 && m.plan.reason == OUC_QC3B_R_EXITED,
           "action: witnesses failing: return override only, total_err untouched (1 by the monitor), no step");
    m.v.thermal_cur_ptr = INFO_ADDR + 1400;
    m.r.soc_pct = 50;
    m.v.cur_adp_volt = 9000;       /* stock reopened the path in the same plug */
    sim_after(&m, 700);
    EXPECT(m.exits == 2 && m.trigger == OUC_QC3B_TRIG_AGAIN && m.g.err_set &&
               m.v.total_err == OUC_MCA_QC_MAX_ERR_COUNT + 2 && m.ret == OUC_QC3B_SAFE_RET,
           "action: stock regulating again in the same plug (total_err 1): fires again, writes 11 now");
    m.v.total_err = 13;
    sim_after(&m, 700);
    EXPECT(m.exits == 3 && m.trigger == OUC_QC3B_TRIG_AGAIN && m.v.total_err == 14,
           "action: any later round of the same plug fires again, total_err left alone above 10");

    sim_tainted(&m);
    m.r.ibus_ma = 2601;
    sim_after(&m, 700);
    sim_after(&m, 700);
    sim_after(&m, 700);
    EXPECT(m.exits == 1 && m.g.exited && m.g.ibus_over == 0 && m.g.trigger == OUC_QC3B_TRIG_IBUS,
           "action: an exit starts the in-a-row runs over");
}

/* 0.2.4: the unplug hook, before stock's USB disconnect / connect event, starts a new plug. */
static void test_unplug(void)
{
    static const int others[] = { 2, 3, 0x0f, 0x100, -1 };
    struct sim m;
    unsigned long long last_call;
    unsigned int i;
    int kept = 1;

    EXPECT(OUC_QC3B_EVENT_USB_DISCONNECT == 0 && OUC_QC3B_EVENT_USB_CONNECT == 1 && ouc_qc3b_plug_event(0) &&
               ouc_qc3b_plug_event(1) && !ouc_qc3b_plug_event(2) && !ouc_qc3b_plug_event(0x100) &&
               !ouc_qc3b_plug_event(-1),
           "unplug: events 0x00 (disconnect) and 0x01 (connect) only");

    sim_tainted(&m);
    m.r.soc_pct = 90;
    sim_after(&m, 700);
    last_call = m.s.last_call_ns;
    for (i = 0; i < sizeof(others) / sizeof(others[0]); ++i) {
        if (ouc_qc3b_unplug(&m.s, &m.g, others[i]) != 0)
            kept = 0;
        if (!m.g.tainted || !m.g.exited || !m.g.err_set || m.g.exits != 1 || m.g.trigger != OUC_QC3B_TRIG_SOC ||
            m.s.base_mv != 8400 || m.s.last_call_ns != last_call)
            kept = 0;
    }
    EXPECT(kept, "unplug: any other event leaves plug and session alone");
    EXPECT(ouc_qc3b_unplug(&m.s, &m.g, OUC_QC3B_EVENT_USB_DISCONNECT) == 1 && !m.g.tainted && !m.g.exited &&
               !m.g.err_set && m.g.trigger == OUC_QC3B_TRIG_NONE && !m.g.exits && !m.g.ibat_over &&
               !m.g.ibus_over && !m.g.power_over,
           "unplug: disconnect clears a tainted (exited) plug and says so (logged once)");
    EXPECT(!m.s.base_mv && !m.s.expect_mv && !m.s.last_call_ns && !m.s.verify && !ouc_qc3b_active(&m.s, m.now) &&
               ouc_qc3b_report(&m.s, m.now) == 0,
           "unplug: ... and the session: qc3b-info reads no data");
    EXPECT(ouc_qc3b_unplug(&m.s, &m.g, OUC_QC3B_EVENT_USB_CONNECT) == 0 && !m.g.tainted,
           "unplug: the connect after it finds nothing tainted (no second log line)");

    sim_tainted(&m);
    m.r.ibus_ma = 2601;
    sim_after(&m, 700);
    EXPECT(m.g.ibus_over == 1 && ouc_qc3b_unplug(&m.s, &m.g, OUC_QC3B_EVENT_USB_CONNECT) == 1 && !m.g.tainted &&
               !m.g.ibus_over,
           "unplug: connect clears a tainted plug that never exited, runs included");

    /* The case it is for: a raised plug unplugged before its exit, oucd leasing only ~20 s into the next plug. */
    sim_tainted(&m);
    ouc_qc3b_unplug(&m.s, &m.g, OUC_QC3B_EVENT_USB_DISCONNECT);
    m.v.cur_adp_volt = 9000;
    m.lease.active = 0;
    sim_after(&m, 20000);
    EXPECT(m.plan.reason == OUC_QC3B_R_NO_LEASE && !m.exits && !m.ret && m.v.total_err == 0 && !m.readings_taken,
           "unplug: the next plug's unleased rounds keep quick charge (no exit)");
    sim_tainted(&m);
    m.v.cur_adp_volt = 9000;
    m.lease.active = 0;
    sim_after(&m, 20000);
    EXPECT(m.exits == 1 && m.trigger == OUC_QC3B_TRIG_LEASE && m.ret == OUC_QC3B_SAFE_RET,
           "unplug: without the hook the taint carries over and the next plug exits at once");
}

int main(void)
{
    test_layout();
    test_gates();
    test_sanity();
    test_up_sequence();
    test_up_limits();
    test_down();
    test_unraised_down();
    test_return();
    test_read_failures();
    test_sessions();
    test_report();
    test_gain();
    test_follow();
    test_hold_reasons();
    test_diag_log();
    test_no_reanchor();
    test_at_top();
    test_no_follow_up_only();
    test_hard_caps();
    test_adsp_model();
    test_adsp_sim();
    test_release();
    test_up_margins();
    test_adsp_walk();
    test_soc_gate();
    test_taint();
    test_safe_triggers();
    test_lease_end();
    test_safe_action();
    test_unplug();

    printf("%s (%d failure%s)\n", failures ? "FAILED" : "PASSED", failures, failures == 1 ? "" : "s");
    return failures != 0;
}
