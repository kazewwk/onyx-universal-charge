#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}/..
. "$OUC_MODULE/bin/ouc-common.sh"
. "$OUC_MODULE/bin/ouc-lifecycle.sh"

ouc_usage() {
    printf '%s\n' '用法：ouc-ctl.sh status|enable|disable|set pd|qc2|qc3 0|1|set tier 1|2|cap 500–2000|none|persist 0|1|restore|log' >&2
    exit 2
}

case "$#:${1-}" in
    1:status) ouc_status; exit ;;
    1:log)
        {
            [ ! -f "$OUC_DIR/ouc.log.1" ] || tail -n 200 "$OUC_DIR/ouc.log.1"
            [ ! -f "$OUC_DIR/ouc.log" ] || tail -n 200 "$OUC_DIR/ouc.log"
        } | tail -n 200
        exit
        ;;
    1:enable|1:disable|1:restore) ;;
    3:set)
        case "$2:$3" in pd:0|pd:1|qc2:0|qc2:1|qc3:0|qc3:1|tier:1|tier:2) ;; *) ouc_usage ;; esac
        ;;
    2:cap)
        [ "$2" = none ] || ouc_cap_ok "$2" || ouc_usage
        ;;
    2:persist)
        case $2 in 0|1) ;; *) ouc_usage ;; esac
        ;;
    *) ouc_usage ;;
esac

ouc_control_lock || exit 1
if ! ouc_load_config; then
    ouc_defaults
    case $1 in
        disable|restore) ;;
        *) printf '%s\n' 'ouc: 配置无效，请恢复原厂' >&2; exit 1 ;;
    esac
fi

case $1 in
    enable)
        ouc_enable
        ;;
    disable)
        ouc_disable
        ;;
    restore)
        ouc_defaults
        ouc_disable
        ;;
    set)
        case $2 in pd) pd=$3 ;; qc2) qc2=$3 ;; qc3) qc3=$3 ;; tier) tier_max=$3 ;; esac
        ouc_save_config
        ;;
    cap)
        if [ "$2" = none ]; then cap_in_ma=; else cap_in_ma=$2; fi
        ouc_save_config
        ;;
    persist)
        persist=$2
        ouc_save_config
        ;;
esac
