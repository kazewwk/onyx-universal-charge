#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Started by service.sh outside any app. Every 30 s:
#  - if the module is enabled and the oucd supervisor is gone (killed, or its
#    cgroup was cleared), start it again. It does not restart a supervisor that
#    gave up after repeated oucd crashes; starting it by hand (WebUI) clears
#    that state.
#  - if oucd is running but its status stamp has not moved for 6 passes in a
#    row (3 minutes of awake time; counted in passes, so deep sleep never looks
#    like a hang), kill it. The supervisor then withdraws its votes and starts a
#    new one, and counts it like any other crash.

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

pid_file=$OUC_DIR/watchdog.pid
trap 'rm -f "$pid_file" "$pid_file.tmp"' 0
nap=
# A trapped signal waits for a foreground child, so the pass sleeps in the
# background and the shell waits on it.
trap '[ -z "$nap" ] || kill "$nap" 2>/dev/null; exit 0' TERM INT
printf '%s\n' "$$" > "$pid_file.tmp" && mv -f "$pid_file.tmp" "$pid_file" || exit 1

ouc_watchdog_check() {
    [ ! -e "$OUC_MODULE/disable" ] && [ ! -e "$OUC_MODULE/remove" ] || return 0
    [ -x "$OUC_MODULE/bin/oucd" ] || return 0
    [ ! -e "$OUC_DIR/oucd.gave_up" ] || return 0
    ouc_supervisor_running && return 0
    ouc_log 'oucd 监护进程不在，看门狗已重启' || :
    nohup /system/bin/sh "$OUC_MODULE/bin/oucd-supervisor.sh" </dev/null >/dev/null 2>&1 &
}

# Newest status frame of the two runtime directories (oucd moves to the
# fallback when /dev/ouc is not writable): sets status_ts and status_pid.
ouc_status_stamp() {
    local file line ts pid
    status_ts=
    status_pid=
    for file in /dev/ouc/status.json "$OUC_DIR/run/status.json"; do
        line=
        IFS= read -r line 2>/dev/null < "$file" || [ -n "$line" ] || continue
        case $line in *'"ts":'*'"pid":'*) ;; *) continue ;; esac
        # Keys v, ts, daemon{state, pid, ...}: the first "ts" and "pid" are ours.
        ts=${line#*\"ts\":}
        ts=${ts%%[!0-9]*}
        pid=${line#*\"pid\":}
        pid=${pid%%[!0-9]*}
        # Epoch seconds: 10 digits, still inside mksh's 32-bit arithmetic.
        case $ts in ''|*[!0-9]*) continue ;; esac
        [ "${#ts}" -le 10 ] || continue
        if [ -z "$status_ts" ] || [ "$ts" -gt "$status_ts" ]; then
            status_ts=$ts
            status_pid=$pid
        fi
    done
    [ -n "$status_ts" ]
}

# True when $1 is a live `oucd run`.
ouc_is_oucd_run() {
    local exe arg
    ouc_uint "$1" && [ "$1" -gt 1 ] && ouc_proc_start "$1" || return 1
    { IFS= read -r exe && IFS= read -r arg; } 2>/dev/null <<EOF
$(tr '\000' '\n' 2>/dev/null < "$OUC_PROC/$1/cmdline")
EOF
    case $exe in */oucd|oucd) [ "$arg" = run ] ;; *) return 1 ;; esac
}

hang_ts=
hang_passes=0
ouc_watchdog_hang() {
    if ! ouc_supervisor_running || ! ouc_status_stamp || ! ouc_is_oucd_run "$status_pid"; then
        hang_ts=
        hang_passes=0
        return 0
    fi
    if [ "$status_ts" != "$hang_ts" ]; then
        hang_ts=$status_ts
        hang_passes=0
        return 0
    fi
    hang_passes=$((hang_passes + 1))
    [ "$hang_passes" -ge 6 ] || return 0
    hang_passes=0
    hang_ts=
    ouc_log "oucd 状态 3 分钟未更新，看门狗结束卡住的进程（$status_pid）" || :
    kill -TERM "$status_pid" 2>/dev/null || :
    sleep 5
    ouc_is_oucd_run "$status_pid" && kill -KILL "$status_pid" 2>/dev/null
    return 0
}

while :; do
    sleep 30 6>&- &
    nap=$!
    wait "$nap"
    nap=
    # The module directory is gone after an uninstall: nothing left to watch.
    [ -d "$OUC_MODULE/bin" ] || exit 0
    ( ouc_watchdog_check ) 6>&-
    ouc_watchdog_hang 6>&-
done
