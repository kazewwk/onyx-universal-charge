#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}
. "$OUC_MODULE/bin/ouc-common.sh"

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
