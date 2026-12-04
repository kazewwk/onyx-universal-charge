#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

# Started from service.sh or from the WebUI. A new session and the root cgroup
# keep it alive when the manager app is cleared from recents.
if [ "${OUC_DETACHED:-0}" != 1 ] && command -v setsid >/dev/null 2>&1; then
    export OUC_DETACHED=1
    exec setsid /system/bin/sh "$0"
fi
OUC_MODULE=${0%/*}/..
. "$OUC_MODULE/bin/ouc-common.sh"
ouc_detach

binary=$OUC_MODULE/bin/oucd
[ -x "$binary" ] || exit 1
umask 077
mkdir -p "$OUC_DIR" || exit 1
exec 9>"$OUC_DIR/oucd-supervisor.lock" || exit 1
ouc_flock 9 -n -x || exit 0

pid_file=$OUC_DIR/oucd-supervisor.pid
# A fresh start (boot or the WebUI button) clears an earlier give-up.
rm -f "$OUC_DIR/oucd.gave_up"
child=
stop_supervisor() {
    trap '' TERM INT
    if [ -n "$child" ]; then
        kill -TERM "$child" 2>/dev/null || :
        wait "$child" 2>/dev/null || :
    fi
    exit 0
}
trap stop_supervisor TERM INT
trap 'rm -f "$pid_file" "$pid_file.tmp"' 0
printf '%s\n' "$$" > "$pid_file.tmp" && mv -f "$pid_file.tmp" "$pid_file" || exit 1

recent=
while :; do
    "$binary" run 9>&- &
    child=$!
    wait "$child"
    result=$?
    child=
    case $result in
        0) exit 0 ;;
        2) ouc_log 'oucd 已由另一实例运行' || :; exit 0 ;;
    esac

    "$binary" release 9>&- || ouc_log 'oucd 异常退出后撤销投票失败' || :
    if ! ouc_uptime /proc/uptime; then
        now=$(date +%s)
    fi
    count=1
    kept=
    for stamp in $recent; do
        if [ "$stamp" -le "$now" ] && [ "$((now - stamp))" -lt 600 ]; then
            kept="$kept $stamp"
            count=$((count + 1))
        fi
    done
    recent="$kept $now"

    if [ "$count" -ge 5 ]; then
        ouc_log 'oucd 在 10 分钟内异常退出 5 次，恢复原厂策略并停止重启' || :
        : > "$OUC_DIR/oucd.gave_up" || :
        "$binary" restore 9>&- || ouc_log 'oucd 自动恢复原厂策略失败' || :
        exit 1
    fi
    case $count in
        1) delay=5 ;;
        2) delay=15 ;;
        *) delay=60 ;;
    esac
    ouc_log "oucd 异常退出（$result），$delay 秒后重启" || :
    sleep "$delay" 9>&- &
    child=$!
    wait "$child"
    child=
done
