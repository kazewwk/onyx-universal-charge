#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Samples every 2 s and keeps a KPM lease alive while the policy allows it.
# Exit or crash -> no renewals -> the KPM drops back to stock when the lease
# expires (OUC_LEASE_S) at the next MCA monitor cycle.

[ "$#" -eq 0 ] || exit 2
# New session and process group, so cleaning the app that started us (the
# manager's WebUI) cannot take the daemon down with it. See ouc_detach.
if [ "${OUC_DETACHED:-0}" != 1 ] && command -v setsid >/dev/null 2>&1; then
    export OUC_DETACHED=1
    exec setsid /system/bin/sh "$0"
fi
OUC_MODULE=${0%/*}/..
. "$OUC_MODULE/bin/ouc-common.sh"
ouc_detach

umask 077
mkdir -p "$OUC_DIR" || exit 1
exec 9>"$OUC_DIR/daemon.lock" || exit 1
ouc_flock 9 -n -x || exit 1
ouc_proc_start "$$" || exit 1

ouc_finish() {
    trap '' TERM INT
    ouc_kpm_control off 2>/dev/null || :
    rm -f "$OUC_DIR/daemon.pid" "$OUC_DIR/daemon.pid.tmp" "$OUC_DIR/status.json.tmp"
    ouc_log '守护进程已退出'
}
trap 'exit 0' TERM INT
trap ouc_finish EXIT
printf '%s %s\n' "$$" "$proc_start" > "$OUC_DIR/daemon.pid.tmp" &&
    mv -f "$OUC_DIR/daemon.pid.tmp" "$OUC_DIR/daemon.pid" || exit 1

ouc_find_conn_temp "$OUC_SYS"
ouc_reset_attach
[ ! -f "$OUC_DIR/cooldown" ] || cooldown=1
lease_active=0
lease_until=0
lease_sent=0
lease_args=
last_request=unknown
last_status=
ouc_log '守护进程已启动'

while :; do
    config_ok=1
    if ! ouc_load_config; then
        ouc_defaults
        config_ok=0
    fi
    ouc_collect
    previous_cooldown=$cooldown
    ouc_decide
    if [ "$config_ok" = 0 ]; then
        reason='OUC 配置无效'
        desired_mask=0
    fi

    if [ "$cooldown" != "$previous_cooldown" ]; then
        if [ "$cooldown" = 1 ]; then
            : > "$OUC_DIR/cooldown" || exit 1
        else
            rm -f "$OUC_DIR/cooldown" || exit 1
        fi
    fi

    if [ "$desired_mask" != 0 ]; then
        args="$desired_mask $l_pd_in $l_pd_chg $l_qc2_in $l_qc2_chg $l_qc3_in"
        # Renew when the values change or half the lease has passed.
        if [ "$lease_active" = 1 ] && [ "$args" = "$lease_args" ] &&
            [ "$((now - lease_sent))" -lt "$OUC_RENEW_S" ]; then
            :
        elif ouc_kpm_control "lease $OUC_LEASE_MS $args" 2>/dev/null; then
            lease_active=1
            lease_sent=$now
            lease_until=$((now + OUC_LEASE_S))
            lease_args=$args
            last_request=lease
        else
            lease_active=0
            lease_args=
            reason='KPM 未接受续租，按原厂策略'
        fi
    else
        lease_active=0
        lease_args=
    fi

    active=false
    if [ "$lease_active" = 1 ]; then
        active=true
    elif [ "$last_request" != off ]; then
        if ! ouc_kpm_control off 2>/dev/null; then
            ouc_log 'KPM off 未确认，由租约到期回落'
        fi
        last_request=off
    fi

    state=$active:$reason
    if [ "$state" != "$last_status" ]; then
        ouc_log "$reason"
        last_status=$state
    fi
    ouc_status_json "$active" > "$OUC_DIR/status.json.tmp" &&
        mv -f "$OUC_DIR/status.json.tmp" "$OUC_DIR/status.json" || exit 1
    sleep 2
done
