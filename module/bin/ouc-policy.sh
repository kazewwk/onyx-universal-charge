# SPDX-License-Identifier: GPL-2.0-or-later
# Read-only sampling and policy, also sourceable by the host checks.
#
# OUC only ever raises the Buck "per charger type" defaults for three types
# (plain PD fixed, QC2, QC3 class A) and only below the ceilings compiled into
# the KPM. Every other vote (thermal, JEITA, FFC, protections) is untouched and
# MCA keeps taking the minimum, so stock thermal still lowers the current.

ouc_nl='
'

# Temperature tiers. Battery in 0.1 degC, connector in milli-degC (kernel units).
# Going down is immediate; going up needs the *_CLR value and OUC_UP_DELAY_S.
OUC_BATT_STOP=420        # >= 42.0: stock (task red line 5)
OUC_BATT_STOP_CLR=405
OUC_BATT_MID=380         # >= 38.0: mid tier
OUC_BATT_MID_CLR=365
OUC_BATT_COLD=150        # < 15.0: stock (DT ffc_temp_low)
OUC_BATT_COLD_CLR=170
OUC_CONN_STOP=50000      # >= 50.0: stock (task red line 5)
OUC_CONN_STOP_CLR=48000
OUC_CONN_MID=42000       # >= 42.0: mid tier
OUC_CONN_MID_CLR=40000
OUC_SOC_STOP=80          # >= 80 %: stock (task red line 5)
OUC_UP_DELAY_S=30
# Xiaomi chargers read as plain PD until verification finishes, so plain PD
# must persist for a while with no Xiaomi signal before OUC acts.
OUC_PD_STABLE_S=30
OUC_QC_STABLE_S=20
# A 9 V source sagging this low is collapsing (MCA's own non-compliant QC
# check uses 7.2 V); four such samples in 60 s end boosting for this plug-in.
OUC_VBUS_COLLAPSE_UV=7600000
OUC_XM_SVID=2717

# Per tier input / battery current (mA). Tier 2 = full, 1 = mid, 0 = stock.
# Stock values: PD 1600/3000, QC2 1200/2600, QC3 1600/3600 (chg_hvdcp3 is
# already the Buck maximum, so OUC never touches it).
ouc_tier_values() {
    case $1 in
        2) t_pd_in=2000 t_pd_chg=3600 t_qc2_in=1600 t_qc2_chg=3600 t_qc3_in=2000 ;;
        1) t_pd_in=1800 t_pd_chg=3300 t_qc2_in=1400 t_qc2_chg=3300 t_qc3_in=1800 ;;
        *) t_pd_in=1600 t_pd_chg=3000 t_qc2_in=1200 t_qc2_chg=2600 t_qc3_in=1600 ;;
    esac
}

ouc_read() {
    value=
    IFS= read -r value 2>/dev/null < "$1" || [ -n "$value" ]
}

ouc_read_text() {
    local line separator=
    value=
    {
        while IFS= read -r line || [ -n "$line" ]; do
            value=$value$separator$line
            separator=$ouc_nl
        done
    } 2>/dev/null < "$1"
}

ouc_uint() {
    case $1 in
        ''|*[!0-9]*|0?*) return 1 ;;
    esac
    [ "${#1}" -le 9 ]
}

ouc_read_num() {
    ouc_read "$1"
    ouc_uint "${value#-}" || value=
}

# conn_therm is required; conn_therm2 is used when present. A duplicate type
# makes the reading ambiguous, which blocks boosting.
ouc_find_conn_temp() {
    local zone
    conn_path=
    conn2_path=
    for zone in "$1"/class/thermal/thermal_zone*; do
        ouc_read "$zone/type" || continue
        case $value in
            conn_therm)
                if [ -z "$conn_path" ]; then conn_path=$zone/temp; else conn_path=/ouc-ambiguous; fi ;;
            conn_therm2)
                if [ -z "$conn2_path" ]; then conn2_path=$zone/temp; else conn2_path=/ouc-ambiguous; fi ;;
        esac
    done
}

# MCA reports input suspend in two places. suspend_status is the OR of all
# suspend votes; input_suspend lists the individual votes and is EMPTY when no
# client has voted, which is the normal state on the device. v0.1.2 required
# input_suspend to read "0", so the empty list read as "unknown" and OUC never
# boosted. Now: suspend_status 1 or any "... 1" vote -> suspended; an
# unrecognised vote line -> unknown. Because an aggregate of 0 can also mean
# "no backend voted", boosting additionally needs live evidence: the battery
# is charging, VBUS carries current, and the Buck input limit reads back > 0.
# Sets input_suspend to 0 (clear), 1 (suspended) or empty (unknown) and
# suspend_note to the reason shown while unknown.
ouc_sample_suspend() {
    local iface=$1 ps=$2 votes detail limit
    suspend_note='暂停状态不可确认：按原厂策略'
    input_suspend=
    ouc_read_text "$iface/suspend_status" || return 0
    case $value in 1) input_suspend=1; return 0 ;; 0) ;; *) return 0 ;; esac
    ouc_read_text "$iface/input_suspend" || return 0
    # Walk the lines with parameter expansion: a here-document would make mksh
    # create a temporary file on every sample.
    votes=$value
    while :; do
        detail=${votes%%"$ouc_nl"*}
        case $detail in
            ''|0|*' eff_client:'*' 0') ;;
            1|*' eff_client:'*' 1') input_suspend=1; return 0 ;;
            *) return 0 ;;
        esac
        case $votes in *"$ouc_nl"*) votes=${votes#*"$ouc_nl"} ;; *) break ;; esac
    done
    suspend_note='尚未确认持续充电：按原厂策略'
    ouc_read "$ps/battery/status" && [ "$value" = Charging ] || return 0
    [ "$usb_online" = 1 ] && ouc_uint "$ibus_ua" && [ "$ibus_ua" -gt 0 ] || return 0
    suspend_note='输入限流回读未确认：按原厂策略'
    limit=$iin_limit
    limit=${limit#"${limit%%[! 	]*}"}
    limit=${limit%"${limit##*[! 	]}"}
    case $limit in *"$ouc_nl"*) return 0 ;; 'buck eff_client:'*' '*) ;; *) return 0 ;; esac
    ouc_uint "${limit##* }" && [ "${limit##* }" -gt 0 ] || return 0
    input_suspend=0
}

ouc_sample() {
    local ps="$1/class/power_supply"
    local qb="$1/class/qcom-battery"
    local auth="${3}mca_strategy_pd_auth"
    local iface="${3}mca_charge_interface"

    ouc_read "$ps/usb/online"; usb_online=$value
    ouc_read_num "$ps/usb/voltage_now"; vbus_uv=$value
    ouc_read_num "$ps/usb/current_now"; ibus_ua=$value
    ouc_read_num "$ps/battery/voltage_now"; batt_uv=$value
    ouc_read_num "$ps/battery/current_now"; batt_ua=$value
    ouc_read_num "$ps/battery/temp"; batt_temp=$value
    ouc_read_num "$ps/battery/capacity"; capacity=$value
    ouc_read "$ps/battery/health"; health=$value

    conn_temp=
    ouc_read_num "$2"; conn1=$value
    if [ -n "$4" ]; then
        ouc_read_num "$4"; conn2=$value
        if [ -n "$conn1" ] && [ -n "$conn2" ]; then
            conn_temp=$conn1
            [ "$conn2" -le "$conn_temp" ] || conn_temp=$conn2
        fi
    else
        conn_temp=$conn1
    fi

    ouc_read "$qb/real_type"; real_type=$value
    ouc_read "$qb/pd_verifed"; pd_verified=$value
    ouc_read "$auth/verify_process"; verify_process=$value
    ouc_read "$auth/verified"; verified=$value
    ouc_read "$auth/adapter_svid"; adapter_svid=$value
    ouc_read_text "$iface/iin_limit"; iin_limit=$value
    ouc_sample_suspend "$iface" "$ps"
    ouc_read_text "$iface/ichg_limit"; ichg_limit=$value
    ouc_read_text "${3}mca_charger_thermal/wired_ctrl_limit"; wired_ctrl_limit=$value
}

ouc_uptime() {
    now=
    IFS=' ' read -r now _ 2>/dev/null < "$1" || { now=; return 1; }
    now=${now%%.*}
    ouc_uint "$now" || { now=; return 1; }
}

# Any sign of a Xiaomi charger: verification running or done, or the Xiaomi
# PD SVID. Latched by ouc_decide until the cable is removed.
ouc_xm_signal() {
    local flag
    for flag in "$verify_process" "$verified" "$pd_verified"; do
        if ouc_uint "$flag" && [ "$flag" -gt 0 ]; then
            return 0
        fi
    done
    case $adapter_svid in
        "$OUC_XM_SVID"|0x"$OUC_XM_SVID") return 0 ;;
    esac
    return 1
}

ouc_auth_readable() {
    ouc_uint "$verify_process" && ouc_uint "$verified" && ouc_uint "$pd_verified"
}

ouc_record_collapse() {
    local stamp
    # One low sample per leased loop counts as an event; the list holds at
    # most four validated uptime values.
    set -- $collapse_times
    collapse_times=
    for stamp do
        if [ "$((now - stamp))" -lt 60 ]; then
            collapse_times="$collapse_times $stamp"
        fi
    done
    collapse_times="$collapse_times $now"
    set -- $collapse_times
    if [ "$#" -ge 4 ]; then
        cooldown=1
        collapse_times=
    fi
}

# Highest tier the battery allows, given the current tier (hysteresis).
ouc_batt_cap() {
    local b=$batt_temp cur=$1
    if [ "$b" -ge "$OUC_BATT_STOP" ] || [ "$b" -lt "$OUC_BATT_COLD" ]; then
        batt_cap=0
    elif [ "$cur" = 0 ] && { [ "$b" -ge "$OUC_BATT_STOP_CLR" ] || [ "$b" -lt "$OUC_BATT_COLD_CLR" ]; }; then
        batt_cap=0
    elif [ "$b" -ge "$OUC_BATT_MID" ]; then
        batt_cap=1
    elif [ "$cur" -le 1 ] && [ "$b" -ge "$OUC_BATT_MID_CLR" ]; then
        batt_cap=1
    else
        batt_cap=2
    fi
}

ouc_conn_cap() {
    local c=$conn_temp cur=$1
    if [ "$c" -ge "$OUC_CONN_STOP" ]; then
        conn_cap=0
    elif [ "$cur" = 0 ] && [ "$c" -ge "$OUC_CONN_STOP_CLR" ]; then
        conn_cap=0
    elif [ "$c" -ge "$OUC_CONN_MID" ]; then
        conn_cap=1
    elif [ "$cur" -le 1 ] && [ "$c" -ge "$OUC_CONN_MID_CLR" ]; then
        conn_cap=1
    else
        conn_cap=2
    fi
}

ouc_fmt_decic() { printf '%s.%s' "$(($1 / 10))" "$(($1 % 10))"; }
ouc_fmt_millic() { printf '%s.%s' "$(($1 / 1000))" "$(($1 % 1000 / 100))"; }

# Update the thermal tier (state: tier, up_since). Needs readable temperatures.
ouc_update_tier() {
    local cur=${tier:-2} target
    ouc_batt_cap "$cur"
    ouc_conn_cap "$cur"
    target=$batt_cap
    [ "$conn_cap" -ge "$target" ] || target=$conn_cap

    if [ -z "$tier" ] || [ "$target" -lt "$cur" ]; then
        tier=$target
        up_since=
    elif [ "$target" -gt "$cur" ]; then
        [ -n "$up_since" ] || up_since=$now
        if [ "$((now - up_since))" -ge "$OUC_UP_DELAY_S" ]; then
            tier=$target
            up_since=
        fi
    else
        up_since=
    fi

    tier_note=
    if [ "$batt_temp" -lt "$OUC_BATT_COLD" ] || { [ "$tier" = 0 ] && [ "$batt_temp" -lt "$OUC_BATT_COLD_CLR" ]; }; then
        tier_note="电池 $(ouc_fmt_decic "$batt_temp") ℃ 偏低"
    elif [ "$batt_cap" -lt 2 ] && [ "$batt_cap" -le "$conn_cap" ]; then
        tier_note="电池 $(ouc_fmt_decic "$batt_temp") ℃"
    elif [ "$conn_cap" -lt 2 ]; then
        tier_note="接口 $(ouc_fmt_millic "$conn_temp") ℃"
    elif [ -n "$up_since" ]; then
        tier_note="温度回落，$((OUC_UP_DELAY_S - (now - up_since))) 秒后升档"
    fi
}

ouc_reset_attach() {
    cooldown=0
    collapse_times=
    xm_seen=0
    type_seen=
    type_since=
    tier=
    up_since=
}

# Inputs: sampled values, now, mode, pd/qc2/qc3, tier_max, cap_in_ma, state variables
# (cooldown, collapse_times, xm_seen, type_seen, type_since, tier, up_since,
# lease_active, lease_until). Outputs: desired_mask, reason, tier, eff_tier and the
# lease values l_pd_in l_pd_chg l_qc2_in l_qc2_chg l_qc3_in.
ouc_decide() {
    local category= stable=0 need
    desired_mask=0
    eff_tier=
    tier_note=
    [ "$usb_online" = 0 ] && ouc_reset_attach

    if [ "$usb_online" = 1 ] && [ -n "$now" ]; then
        ouc_xm_signal && xm_seen=1
        if [ "$real_type" != "$type_seen" ]; then
            type_seen=$real_type
            type_since=$now
        fi
        stable=$((now - type_since))
    fi

    if [ "$mode" != auto ]; then
        reason='自动优化已关闭'
    elif [ "$usb_online" = 0 ]; then
        reason='未连接有线充电器'
    elif [ "$usb_online" != 1 ]; then
        reason='USB 连接状态不可读'
    elif [ -z "$now" ]; then
        reason='系统单调时钟不可读'
    else
        if [ "$cooldown" = 0 ] && [ "$lease_active" = 1 ] && [ "$now" -lt "$lease_until" ] &&
            ouc_uint "$vbus_uv" && [ "$vbus_uv" -lt "$OUC_VBUS_COLLAPSE_UV" ]; then
            ouc_record_collapse
        fi

        case $real_type in
            PD) category=pd need=$OUC_PD_STABLE_S ;;
            HVDCP) category=qc2 need=$OUC_QC_STABLE_S ;;
            HVDCP_3) category=qc3 need=$OUC_QC_STABLE_S ;;
        esac

        if [ "$cooldown" = 1 ]; then
            reason='60 秒内 VBUS 低于 7.6 V 达 4 次，本次插入不再提升'
        elif [ "$real_type" = PD_PPS ]; then
            reason='PPS / 小米快充：原厂策略，OUC 不介入'
        elif [ "$xm_seen" = 1 ]; then
            reason='检测到小米充电器：原厂策略，OUC 不介入'
        elif [ -z "$real_type" ]; then
            reason='充电器类型不可读'
        elif [ -z "$category" ]; then
            reason="类型 $real_type：原厂策略"
        elif [ "$category" = pd ] && ! ouc_auth_readable; then
            reason='PD 认证状态不可读'
        elif [ -z "$batt_temp" ]; then
            reason='电池温度不可读'
        elif [ -z "$conn_temp" ]; then
            reason='接口温度不可读'
        elif ! ouc_uint "$capacity"; then
            reason='SOC 不可读'
        elif [ "$capacity" -ge "$OUC_SOC_STOP" ]; then
            reason="SOC $capacity% ≥ $OUC_SOC_STOP%：原厂策略"
        elif [ "$health" != Good ]; then
            reason="电池健康状态为 ${health:-未知}"
        elif [ "$input_suspend" = 1 ]; then
            reason='驱动报告输入已暂停：按原厂策略'
        elif [ "$input_suspend" != 0 ]; then
            reason=${suspend_note:-暂停状态不可确认：按原厂策略}
        elif ! ouc_uint "$vbus_uv"; then
            reason='VBUS 不可读'
        else
            ouc_update_tier
            if [ "$category:$pd" = pd:0 ] || [ "$category:$qc2" = qc2:0 ] || [ "$category:$qc3" = qc3:0 ]; then
                reason='该协议的优化已关闭'
            elif [ "$stable" -lt "$need" ]; then
                reason="等待充电器类型稳定（$((need - stable)) 秒）"
            elif [ "$tier" = 0 ]; then
                reason="${tier_note:-温度条件不满足}：原厂策略"
            else
                case $category in
                    pd) desired_mask=1 ;;
                    qc2) desired_mask=2 ;;
                    qc3) desired_mask=4 ;;
                esac
                # The user may cap the tier (选档); temperature can still lower it.
                eff_tier=$tier
                [ "${tier_max:-2}" -ge "$eff_tier" ] || eff_tier=$tier_max
                if [ "$eff_tier" = 2 ]; then reason='满档'; else reason='中档'; fi
                if [ -n "$tier_note" ]; then
                    reason="$reason（$tier_note）"
                elif [ "$eff_tier" -lt "$tier" ]; then
                    reason="$reason（手动选档）"
                fi
            fi
        fi
    fi

    ouc_tier_values "${eff_tier:-0}"
    [ "$desired_mask" != 0 ] || ouc_tier_values 0
    l_pd_in=$t_pd_in l_pd_chg=$t_pd_chg l_qc2_in=$t_qc2_in l_qc2_chg=$t_qc2_chg l_qc3_in=$t_qc3_in
    if [ -n "$cap_in_ma" ]; then
        [ "$l_pd_in" -le "$cap_in_ma" ] || l_pd_in=$cap_in_ma
        [ "$l_qc2_in" -le "$cap_in_ma" ] || l_qc2_in=$cap_in_ma
        [ "$l_qc3_in" -le "$cap_in_ma" ] || l_qc3_in=$cap_in_ma
    fi
}

ouc_json_text() {
    local rest=$1 tail char
    case $rest in
        *[\"\\[:cntrl:]]*) ;;
        *) printf '"%s"' "$rest"; return ;;
    esac
    printf '"'
    while [ -n "$rest" ]; do
        tail=${rest#?}
        char=${rest%"$tail"}
        rest=$tail
        case $char in
            '"') printf '\\"' ;;
            '\') printf '\\\\' ;;
            [[:cntrl:]]) printf '\\u%04x' "'$char" ;;
            *) printf '%s' "$char" ;;
        esac
    done
    printf '"'
}

ouc_json_string_field() {
    printf ',"%s":' "$1"
    ouc_json_text "$2"
}

# $1 = active (true/false). Lease values are reported only while active.
ouc_status_json() {
    local cur_in=null cur_chg=null
    if [ "$1" = true ]; then
        case $desired_mask in
            1) cur_in=$l_pd_in cur_chg=$l_pd_chg ;;
            2) cur_in=$l_qc2_in cur_chg=$l_qc2_chg ;;
            4) cur_in=$l_qc3_in cur_chg=3600 ;;
        esac
    fi
    printf '{"sample_uptime_s":%s,"active":%s,"cooldown":%s' "${now:-null}" "$1" "${cooldown:-0}"
    printf ',"tier":%s,"boost_in_ma":%s,"boost_chg_ma":%s' "${eff_tier:-${tier:-null}}" "$cur_in" "$cur_chg"
    ouc_json_string_field reason "$reason"
    printf ',"usb_online":%s,"vbus_uv":%s,"ibus_ua":%s' "${usb_online_num:-null}" "${vbus_uv:-null}" "${ibus_ua:-null}"
    printf ',"batt_uv":%s,"batt_ua":%s,"capacity":%s' "${batt_uv:-null}" "${batt_ua:-null}" "${capacity:-null}"
    printf ',"batt_temp_decic":%s,"conn_temp_millic":%s' "${batt_temp:-null}" "${conn_temp:-null}"
    ouc_json_string_field real_type "$real_type"
    ouc_json_string_field health "$health"
    ouc_json_string_field iin_limit "$iin_limit"
    ouc_json_string_field ichg_limit "$ichg_limit"
    ouc_json_string_field wired_ctrl_limit "$wired_ctrl_limit"
    printf '}\n'
}
