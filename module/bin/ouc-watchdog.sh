#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Started once per boot by service.sh, outside any app. If the daemon goes
# away while automatic mode is on in this boot session (killed by a cleaner,
# low memory, a crash), start it again. It never turns automatic mode on by
# itself: "disable", "restore" and "persist off + reboot" all end the session.

[ "$#" -eq 0 ] || exit 2
if [ "${OUC_DETACHED:-0}" != 1 ] && command -v setsid >/dev/null 2>&1; then
    export OUC_DETACHED=1
    exec setsid /system/bin/sh "$0"
fi
OUC_MODULE=${0%/*}/..
. "$OUC_MODULE/bin/ouc-common.sh"
. "$OUC_MODULE/bin/ouc-lifecycle.sh"
ouc_detach

umask 077
mkdir -p "$OUC_DIR" || exit 1
exec 6>"$OUC_DIR/watchdog.lock" || exit 1
ouc_flock 6 -n -x || exit 0

ouc_watchdog_check() {
    if [ -e "$OUC_MODULE/disable" ] || [ -e "$OUC_MODULE/remove" ]; then
        return 0
    fi
    ouc_session_active || return 0
    ouc_daemon_running && return 0
    ouc_load_config && [ "$mode" = auto ] || return 0
    ouc_control_lock 2>/dev/null || return 0
    # Re-check under the lock: a concurrent disable clears the session first.
    if ouc_session_active && ! ouc_daemon_running && ouc_load_config && [ "$mode" = auto ]; then
        ouc_log '守护进程意外退出，看门狗已重启'
        ouc_enable || ouc_log '看门狗重启守护进程失败'
    fi
}

while :; do
    sleep 30
    # Subshell: the control lock (fd 8) is released when it exits, and the
    # restarted daemon must not inherit our own lock (fd 6).
    ( ouc_watchdog_check ) 6>&-
done
