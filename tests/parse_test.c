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

int main(void)
{
    struct ouc_request r;

    EXPECT(parse("off", &r) == OUC_OFF && r.ttl_ms == 0 && r.limits.mask == 0, "off (request cleared)");
    EXPECT(parse("status", &r) == OUC_STATUS, "status");
    EXPECT(parse("skips", &r) == OUC_SKIPS, "skips");

    EXPECT(parse("lease 8000 7 2000 3600 1600 3600 2000", &r) == OUC_LEASE &&
               r.ttl_ms == 8000 && r.limits.mask == 7 && r.limits.pd_in == 2000 &&
               r.limits.pd_chg == 3600 && r.limits.qc2_in == 1600 &&
               r.limits.qc2_chg == 3600 && r.limits.qc3_in == 2000,
           "full lease accepted unchanged");

    /* Ceilings are compiled in: asking for more is clamped, never honoured. */
    EXPECT(parse("lease 99999 1 3000 5000 3000 5000 3000", &r) == OUC_LEASE &&
               r.ttl_ms == 10000 && r.limits.pd_in == 2000 && r.limits.pd_chg == 3600 &&
               r.limits.qc2_in == 1600 && r.limits.qc2_chg == 3600 && r.limits.qc3_in == 2000,
           "over-ceiling values clamped (PD 2000/3600, QC2 1600/3600, QC3 2000, ttl 10000)");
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
    EXPECT(parse("status ", &r) == OUC_INVALID, "status with trailing space rejected");
    EXPECT(parse("", &r) == OUC_INVALID, "empty rejected");
    EXPECT(parse(NULL, &r) == OUC_INVALID, "NULL rejected");

    printf("%s (%d failure%s)\n", failures ? "FAILED" : "PASSED", failures, failures == 1 ? "" : "s");
    return failures != 0;
}
