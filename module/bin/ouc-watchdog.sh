#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Started by service.sh outside any app. Every 30 s: if the module is enabled
# and the oucd supervisor is gone (killed, or its cgroup was cleared), start it
# again. It does not restart a supervisor that gave up after repeated oucd
# crashes; starting it by hand (WebUI) clears that state.

[ "$#" -eq 0 ] || exit 2
if [ "${OUC_DETACHED:-0}" != 1 ] && command -v setsid >/dev/null 2>&1; then
    export OUC_DETACHED=1
    exec setsid /system/bin/sh "$0"
fi
OUC_MODULE=${0%/*}/..
. "$OUC_MODULE/bin/ouc-common.sh"
ouc_detach

umask 077
mkdir -p "$OUC_DIR" || exit 1
exec 6>"$OUC_DIR/watchdog.lock" || exit 1
ouc_flock 6 -n -x || exit 0

ouc_watchdog_check() {
    [ ! -e "$OUC_MODULE/disable" ] && [ ! -e "$OUC_MODULE/remove" ] || return 0
    [ -x "$OUC_MODULE/bin/oucd" ] || return 0
    [ ! -e "$OUC_DIR/oucd.gave_up" ] || return 0
    ouc_supervisor_running && return 0
    ouc_log 'oucd 监护进程不在，看门狗已重启' || :
    nohup /system/bin/sh "$OUC_MODULE/bin/oucd-supervisor.sh" </dev/null >/dev/null 2>&1 &
}

while :; do
    sleep 30
    ( ouc_watchdog_check ) 6>&-
done
