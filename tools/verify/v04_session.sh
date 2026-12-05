#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# OUC 0.4 charge session recorder (docs/13 §5). Read-only, detaches itself so
# it keeps running after the USB cable moves from the PC to a charger.
#   usage (root): sh v04_session.sh [duration_s=1200]
#   stop early:   touch /data/local/tmp/ouc/v04/STOP
# Starts tools/chglog.sh (sysfs, dmesg, MCA charge_log at the end) next to it
# and records `oucd ctl status` once a second, which carries the KPM lease and
# QC3 B assist state. Never calls ksud: oucd serializes KPM control on its own
# lock, and a second caller could interleave with it. Writes only under
# /data/local/tmp/ouc/v04/ and /data/local/tmp/ouc/chglog/.

DUR=${1:-1200}
case $DUR in ''|*[!0-9]*) echo "bad duration" >&2; exit 2 ;; esac
[ "$DUR" -le 7200 ] || DUR=7200
HERE=${0%/*}
BASE=/data/local/tmp/ouc/v04

if [ "${OUC_V04_DETACHED:-0}" != 1 ]; then
    mkdir -p "$BASE" || exit 1
    if [ -s "$BASE/running.pid" ] && kill -0 "$(cat "$BASE/running.pid")" 2>/dev/null; then
        echo "already running pid=$(cat "$BASE/running.pid")"; exit 0
    fi
    OUC_V04_DETACHED=1 setsid nohup sh "$0" "$DUR" < /dev/null > "$BASE/nohup.out" 2>&1 &
    sleep 1
    echo "started pid=$(cat "$BASE/running.pid" 2>/dev/null); stop: touch $BASE/STOP"
    exit 0
fi

OUCD=/data/adb/modules/ouc/bin/oucd
TS=$(date -u +%Y%m%dT%H%M%SZ)
OUT=$BASE/$TS
umask 022
mkdir -p "$OUT" || exit 1
rm -f "$BASE/STOP"
echo $$ > "$BASE/running.pid"

{
    echo "start_utc=$TS"
    grep -E '^(version|versionCode)=' /data/adb/modules/ouc/module.prop
    "$OUCD" version 2>&1
    for f in log_enable log_level console_log_level max_buffer_num; do
        echo "charge_log.$f=$(cat /sys/class/xm_power/charge_log/$f 2>&1)"
    done
} > "$OUT/meta.txt"
"$OUCD" ctl config get > "$OUT/config.json" 2>&1

# Same duration; chglog stops on its own STOP file, which we touch at the end.
[ -f "$HERE/../chglog.sh" ] && CHGLOG=$HERE/../chglog.sh || CHGLOG=/data/local/tmp/ouc/chglog.sh
[ -f "$CHGLOG" ] && setsid sh "$CHGLOG" "$DUR" 1 < /dev/null > "$OUT/chglog.out" 2>&1 &

n=0
while [ "$n" -lt "$DUR" ] && [ ! -e "$BASE/STOP" ]; do
    read -r up _ < /proc/uptime
    printf '{"uptime":%s,"status":%s}\n' "$up" "$("$OUCD" ctl status 2>/dev/null || echo null)" >> "$OUT/status.jsonl"
    n=$((n + 1))
    sleep 1
done

touch /data/local/tmp/ouc/chglog/STOP 2>/dev/null
"$OUCD" ctl events 200 > "$OUT/events.json" 2>&1
echo "end_samples=$n stopped_by=$([ -e "$BASE/STOP" ] && echo STOP || echo duration)" >> "$OUT/meta.txt"
chmod -R a+rX "$OUT"
rm -f "$BASE/running.pid"
echo "$OUT" > "$BASE/last_run"
