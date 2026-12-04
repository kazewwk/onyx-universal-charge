# SPDX-License-Identifier: GPL-2.0-or-later
# Helpers shared by the module scripts. Since v0.3 all charging policy lives in
# oucd; the scripts only start, watch and remove it.

OUC_DIR=/data/adb/ouc
OUC_SYS=/sys
OUC_PROC=/proc

ouc_nl='
'

ouc_read() {
    value=
    IFS= read -r value 2>/dev/null < "$1" || [ -n "$value" ]
}

ouc_uint() {
    case $1 in
        ''|*[!0-9]*|0?*) return 1 ;;
    esac
    [ "${#1}" -le 9 ]
}

ouc_uptime() {
    now=
    IFS=' ' read -r now _ 2>/dev/null < "$1" || { now=; return 1; }
    now=${now%%.*}
    ouc_uint "$now" || { now=; return 1; }
}

ouc_kpm() {
    if [ -x /data/adb/ksud ]; then
        /data/adb/ksud kpm "$@"
    else
        command ksud kpm "$@"
    fi
}

# $1 = descriptor opened with `exec N>file`, then flock options.
# mksh keeps descriptors from a bare `exec N>file` away from child processes,
# so flock gets a duplicate on fd 3: same open file description, so the lock
# stays held until the shell closes N.
ouc_flock() {
    local fd=$1
    shift
    case $fd in [3-9]) ;; *) return 1 ;; esac
    if command -v flock >/dev/null 2>&1; then
        command flock "$@" 3 3>&$fd
    else
        /data/adb/ksu/bin/busybox flock "$@" 3 3>&$fd
    fi
}

# The SDK keeps one ctl0 argument buffer per loaded KPM.
ouc_kpm_serial() (
    exec 7>"$OUC_DIR/kpm.lock" || exit 1
    ouc_flock 7 -x || exit 1
    ouc_kpm "$@"
)

ouc_kpm_control() {
    local result
    result=$(ouc_kpm_serial control ouc "$1") || return 1
    case $result in
        ''|0) return 0 ;;
        *) return 1 ;;
    esac
}

ouc_kpm_unload() {
    local names
    names=$(ouc_kpm list) || return 1
    case "$ouc_nl$names$ouc_nl" in
        *"$ouc_nl"ouc"$ouc_nl"*) ouc_kpm_serial unload ouc >/dev/null ;;
        *) return 0 ;;
    esac
}

ouc_proc_start() {
    ouc_read "$OUC_PROC/$1/stat" || return 1
    # The command in parentheses may itself contain spaces or parentheses.
    set -- ${value##*) }
    [ "$#" -ge 20 ] && [ "$1" != Z ] && [ "$1" != X ] || return 1
    proc_start=${20}
    case $proc_start in ''|*[!0-9]*) return 1 ;; esac
}

# The supervisor holds this lock for its whole life; taking it here (and
# dropping it at once) means no supervisor is running.
ouc_supervisor_running() {
    ! ( exec 5>>"$OUC_DIR/oucd-supervisor.lock" && ouc_flock 5 -n -x ) 2>/dev/null
}

ouc_log() {
    local log="$OUC_DIR/ouc.log" size
    printf '%s %s\n' "$(date '+%Y-%m-%dT%H:%M:%S%z')" "$1" >> "$log" || return 1
    size=$(stat -c %s "$log" 2>/dev/null) || return 1
    if ouc_uint "$size" && [ "$size" -gt 262144 ]; then
        mv -f "$log" "$log.1"
    fi
}

# A daemon started from the manager's WebUI inherits the manager app's cgroup
# (uid_*/pid_*), process group and oom_score_adj. Clearing the app from
# recents makes ActivityManager kill that cgroup and process group, and the
# cached-app freezer freezes it. The daemon scripts re-exec through setsid
# (new process group) and call this to move into the root cgroups and reset
# the OOM score, so only an explicit stop ends them.
ouc_detach() {
    local procs
    for procs in "$OUC_SYS/fs/cgroup/cgroup.procs" "${OUC_ACCT:-/acct}/cgroup.procs"; do
        [ -f "$procs" ] || continue
        echo "$$" > "$procs" 2>/dev/null || :  # ouc-allow: cgroup-detach
    done
    echo 0 > "$OUC_PROC/$$/oom_score_adj" 2>/dev/null || :  # ouc-allow: cgroup-detach
    return 0
}
