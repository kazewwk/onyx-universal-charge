/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Host test for the KPM control parser and clamps: cc -o t tests/parse_test.c && ./t */
#include <stdio.h>
#include <string.h>

#include "../kpm/ouc-control.h"

static int failures;

#define EXPECT(cond, what)                                   \
    do {                                                     \
        if (!(cond)) {                                       \
            printf("FAIL %s\n", what);                      \
            ++failures;                                      \
        } else {                                             \
            printf("OK   %s\n", what);                      \
        }                                                    \
    } while (0)

static enum ouc_command_kind parse(const char *s, struct ouc_request *r)
{
    memset(r, 0xa5, sizeof(*r));
    return ouc_parse(s, r);
}

static int cleared(const struct ouc_request *r)
{
    return r->ttl_ms == 0 && r->limits.mask == 0 && r->qc3b.vmax_mv == 0 && r->qc3b.ibus_ma == 0 &&
           r->qc3b.pmax_mw == 0;
}

static int qc3b_is(const struct ouc_request *r, unsigned int ttl, unsigned int vmax, unsigned int ibus,
                   unsigned int pmax)
{
    return r->ttl_ms == ttl && r->limits.mask == 0 && r->qc3b.vmax_mv == vmax && r->qc3b.ibus_ma == ibus &&
           r->qc3b.pmax_mw == pmax;
}

static void test_lease(void)
{
    struct ouc_request r;

    EXPECT(parse("off", &r) == OUC_OFF && cleared(&r), "off (request cleared)");
    EXPECT(parse("status", &r) == OUC_STATUS && cleared(&r), "status");
    EXPECT(parse("skips", &r) == OUC_SKIPS && cleared(&r), "skips");

    EXPECT(parse("lease 8000 7 2000 3600 1600 3600 2000", &r) == OUC_LEASE &&
               r.ttl_ms == 8000 && r.limits.mask == 7 && r.limits.pd_in == 2000 &&
               r.limits.pd_chg == 3600 && r.limits.qc2_in == 1600 &&
               r.limits.qc2_chg == 3600 && r.limits.qc3_in == 2000,
           "v0.3 lease accepted unchanged");
    EXPECT(parse("lease 8000 7 3000 4000 2000 4000 2000", &r) == OUC_LEASE &&
               r.limits.pd_in == 3000 && r.limits.pd_chg == 4000 && r.limits.qc2_in == 2000 &&
               r.limits.qc2_chg == 4000 && r.limits.qc3_in == 2000 && r.qc3b.vmax_mv == 0,
           "v0.4 caps accepted unchanged (PD 3000/4000, QC2 2000/4000, QC3 2000)");

    /* Ceilings are compiled in: asking for more is clamped, never honoured. */
    EXPECT(parse("lease 99999 1 3001 4001 2001 4001 2001", &r) == OUC_LEASE &&
               r.ttl_ms == 10000 && r.limits.pd_in == 3000 && r.limits.pd_chg == 4000 &&
               r.limits.qc2_in == 2000 && r.limits.qc2_chg == 4000 && r.limits.qc3_in == 2000,
           "just over the caps clamped (PD 3000/4000, QC2 2000/4000, QC3 2000, ttl 10000)");
    EXPECT(parse("lease 8000 7 9000 9000 9000 9000 9000", &r) == OUC_LEASE &&
               r.limits.pd_in == OUC_PD_IN_MAX && r.limits.pd_chg == OUC_CHG_MAX &&
               r.limits.qc2_in == OUC_QC2_IN_MAX && r.limits.qc2_chg == OUC_CHG_MAX &&
               r.limits.qc3_in == OUC_QC3_IN_MAX,
           "far over the caps clamped");
    EXPECT(OUC_PD_IN_MAX == 3000 && OUC_QC2_IN_MAX == 2000 && OUC_QC3_IN_MAX == 2000 && OUC_CHG_MAX == 4000,
           "cap constants");
    EXPECT(parse("lease 0 4 0 0 0 0 0", &r) == OUC_LEASE && r.ttl_ms == 1000 &&
               r.limits.pd_in == 500 && r.limits.qc3_in == 500,
           "under-floor values clamped to 500 mA / 1000 ms");
    EXPECT(parse("lease 4294967295 2 1 1 1 1 1", &r) == OUC_LEASE && r.ttl_ms == 10000,
           "u32 max ttl clamped");

    EXPECT(parse("lease 8000 8 2000 3600 1600 3600 2000", &r) == OUC_INVALID, "unknown mask bit rejected");
    EXPECT(parse("lease 8000 1 2000 3600 1600 3600", &r) == OUC_INVALID, "old 6-value lease rejected");
    EXPECT(parse("lease 8000 1 2000 3600 1600 3600 2000 1", &r) == OUC_INVALID, "extra value rejected");
    EXPECT(parse("lease 8000 1 2000 3600 1600 3600 2000 ", &r) == OUC_INVALID, "trailing space rejected");
    EXPECT(parse("lease 8000 1 -2000 3600 1600 3600 2000", &r) == OUC_INVALID, "negative rejected");
    EXPECT(parse("lease 8000 1 02000 3600 1600 3600 2000", &r) == OUC_INVALID, "leading zero rejected");
    EXPECT(parse("lease 8000 1 4294967296 3600 1600 3600 2000", &r) == OUC_INVALID, "u32 overflow rejected");
    EXPECT(parse("lease  8000 1 2000 3600 1600 3600 2000", &r) == OUC_INVALID, "double space rejected");
    EXPECT(parse("leasex", &r) == OUC_INVALID, "bad verb rejected");
    EXPECT(parse("lease", &r) == OUC_INVALID && cleared(&r), "bare lease rejected, request cleared");
    EXPECT(parse("status ", &r) == OUC_INVALID, "status with trailing space rejected");
    EXPECT(parse("", &r) == OUC_INVALID, "empty rejected");
    EXPECT(parse(NULL, &r) == OUC_INVALID, "NULL rejected");
}

static void test_qc3b(void)
{
    struct ouc_request r;

    EXPECT(parse("qc3b 8000 9000 2300 20000", &r) == OUC_QC3B && qc3b_is(&r, 8000, 9000, 2300, 20000),
           "qc3b oucd default accepted");
    EXPECT(parse("qc3b 1 8000 1000 10000", &r) == OUC_QC3B && qc3b_is(&r, 1, 8000, 1000, 10000),
           "qc3b lower bounds accepted");
    EXPECT(parse("qc3b 8000 9500 2500 22000", &r) == OUC_QC3B && qc3b_is(&r, 8000, 9500, 2500, 22000),
           "qc3b upper bounds accepted");
    EXPECT(parse("qc3b 8000 8500 1000 20000", &r) == OUC_QC3B && qc3b_is(&r, 8000, 8500, 1000, 20000),
           "qc3b 8.5 V step accepted");

    /* Out of range is rejected, not clamped. */
    EXPECT(parse("qc3b 0 9000 2300 20000", &r) == OUC_INVALID && cleared(&r), "qc3b ttl 0 rejected");
    EXPECT(parse("qc3b 8001 9000 2300 20000", &r) == OUC_INVALID && cleared(&r), "qc3b ttl 8001 rejected");
    EXPECT(parse("qc3b 8000 7999 2300 20000", &r) == OUC_INVALID, "qc3b vmax 7999 rejected");
    EXPECT(parse("qc3b 8000 9501 2300 20000", &r) == OUC_INVALID, "qc3b vmax 9501 rejected");
    EXPECT(parse("qc3b 8000 12000 2300 20000", &r) == OUC_INVALID, "qc3b vmax 12 V rejected");
    EXPECT(parse("qc3b 8000 9000 999 20000", &r) == OUC_INVALID, "qc3b ibus 999 rejected");
    EXPECT(parse("qc3b 8000 9000 2501 20000", &r) == OUC_INVALID, "qc3b ibus 2501 rejected");
    EXPECT(parse("qc3b 8000 9000 2300 9999", &r) == OUC_INVALID, "qc3b pmax 9999 rejected");
    EXPECT(parse("qc3b 8000 9000 2300 22001", &r) == OUC_INVALID, "qc3b pmax 22001 rejected");
    EXPECT(parse("qc3b 8000 9000 2300 4294967296", &r) == OUC_INVALID, "qc3b u32 overflow rejected");

    EXPECT(parse("qc3b 8000 9000 2300", &r) == OUC_INVALID, "qc3b 3 values rejected");
    EXPECT(parse("qc3b 8000 9000 2300 20000 1", &r) == OUC_INVALID, "qc3b 5 values rejected");
    EXPECT(parse("qc3b 8000 9000 2300 20000 ", &r) == OUC_INVALID, "qc3b trailing space rejected");
    EXPECT(parse("qc3b  8000 9000 2300 20000", &r) == OUC_INVALID, "qc3b double space rejected");
    EXPECT(parse("qc3b 08000 9000 2300 20000", &r) == OUC_INVALID, "qc3b leading zero rejected");
    EXPECT(parse("qc3b 8000 -9000 2300 20000", &r) == OUC_INVALID, "qc3b negative rejected");
    EXPECT(parse("qc3b", &r) == OUC_INVALID, "bare qc3b rejected");
    EXPECT(parse("qc3b ", &r) == OUC_INVALID, "qc3b with space only rejected");

    EXPECT(parse("qc3b off", &r) == OUC_QC3B_OFF && cleared(&r), "qc3b off");
    EXPECT(parse("qc3b-info", &r) == OUC_QC3B_INFO && cleared(&r), "qc3b-info");
    EXPECT(parse("qc3b off ", &r) == OUC_INVALID, "qc3b off with trailing space rejected");
    EXPECT(parse("qc3b  off", &r) == OUC_INVALID, "qc3b  off double space rejected");
    EXPECT(parse("qc3boff", &r) == OUC_INVALID, "qc3boff rejected");
    EXPECT(parse("qc3b-info ", &r) == OUC_INVALID, "qc3b-info with trailing space rejected");
    EXPECT(parse("qc3b-infox", &r) == OUC_INVALID, "qc3b-infox rejected");
    EXPECT(parse("qc3b info", &r) == OUC_INVALID, "qc3b info rejected");
    EXPECT(parse("QC3B off", &r) == OUC_INVALID, "upper case rejected");
}

static void test_clamp_and_info(void)
{
    struct ouc_qc3b_limits in = { 12000, 9000, 99999 }, out;

    out = ouc_qc3b_clamp(in);
    EXPECT(out.vmax_mv == 9500 && out.ibus_ma == 2500 && out.pmax_mw == 22000,
           "kernel clamp holds 9500 mV / 2500 mA / 22000 mW whatever is stored");
    in.vmax_mv = 0;
    in.ibus_ma = 0;
    in.pmax_mw = 0;
    out = ouc_qc3b_clamp(in);
    EXPECT(out.vmax_mv == 8000 && out.ibus_ma == 1000 && out.pmax_mw == 10000, "kernel clamp floor");

    EXPECT(ouc_qc3b_info(400, 9000, 2300, OUC_QC3B_R_UP) == (20 | (180 << 8) | (92 << 16) | (8 << 24)),
           "qc3b-info packing");
    EXPECT(ouc_qc3b_info(0, 0, 0, OUC_QC3B_R_NONE) == 0, "qc3b-info no data is 0");
    EXPECT(ouc_qc3b_info(-200, -1, -1, OUC_QC3B_R_RETURN) == (12 << 24), "qc3b-info negatives read as 0");
    EXPECT(ouc_qc3b_info(19, 49, 24, 0) == 0, "qc3b-info truncates to units");
    EXPECT(ouc_qc3b_info(100000, 100000, 100000, 63) == 0x3fffffffL, "qc3b-info saturates, stays non-negative");
    EXPECT(ouc_qc3b_info(5100, 12750, 6375, 64 + OUC_QC3B_R_HOLD) ==
               (255 | (255 << 8) | (255L << 16) | ((long)OUC_QC3B_R_HOLD << 24)),
           "qc3b-info byte edges and reason mask");
    EXPECT(OUC_ST_QC3B_LEASE == 64 && OUC_ST_QC3B_ACTIVE == 128 && OUC_ST_APPLY_SHIFT == 8, "status bits 6 and 7");
    EXPECT(OUC_QC3B_R_NO_LEASE == 1 && OUC_QC3B_R_SIGNATURE == 3 && OUC_QC3B_R_READ_FAILED == 7 &&
               OUC_QC3B_R_UP == 8 && OUC_QC3B_R_HOLD == 11 && OUC_QC3B_R_RETURN == 12,
           "reason codes match docs/13_kpm_v2.md");
    EXPECT(OUC_QC3B_R_VBUS_MISMATCH == 13 && OUC_QC3B_R_VBUS_MISMATCH <= OUC_QC3B_R_MASK &&
               ouc_qc3b_info(0, 0, 0, OUC_QC3B_R_VBUS_MISMATCH) == (13L << 24),
           "reason 13 (VBUS disagrees with the record) fits the reason field");
    EXPECT(OUC_QC3B_R_HOLD_VMAX == 14 && OUC_QC3B_R_HOLD_IBUS == 15 && OUC_QC3B_R_HOLD_POWER == 16 &&
               OUC_QC3B_R_HOLD_IBAT == 17 && OUC_QC3B_R_HOLD_VBAT == 18 && OUC_QC3B_R_HOLD_NO_FOLLOW == 19 &&
               OUC_QC3B_R_HOLD == 11,
           "hold sub-reasons 14..19, 11 still defined");
    EXPECT(ouc_qc3b_info(0, 8550, 300, OUC_QC3B_R_HOLD_NO_FOLLOW) == ((171 << 8) | (12 << 16) | (19L << 24)),
           "reason 19 fits the reason field");
    EXPECT(OUC_QC3B_R_RE_ANCHORED == 20 && OUC_QC3B_R_RE_ANCHORED <= OUC_QC3B_R_MASK &&
               ouc_qc3b_info(0, 8550, 300, OUC_QC3B_R_RE_ANCHORED) == ((171 << 8) | (12 << 16) | (20L << 24)),
           "reason 20 (0.2.1-0.2.2 re-anchor, reserved) fits the reason field");
    EXPECT(OUC_QC3B_R_RELEASED == 21 && OUC_QC3B_R_RELEASED <= OUC_QC3B_R_MASK &&
               ouc_qc3b_info(400, 8650, 2400, OUC_QC3B_R_RELEASED) == (20 | (173 << 8) | (96 << 16) | (21L << 24)),
           "reason 21 (released) fits the reason field");
    EXPECT(OUC_QC3B_R_EXITED == 22 && OUC_QC3B_R_EXITED <= OUC_QC3B_R_MASK &&
               ouc_qc3b_info(400, 8650, 2400, OUC_QC3B_R_EXITED) == (20 | (173 << 8) | (96 << 16) | (22L << 24)),
           "reason 22 (safe exit) fits the reason field");
    EXPECT(OUC_QC3B_R_HOLD_SOC == 23 && OUC_QC3B_R_HOLD_SOC <= OUC_QC3B_R_MASK &&
               ouc_qc3b_info(0, 8550, 300, OUC_QC3B_R_HOLD_SOC) == ((171 << 8) | (12 << 16) | (23L << 24)),
           "reason 23 (SOC >= 85, no up step) fits the reason field");
}

/* ouc_control() runs ouc_supported(ouc_parse(...), qc_hooked); a kind of OUC_INVALID returns -EINVAL. */
static enum ouc_command_kind control_kind(const char *s, int qc3b_hooked)
{
    struct ouc_request r;

    return ouc_supported(parse(s, &r), qc3b_hooked);
}

static void test_version(void)
{
    struct ouc_request r;

    EXPECT(parse("version", &r) == OUC_VERSION && cleared(&r), "version");
    EXPECT(OUC_KPM_VERSION_CODE == 204, "KPM 0.2.4 answers 204 (major * 10000 + minor * 100 + patch)");
    EXPECT(strcmp(OUC_KPM_VERSION_STRING, "0.2.4") == 0, "KPM_VERSION string built from the same numbers");
    EXPECT(parse("version ", &r) == OUC_INVALID && parse("versions", &r) == OUC_INVALID &&
               parse("Version", &r) == OUC_INVALID && parse("version 1", &r) == OUC_INVALID,
           "version variants rejected");
    EXPECT(control_kind("version", 0) == OUC_VERSION && control_kind("version", 1) == OUC_VERSION,
           "version answered with or without the QC3 B hook");
}

static void test_without_qc3b_hook(void)
{
    EXPECT(control_kind("qc3b 8000 9000 2300 20000", 0) == OUC_INVALID, "no QC3 B hook: qc3b lease is -EINVAL");
    EXPECT(control_kind("qc3b off", 0) == OUC_INVALID, "no QC3 B hook: qc3b off is -EINVAL");
    EXPECT(control_kind("qc3b-info", 0) == OUC_INVALID, "no QC3 B hook: qc3b-info is -EINVAL");
    EXPECT(control_kind("off", 0) == OUC_OFF, "no QC3 B hook: off still clears both leases (0)");
    EXPECT(control_kind("lease 8000 7 3000 4000 2000 4000 2000", 0) == OUC_LEASE, "no QC3 B hook: lease unaffected");
    EXPECT(control_kind("status", 0) == OUC_STATUS && control_kind("skips", 0) == OUC_SKIPS,
           "no QC3 B hook: status and skips unaffected");
    EXPECT(control_kind("qc3b 8000 9999 2300 20000", 0) == OUC_INVALID, "no QC3 B hook: invalid stays invalid");

    EXPECT(control_kind("qc3b 8000 9000 2300 20000", 1) == OUC_QC3B, "with the hook: qc3b lease accepted");
    EXPECT(control_kind("qc3b off", 1) == OUC_QC3B_OFF, "with the hook: qc3b off accepted");
    EXPECT(control_kind("qc3b-info", 1) == OUC_QC3B_INFO, "with the hook: qc3b-info accepted");
    EXPECT(control_kind("off", 1) == OUC_OFF && control_kind("bogus", 1) == OUC_INVALID,
           "with the hook: off accepted, garbage rejected");
}

int main(void)
{
    test_lease();
    test_qc3b();
    test_clamp_and_info();
    test_without_qc3b_hook();
    test_version();

    printf("%s (%d failure%s)\n", failures ? "FAILED" : "PASSED", failures, failures == 1 ? "" : "s");
    return failures != 0;
}
