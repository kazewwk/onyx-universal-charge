#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}
. "$OUC_MODULE/bin/ouc-common.sh"

if [ -x "$OUC_MODULE/bin/oucd" ] && oucd_status=$("$OUC_MODULE/bin/oucd" ctl status); then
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
fi

ouc_find_conn_temp "$OUC_SYS"
ouc_collect
ouc_state='原厂策略'
if ouc_load_config && ouc_cached_status; then
    case $status_line in
        *'"active":true,'*) ouc_state='OUC 已介入' ;;
    esac
fi
printf 'OUC %s\n类型 %s · SOC %s%% · 电池温度 %s × 0.1 ℃\nVBUS %s µV · IBUS %s µA · 接口 %s m℃\n温控档位 %s\n输入 %s\n电池 %s\n' \
    "$ouc_state" "${real_type:-—}" "${capacity:-—}" "${batt_temp:-—}" \
    "${vbus_uv:-—}" "${ibus_ua:-—}" "${conn_temp:-—}" "${wired_ctrl_limit:-—}" \
    "${iin_limit:-—}" "${ichg_limit:-—}"
