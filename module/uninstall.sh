#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}
. "$OUC_MODULE/bin/ouc-common.sh"

guard=/data/adb/post-fs-data.d/ouc-thermal-guard.sh
restored=1
# Withdraws the votes, the boost lease and the thermal overrides.
if [ -x "$OUC_MODULE/bin/oucd" ]; then
    "$OUC_MODULE/bin/oucd" restore || restored=0
elif [ -s "$OUC_DIR/thermal_installed.list" ]; then
    if [ -f "$guard" ] && { [ -e "$OUC_MODULE/disable" ] || [ -e "$OUC_MODULE/remove" ]; }; then
        /system/bin/sh "$guard" || restored=0
    else
        restored=0
    fi
fi

if IFS= read -r supervisor_pid 2>/dev/null < "$OUC_DIR/oucd-supervisor.pid" &&
    ouc_uint "$supervisor_pid" && [ "$supervisor_pid" -gt 1 ] && ouc_proc_start "$supervisor_pid" &&
    tr '\000' '\n' 2>/dev/null < "$OUC_PROC/$supervisor_pid/cmdline" |
        grep -qFx "$OUC_MODULE/bin/oucd-supervisor.sh"; then
    supervisor_start=$proc_start
    kill -TERM "$supervisor_pid" 2>/dev/null || :
    tries=0
    while ouc_proc_start "$supervisor_pid" && [ "$proc_start" = "$supervisor_start" ]; do
        if [ "$tries" -ge 6 ]; then
            restored=0
            break
        fi
        sleep 1
        tries=$((tries + 1))
    done
fi

# The KPM restores stock values on lease expiry anyway; say so explicitly and
# unload it.
ouc_kpm_control off 2>/dev/null || :
ouc_kpm_unload || :

if [ "$restored" -eq 1 ]; then
    rm -f "$guard" && rm -rf /data/adb/ouc && exit 0
fi
printf '%s\n' '温控回滚未完成，已保留开机回滚脚本和覆盖登记。' >&2
exit 1
