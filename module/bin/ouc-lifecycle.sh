# SPDX-License-Identifier: GPL-2.0-or-later
# Call these functions with the control lock held.

ouc_stop_daemon() {
    local child child_start tries=0
    ouc_daemon_running || return 0
    child=$daemon_pid
    child_start=$proc_start
    kill -TERM "$child" 2>/dev/null || { ! ouc_daemon_running; return; }
    while ouc_proc_start "$child" && [ "$proc_start" = "$child_start" ]; do
        if [ "$tries" -ge 6 ]; then
            printf '%s\n' 'ouc: 守护进程未退出' >&2
            return 1
        fi
        sleep 1
        tries=$((tries + 1))
    done
}

ouc_unload() {
    local names
    names=$(ouc_kpm list) || return 1
    case "$ouc_nl$names$ouc_nl" in
        *"$ouc_nl"ouc"$ouc_nl"*) ouc_kpm_serial unload ouc >/dev/null ;;
        *) return 0 ;;
    esac
}

ouc_disable() {
    local config_saved=0
    ouc_session_clear
    mode=off
    ouc_save_config && config_saved=1

    ouc_kpm_control off 2>/dev/null || :
    ouc_stop_daemon || return 1
    ouc_unload || return 1
    rm -f "$OUC_DIR/status.json"
    [ "$config_saved" = 1 ]
}

ouc_enable() {
    local child tries=0
    if [ -e "$OUC_MODULE/disable" ] || [ -e "$OUC_MODULE/remove" ]; then
        printf '%s\n' 'ouc: 模块未启用或已标记卸载' >&2
        return 1
    fi
    if [ "$mode" = auto ] && ouc_daemon_running && ouc_kpm info ouc >/dev/null 2>&1; then
        ouc_session_mark
        return 0
    fi

    ouc_stop_daemon || return 1
    if ! ouc_kpm info ouc >/dev/null 2>&1; then
        ouc_kpm_serial load "$OUC_MODULE/ouc.kpm" >/dev/null || return 1
    fi
    if ! ouc_kpm_control off; then
        ouc_unload
        printf '%s\n' 'ouc: KPM 未接受控制命令' >&2
        return 1
    fi

    rm -f "$OUC_DIR/status.json"
    mode=auto
    if ! ouc_save_config; then
        ouc_unload
        return 1
    fi
    # The daemon re-execs through setsid, which may fork, so wait for its pid
    # file instead of tracking $!. ouc_stop_daemon above guarantees that any
    # daemon now running is the one just started.
    nohup /system/bin/sh "$OUC_MODULE/bin/ouc-daemon.sh" 8>&- </dev/null >/dev/null 2>&1 &
    child=$!
    while [ "$tries" -lt 12 ]; do
        if ouc_daemon_running; then
            ouc_session_mark
            return 0
        fi
        sleep 0.25
        tries=$((tries + 1))
    done

    kill -TERM "$child" 2>/dev/null || :
    ouc_disable
    printf '%s\n' 'ouc: 守护进程启动失败' >&2
    return 1
}
