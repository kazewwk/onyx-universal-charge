/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef OUC_CONTROL_H
#define OUC_CONTROL_H

/*
 * Control commands (one string, as `ksud kpm control ouc "<cmd>"` passes it):
 *   lease <ttl_ms> <mask> <pd_in> <pd_chg> <qc2_in> <qc2_chg> <qc3_in>
 *   off
 *   status   -> non-negative bit field, see OUC_ST_* (ksud prints the number)
 *   skips    -> number of monitor calls skipped on signature/pointer mismatch
 *
 * SukiSU's ksud passes no output buffer to KPM_CTL0, so every answer is the
 * return value. Values are clamped here; userspace can only lower them.
 */

enum ouc_command_kind {
    OUC_INVALID,
    OUC_LEASE,
    OUC_OFF,
    OUC_STATUS,
    OUC_SKIPS,
};

enum {
    OUC_PD = 1,
    OUC_QC2 = 2,
    OUC_QC3 = 4,
    OUC_MASK_ALL = OUC_PD | OUC_QC2 | OUC_QC3,
    OUC_MIN_MA = 500,
    OUC_PD_IN_MAX = 2000,
    OUC_QC2_IN_MAX = 1600,
    OUC_QC3_IN_MAX = 2000,
    OUC_CHG_MAX = 3600,
    OUC_LEASE_VALUES = 7,
};

/* status bit field */
enum {
    OUC_ST_SIG_OK = 1 << 0,
    OUC_ST_HOOKED = 1 << 1,
    OUC_ST_LEASE = 1 << 2,
    OUC_ST_PD = 1 << 3,
    OUC_ST_QC2 = 1 << 4,
    OUC_ST_QC3 = 1 << 5,
    OUC_ST_APPLY_SHIFT = 8,
    OUC_ST_APPLY_MASK = 0x7fffff, /* bits 8..30, wraps */
};

struct ouc_limits {
    unsigned int mask;
    unsigned int pd_in;
    unsigned int pd_chg;
    unsigned int qc2_in;
    unsigned int qc2_chg;
    unsigned int qc3_in;
};

struct ouc_request {
    unsigned int ttl_ms;
    struct ouc_limits limits;
};

static int ouc_equal(const char *input, const char *word)
{
    while (*word && *input == *word) {
        ++input;
        ++word;
    }

    return *input == '\0' && *word == '\0';
}

/* Accept only canonical unsigned decimal tokens that fit in a u32. */
static int ouc_decimal(const char **input, unsigned int *value)
{
    const char *p = *input;
    unsigned int result = 0;

    if (*p < '0' || *p > '9')
        return 0;
    if (*p == '0' && p[1] >= '0' && p[1] <= '9')
        return 0;

    do {
        unsigned int digit = *p - '0';

        if (result > (0xffffffffU - digit) / 10)
            return 0;
        result = result * 10 + digit;
        ++p;
    } while (*p >= '0' && *p <= '9');

    *input = p;
    *value = result;
    return 1;
}

static unsigned int ouc_clamp(unsigned int value, unsigned int min, unsigned int max)
{
    if (value < min)
        return min;
    if (value > max)
        return max;
    return value;
}

static enum ouc_command_kind ouc_parse(const char *input, struct ouc_request *request)
{
    const char *verb = "lease";
    unsigned int values[OUC_LEASE_VALUES];
    unsigned int i;

    /* Every return path leaves the request defined; non-lease commands carry no limits. */
    request->ttl_ms = 0;
    request->limits.mask = 0;
    if (!input)
        return OUC_INVALID;
    if (ouc_equal(input, "off"))
        return OUC_OFF;
    if (ouc_equal(input, "status"))
        return OUC_STATUS;
    if (ouc_equal(input, "skips"))
        return OUC_SKIPS;

    while (*verb) {
        if (*input++ != *verb++)
            return OUC_INVALID;
    }
    for (i = 0; i < OUC_LEASE_VALUES; ++i) {
        if (*input++ != ' ' || !ouc_decimal(&input, &values[i]))
            return OUC_INVALID;
    }
    if (*input || (values[1] & ~OUC_MASK_ALL))
        return OUC_INVALID;

    request->ttl_ms = ouc_clamp(values[0], 1000, 10000);
    request->limits.mask = values[1];
    request->limits.pd_in = ouc_clamp(values[2], OUC_MIN_MA, OUC_PD_IN_MAX);
    request->limits.pd_chg = ouc_clamp(values[3], OUC_MIN_MA, OUC_CHG_MAX);
    request->limits.qc2_in = ouc_clamp(values[4], OUC_MIN_MA, OUC_QC2_IN_MAX);
    request->limits.qc2_chg = ouc_clamp(values[5], OUC_MIN_MA, OUC_CHG_MAX);
    request->limits.qc3_in = ouc_clamp(values[6], OUC_MIN_MA, OUC_QC3_IN_MAX);
    return OUC_LEASE;
}

#endif
