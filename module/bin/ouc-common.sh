# SPDX-License-Identifier: GPL-2.0-or-later

OUC_DIR=/data/adb/ouc
OUC_SYS=/sys
OUC_PROC=/proc
OUC_MCA_DEVICES=$OUC_SYS/devices/platform/soc/soc:
# Lease: the KPM keeps boosted values only this long after the last renewal,
# so a dead daemon falls back to stock within one lease plus one MCA cycle.
OUC_LEASE_MS=8000
OUC_LEASE_S=8
OUC_RENEW_S=4
OUC_STALE_S=6

. "$OUC_MODULE/bin/ouc-policy.sh"

ouc_defaults() {
    mode=off
    persist=0
    pd=1
    qc2=1
    qc3=1
    tier_max=2
    cap_in_ma=
}

ouc_cap_ok() {
    ouc_uint "$1" && [ "$1" -ge 500 ] && [ "$1" -le 2000 ]
}

ouc_load_config() {
    local line key setting seen=' '
    ouc_defaults
    [ -e "$OUC_DIR/config" ] || return 0

    {
        while IFS= read -r line || [ -n "$line" ]; do
            key=${line%%=*}
            setting=${line#*=}
            case $seen in *" $key "*) return 1 ;; esac
            case "$key=$setting" in
                mode=off|mode=auto) mode=$setting ;;
                persist=0|persist=1) persist=$setting ;;
                pd=0|pd=1) pd=$setting ;;
                qc2=0|qc2=1) qc2=$setting ;;
                qc3=0|qc3=1) qc3=$setting ;;
                tier_max=1|tier_max=2) tier_max=$setting ;;
                cap_in_ma=none) cap_in_ma= ;;
                cap_in_ma=*) ouc_cap_ok "$setting" || return 1; cap_in_ma=$setting ;;
                *) return 1 ;;
            esac
            seen="$seen$key "
        done
    } < "$OUC_DIR/config"
}

ouc_save_config() {
    local tmp="$OUC_DIR/config.tmp"
    if printf 'mode=%s\npersist=%s\npd=%s\nqc2=%s\nqc3=%s\ntier_max=%s\ncap_in_ma=%s\n' \
        "$mode" "$persist" "$pd" "$qc2" "$qc3" "$tier_max" "${cap_in_ma:-none}" > "$tmp" &&
        mv -f "$tmp" "$OUC_DIR/config"; then
        return 0
    fi
    rm -f "$tmp"
    return 1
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

ouc_control_lock() {
    umask 077
    mkdir -p "$OUC_DIR" || return 1
    exec 8>"$OUC_DIR/control.lock" || return 1
    if ! ouc_flock 8 -n -x; then
        printf '%s\n' 'ouc: 另一项操作进行中，或文件锁不可用' >&2
        return 1
    fi
}

ouc_proc_start() {
    ouc_read "$OUC_PROC/$1/stat" || return 1
    # The command in parentheses may itself contain spaces or parentheses.
    set -- ${value##*) }
    [ "$#" -ge 20 ] && [ "$1" != Z ] && [ "$1" != X ] || return 1
    proc_start=${20}
    case $proc_start in ''|*[!0-9]*) return 1 ;; esac
}

ouc_daemon_running() {
    local recorded_start extra
    IFS=' ' read -r daemon_pid recorded_start extra 2>/dev/null < "$OUC_DIR/daemon.pid" || return 1
    ouc_uint "$daemon_pid" && [ "$daemon_pid" -gt 1 ] && [ -z "$extra" ] || return 1
    ouc_proc_start "$daemon_pid" && [ "$proc_start" = "$recorded_start" ]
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

# Automatic mode was turned on during this boot (by service.sh or the WebUI).
# The watchdog only restarts the daemon inside such a session, so "persist
# off" still means stock after a reboot.
ouc_boot_id() {
    local id
    IFS= read -r id 2>/dev/null < "$OUC_PROC/sys/kernel/random/boot_id" || return 1
    [ -n "$id" ] && printf '%s\n' "$id"
}
ouc_session_mark() {
    ouc_boot_id > "$OUC_DIR/session" 2>/dev/null || rm -f "$OUC_DIR/session"
}
ouc_session_clear() {
    rm -f "$OUC_DIR/session"
}
ouc_session_active() {
    local id saved
    id=$(ouc_boot_id) || return 1
    IFS= read -r saved 2>/dev/null < "$OUC_DIR/session" || return 1
    [ "$saved" = "$id" ]
}

ouc_collect() {
    ouc_uptime "$OUC_PROC/uptime"
    ouc_sample "$OUC_SYS" "$conn_path" "$OUC_MCA_DEVICES" "$conn2_path"
    usb_online_num=
    case $usb_online in 0|1) usb_online_num=$usb_online ;; esac
}

ouc_cached_status() {
    local stamp
    [ "$mode" = auto ] && ouc_daemon_running && ouc_uptime "$OUC_PROC/uptime" &&
        ouc_read "$OUC_DIR/status.json" || return 1

    status_line=$value
    stamp=${status_line#'{"sample_uptime_s":'}
    stamp=${stamp%%,*}
    [ "$stamp" != "$status_line" ] && ouc_uint "$stamp" &&
        [ "$now" -ge "$stamp" ] && [ "$((now - stamp))" -lt "$OUC_STALE_S" ]
}

ouc_status() {
    local status_line config_ok=1
    if ! ouc_load_config; then
        ouc_defaults
        config_ok=0
    fi

    if ! ouc_cached_status; then
        ouc_find_conn_temp "$OUC_SYS"
        ouc_collect
        cooldown=0
        [ "$usb_online" != 0 ] && [ -f "$OUC_DIR/cooldown" ] && cooldown=1
        if [ "$config_ok" = 0 ]; then
            reason='OUC 配置无效'
        elif [ "$mode" = auto ]; then
            reason='守护进程无新读数，租约到期后回落原厂'
        else
            reason='自动优化已关闭'
        fi
        status_line=$(ouc_status_json false)
    fi

    # Telemetry is sampled by the daemon. Configuration and the kernel state
    # are read for this request.
    ouc_kernel_status
    printf '%s,"mode":"%s","persist":%s,"pd":%s,"qc2":%s,"qc3":%s,"tier_max":%s,"cap_in_ma":%s,%s}\n' \
        "${status_line%?}" "$mode" "$persist" "$pd" "$qc2" "$qc3" "$tier_max" "${cap_in_ma:-null}" "$kpm_json"
}

# Decode the KPM status word (kpm/ouc-control.h, OUC_ST_*). ksud prints the
# control return value; it fails when the KPM is not loaded.
ouc_kernel_status() {
    local word
    kpm_json='"kpm":{"loaded":false}'
    word=$(ouc_kpm_serial control ouc status 2>/dev/null) || return 0
    ouc_uint "$word" || { kpm_json='"kpm":null'; return 0; }
    kpm_json=$(printf '"kpm":{"loaded":true,"sig_ok":%s,"hooked":%s,"lease":%s,"applied":%s}' \
        "$((word & 1))" "$((word >> 1 & 1))" "$((word >> 2 & 1))" "$((word >> 8))")
}
