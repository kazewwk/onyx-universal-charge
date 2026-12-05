/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef OUC_CONTROL_H
#define OUC_CONTROL_H

/*
 * Control commands (one string, as `ksud kpm control ouc "<cmd>"` passes it):
 *   lease <ttl_ms> <mask> <pd_in> <pd_chg> <qc2_in> <qc2_chg> <qc3_in>
 *            Buck defaults; values clamped to the OUC_*_MAX caps below
 *   qc3b <ttl_ms> <vmax_mv> <ibus_ma> <pmax_mw>
 *            QC3 B charge pump assist; ttl 1..8000, vmax 8000..9500,
 *            ibus 1000..2500, pmax 10000..22000, anything else is rejected
 *   qc3b off clear the QC3 B lease (the Buck lease is untouched)
 *   off      clear both leases
 *   status   -> non-negative bit field, see OUC_ST_* (ksud prints the number)
 *   skips    -> number of hook calls skipped on signature/pointer mismatch
 *   qc3b-info -> non-negative word, see ouc_qc3b_info(): bits 0..7 assist
 *            delta (cur - base) / 20 mV, 8..15 last VBUS / 50 mV, 16..23 last
 *            IBUS / 25 mA (both 0 when the last round took no readings or
 *            they are older than 3 s), 24..29 reason of the last decision
 *            (OUC_QC3B_R_*)
 *   version  -> OUC_KPM_VERSION_CODE, major * 10000 + minor * 100 + patch
 *            (0.2.4 -> 204); answered with or without the QC3 B hook
 *
 * Without the QC3 B regulation hook (symbols missing or hook failed), the
 * three qc3b commands return -EINVAL, which oucd reads as "patch does not
 * support QC3 B" (see ouc_supported()); `off` still answers 0.
 *
 * SukiSU's ksud passes no output buffer to KPM_CTL0, so every answer is the
 * return value. Values are checked here and clamped again in the kernel;
 * userspace can only lower them.
 */

/* KPM version: KPM_VERSION() string and the `version` answer come from these. */
#define OUC_KPM_MAJOR 0
#define OUC_KPM_MINOR 2
#define OUC_KPM_PATCH 4
#define OUC_KPM_STR_(x) #x
#define OUC_KPM_STR(x) OUC_KPM_STR_(x)
#define OUC_KPM_VERSION_STRING \
    OUC_KPM_STR(OUC_KPM_MAJOR) "." OUC_KPM_STR(OUC_KPM_MINOR) "." OUC_KPM_STR(OUC_KPM_PATCH)
#define OUC_KPM_VERSION_CODE (OUC_KPM_MAJOR * 10000 + OUC_KPM_MINOR * 100 + OUC_KPM_PATCH)

enum ouc_command_kind {
    OUC_INVALID,
    OUC_LEASE,
    OUC_OFF,
    OUC_STATUS,
    OUC_SKIPS,
    OUC_QC3B,
    OUC_QC3B_OFF,
    OUC_QC3B_INFO,
    OUC_VERSION,
};

enum {
    OUC_PD = 1,
    OUC_QC2 = 2,
    OUC_QC3 = 4,
    OUC_MASK_ALL = OUC_PD | OUC_QC2 | OUC_QC3,
    OUC_MIN_MA = 500,
    OUC_PD_IN_MAX = 3000,
    OUC_QC2_IN_MAX = 2000,
    OUC_QC3_IN_MAX = 2000,
    OUC_CHG_MAX = 4000,
    OUC_LEASE_VALUES = 7,
};

/* qc3b lease ranges; out-of-range requests are rejected, not clamped */
enum {
    OUC_QC3B_TTL_MIN = 1,
    OUC_QC3B_TTL_MAX = 8000,
    OUC_QC3B_VMAX_MIN = 8000,
    OUC_QC3B_VMAX_MAX = 9500,
    OUC_QC3B_IBUS_MIN = 1000,
    OUC_QC3B_IBUS_MAX = 2500,
    OUC_QC3B_PMAX_MIN = 10000,
    OUC_QC3B_PMAX_MAX = 22000,
    OUC_QC3B_VALUES = 4,
};

/* status bit field */
enum {
    OUC_ST_SIG_OK = 1 << 0,
    OUC_ST_HOOKED = 1 << 1,
    OUC_ST_LEASE = 1 << 2,
    OUC_ST_PD = 1 << 3,
    OUC_ST_QC2 = 1 << 4,
    OUC_ST_QC3 = 1 << 5,
    OUC_ST_QC3B_LEASE = 1 << 6,
    OUC_ST_QC3B_ACTIVE = 1 << 7, /* VBUS raised above the session base */
    OUC_ST_APPLY_SHIFT = 8,
    OUC_ST_APPLY_MASK = 0x7fffff, /* bits 8..30, wraps */
};

/* qc3b-info reason of the last QC3 B decision (bits 24..29) */
enum {
    OUC_QC3B_R_NONE = 0,           /* no data (no recent call) */
    OUC_QC3B_R_NO_LEASE = 1,       /* not leased */
    OUC_QC3B_R_NOT_QC3B = 2,       /* not QC3 B / not platform QC */
    OUC_QC3B_R_SIGNATURE = 3,      /* DT signature or layout witness mismatch */
    OUC_QC3B_R_NOT_REGULATING = 4, /* charge pump path not regulating */
    OUC_QC3B_R_STOCK_STEPPED = 5,  /* stock changed cur_adp_volt this call */
    OUC_QC3B_R_INTERVAL = 6,       /* too soon after our last step (2 s up, next round but one down) */
    OUC_QC3B_R_READ_FAILED = 7,    /* reading or set_volt failed */
    OUC_QC3B_R_UP = 8,             /* stepped up */
    OUC_QC3B_R_DOWN_BUS = 9,       /* stepped down (raised only): IBUS, power or VBUS cap */
    OUC_QC3B_R_DOWN_BATT = 10,     /* stepped down (raised only): battery voltage or current */
    OUC_QC3B_R_HOLD = 11,          /* hold (a limit is reached); since 0.2.1 split into 14..19, not emitted */
    OUC_QC3B_R_RETURN = 12,        /* stepping back to the base voltage (raised only) */
    OUC_QC3B_R_VBUS_MISMATCH = 13, /* measured VBUS disagrees with cur_adp_volt: no up step */
    /*
     * hold: the first limit without room for one more step, checked in this
     * order; since 0.2.2 also a down limit (in brackets) while not raised,
     * where there is nothing to step down
     */
    /* under 100 mV from cur_adp_volt to vmax, or a short step onto vmax not followed (cur > vmax, VBUS > vmax + 200) */
    OUC_QC3B_R_HOLD_VMAX = 14,
    OUC_QC3B_R_HOLD_IBUS = 15,     /* IBUS + gain > IBUS cap, 0.2.2: cap + 50 (IBUS > cap + 100) */
    OUC_QC3B_R_HOLD_POWER = 16,    /* (VBUS + 200) x (IBUS + gain) > pmax - 500 mW (VBUS x IBUS > pmax) */
    OUC_QC3B_R_HOLD_IBAT = 17,     /* IBAT + 2 gain >= IBAT cap: DT, div2_single vote, temp_max_cur (IBAT > cap) */
    OUC_QC3B_R_HOLD_VBAT = 18,     /* VBAT >= fv - delta_fv - 80 (VBAT >= fv - delta_fv - 30) */
    OUC_QC3B_R_HOLD_NO_FOLLOW = 19, /* two full up steps in a row VBUS did not follow */
    OUC_QC3B_R_RE_ANCHORED = 20,   /* 0.2.1-0.2.2 only, no longer emitted (stale record re-anchored to VBUS) */
    OUC_QC3B_R_RELEASED = 21,      /* two down steps in a row VBUS did not follow: no more steps this session */
    OUC_QC3B_R_EXITED = 22,        /* safe exit: a raised plug left the charge pump (stock quick charge stopped) */
    OUC_QC3B_R_HOLD_SOC = 23,      /* SOC >= 85: no up step (checked after 14, before 15) */
    OUC_QC3B_R_MASK = 0x3f,
};

struct ouc_limits {
    unsigned int mask;
    unsigned int pd_in;
    unsigned int pd_chg;
    unsigned int qc2_in;
    unsigned int qc2_chg;
    unsigned int qc3_in;
};

struct ouc_qc3b_limits {
    unsigned int vmax_mv;
    unsigned int ibus_ma;
    unsigned int pmax_mw;
};

struct ouc_request {
    unsigned int ttl_ms;
    struct ouc_limits limits;
    struct ouc_qc3b_limits qc3b;
};

static inline int ouc_equal(const char *input, const char *word)
{
    while (*word && *input == *word) {
        ++input;
        ++word;
    }

    return *input == '\0' && *word == '\0';
}

/* Consume `word` at the start of *input; leaves *input alone on mismatch. */
static inline int ouc_prefix(const char **input, const char *word)
{
    const char *p = *input;

    while (*word) {
        if (*p++ != *word++)
            return 0;
    }
    *input = p;
    return 1;
}

/* Accept only canonical unsigned decimal tokens that fit in a u32. */
static inline int ouc_decimal(const char **input, unsigned int *value)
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

/* Exactly `count` single-space separated decimals, then the end of input. */
static inline int ouc_values(const char *input, unsigned int *values, unsigned int count)
{
    unsigned int i;

    for (i = 0; i < count; ++i) {
        if (*input++ != ' ' || !ouc_decimal(&input, &values[i]))
            return 0;
    }
    return *input == '\0';
}

static inline unsigned int ouc_clamp(unsigned int value, unsigned int min, unsigned int max)
{
    if (value < min)
        return min;
    if (value > max)
        return max;
    return value;
}

static inline int ouc_in_range(unsigned int value, unsigned int min, unsigned int max)
{
    return value >= min && value <= max;
}

/* Clamp a qc3b lease to the compiled caps (the parser already rejected the rest). */
static inline struct ouc_qc3b_limits ouc_qc3b_clamp(struct ouc_qc3b_limits in)
{
    struct ouc_qc3b_limits out;

    out.vmax_mv = ouc_clamp(in.vmax_mv, OUC_QC3B_VMAX_MIN, OUC_QC3B_VMAX_MAX);
    out.ibus_ma = ouc_clamp(in.ibus_ma, OUC_QC3B_IBUS_MIN, OUC_QC3B_IBUS_MAX);
    out.pmax_mw = ouc_clamp(in.pmax_mw, OUC_QC3B_PMAX_MIN, OUC_QC3B_PMAX_MAX);
    return out;
}

static inline unsigned int ouc_saturate_byte(int value, int unit)
{
    if (value <= 0)
        return 0;
    value /= unit;
    return value > 255 ? 255U : (unsigned int)value;
}

static inline long ouc_qc3b_info(int delta_mv, int vbus_mv, int ibus_ma, int reason)
{
    return (long)(ouc_saturate_byte(delta_mv, 20) | (ouc_saturate_byte(vbus_mv, 50) << 8) |
                  (ouc_saturate_byte(ibus_ma, 25) << 16) |
                  ((unsigned int)(reason & OUC_QC3B_R_MASK) << 24));
}

static inline enum ouc_command_kind ouc_parse(const char *input, struct ouc_request *request)
{
    unsigned int values[OUC_LEASE_VALUES];

    /* Every return path leaves the request defined; only lease/qc3b carry values. */
    request->ttl_ms = 0;
    request->limits.mask = 0;
    request->qc3b.vmax_mv = 0;
    request->qc3b.ibus_ma = 0;
    request->qc3b.pmax_mw = 0;
    if (!input)
        return OUC_INVALID;
    if (ouc_equal(input, "off"))
        return OUC_OFF;
    if (ouc_equal(input, "status"))
        return OUC_STATUS;
    if (ouc_equal(input, "skips"))
        return OUC_SKIPS;
    if (ouc_equal(input, "qc3b off"))
        return OUC_QC3B_OFF;
    if (ouc_equal(input, "qc3b-info"))
        return OUC_QC3B_INFO;
    if (ouc_equal(input, "version"))
        return OUC_VERSION;

    if (ouc_prefix(&input, "qc3b")) {
        if (!ouc_values(input, values, OUC_QC3B_VALUES) ||
            !ouc_in_range(values[0], OUC_QC3B_TTL_MIN, OUC_QC3B_TTL_MAX) ||
            !ouc_in_range(values[1], OUC_QC3B_VMAX_MIN, OUC_QC3B_VMAX_MAX) ||
            !ouc_in_range(values[2], OUC_QC3B_IBUS_MIN, OUC_QC3B_IBUS_MAX) ||
            !ouc_in_range(values[3], OUC_QC3B_PMAX_MIN, OUC_QC3B_PMAX_MAX))
            return OUC_INVALID;
        request->ttl_ms = values[0];
        request->qc3b.vmax_mv = values[1];
        request->qc3b.ibus_ma = values[2];
        request->qc3b.pmax_mw = values[3];
        return OUC_QC3B;
    }

    if (!ouc_prefix(&input, "lease") || !ouc_values(input, values, OUC_LEASE_VALUES) ||
        (values[1] & ~OUC_MASK_ALL))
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

static inline int ouc_is_qc3b_command(enum ouc_command_kind kind)
{
    return kind == OUC_QC3B || kind == OUC_QC3B_OFF || kind == OUC_QC3B_INFO;
}

/* qc3b commands are invalid (-EINVAL) when the KPM has no QC3 B hook; everything else is unaffected. */
static inline enum ouc_command_kind ouc_supported(enum ouc_command_kind kind, int qc3b_hooked)
{
    return !qc3b_hooked && ouc_is_qc3b_command(kind) ? OUC_INVALID : kind;
}

#endif
