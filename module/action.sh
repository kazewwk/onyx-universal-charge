#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}
. "$OUC_MODULE/bin/ouc-common.sh"

# oucd 0.4 prints these lines itself (`ctl summary`); the parsing below is the
# fallback for a daemon binary without it.
if [ -x "$OUC_MODULE/bin/oucd" ] && oucd_summary=$("$OUC_MODULE/bin/oucd" ctl summary 2>/dev/null) &&
    [ -n "$oucd_summary" ]; then
    printf '%s\n' "$oucd_summary"
elif [ -x "$OUC_MODULE/bin/oucd" ] && oucd_status=$("$OUC_MODULE/bin/oucd" ctl status); then
    # ctl status serializes the top-level state directly before the timestamp.
    oucd_state=$(printf '%s\n' "$oucd_status" | sed -n 's/.*"state":"\([^"]*\)","ts":[0-9].*/\1/p')
    oucd_power=$(printf '%s\n' "$oucd_status" | sed -n 's/.*"charger":{[^}]*"power_mw":\([-0-9][0-9]*\)[,}].*/\1/p')
    oucd_limiter=$(printf '%s\n' "$oucd_status" | sed -n 's/.*"limiter":"\([^"]*\)".*/\1/p')
    case $oucd_state in
        idle) oucd_state='待机' ;;
        full) oucd_state='场景电流上限' ;;
        regulating) oucd_state='调节中' ;;
        holding) oucd_state='保持电流' ;;
        bypass) oucd_state='旁路供电' ;;
        guard) oucd_state='硬温度保护' ;;
        fallback) oucd_state='兜底限流' ;;
        stock) oucd_state='原厂模式' ;;
        disabled) oucd_state='模块停用' ;;
    esac
    case $oucd_status in
        *'"state":"stopped"'*) oucd_state='守护进程未运行' ;;
    esac
    case $oucd_limiter in
        batt) oucd_limiter='电池' ;;
        chg) oucd_limiter='充电芯片' ;;
        conn) oucd_limiter='USB 接口' ;;
        skin) oucd_limiter='机身' ;;
        soc) oucd_limiter='高电量' ;;
        max) oucd_limiter='场景电流上限' ;;
        envelope) oucd_limiter='兜底曲线' ;;
        none) oucd_limiter='无' ;;
    esac
    [ -z "$oucd_power" ] || oucd_power="$oucd_power mW"
    printf '智能温控 %s · 输入功率 %s · 限制因素 %s\n' \
        "${oucd_state:-—}" "${oucd_power:-—}" "${oucd_limiter:-—}"
    # Boost (KPM lease): first "lease" / "reason" after "kpm", once the nested
    # "qc3b" object (no braces inside) is cut out; keys come sorted.
    kpm_part=${oucd_status#*\"kpm\":}
    if [ "$kpm_part" != "$oucd_status" ]; then
        qc3b_open='"qc3b":{'
        qc3b_part=
        case $kpm_part in
            *"$qc3b_open"*)
                qc3b_rest=${kpm_part#*"$qc3b_open"}
                qc3b_part=${qc3b_rest%%'}'*}
                kpm_part=${kpm_part%%"$qc3b_open"*}${qc3b_rest#*'}'}
                ;;
        esac
        boost_lease=${kpm_part#*\"lease\":}
        boost_lease=${boost_lease%%[,\}]*}
        boost_reason=${kpm_part#*\"reason\":\"}
        boost_reason=${boost_reason%%\"*}
        [ "$boost_lease" = true ] && boost_state='正在提升' || boost_state='未提升'
        printf '快充提升 %s · %s\n' "$boost_state" "${boost_reason:-—}"
        if [ -n "$qc3b_part" ]; then
            qc3b_active=${qc3b_part#*\"active\":}
            qc3b_active=${qc3b_active%%,*}
            qc3b_lease=${qc3b_part#*\"lease\":}
            qc3b_lease=${qc3b_lease%%,*}
            qc3b_delta=${qc3b_part#*\"delta_mv\":}
            qc3b_delta=${qc3b_delta%%,*}
            case $qc3b_delta in ''|*[!0-9]*) qc3b_delta='—' ;; esac
            qc3b_reason=${qc3b_part#*\"reason\":\"}
            qc3b_reason=${qc3b_reason%%\"*}
            if [ "$qc3b_active" = true ]; then
                printf 'QC3 B 升压 已抬高 %s mV · %s\n' "$qc3b_delta" "${qc3b_reason:-—}"
            elif [ "$qc3b_lease" = true ]; then
                printf 'QC3 B 升压 待命 · %s\n' "${qc3b_reason:-—}"
            fi
        fi
    fi
else
    printf '%s\n' 'oucd 未运行或无响应。'
fi
