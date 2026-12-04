#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Read-only snapshot of a running OUC 0.2 install on onyx. Writes only under
# /data/local/tmp/ouc/v02_check/<UTC stamp>/ ; never writes sysfs, props,
# vendor paths or OUC state. Run as root, optionally with a sample length:
#   sh v02_check.sh [sample_seconds=30]

SAMPLE_S=${1:-30}
case $SAMPLE_S in ''|*[!0-9]*) echo "bad sample seconds" >&2; exit 2 ;; esac
[ "$SAMPLE_S" -le 600 ] || SAMPLE_S=600

M=/data/adb/modules/ouc
OUCD=$M/bin/oucd
IFC=/sys/devices/platform/soc/soc:mca_charge_interface
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
OUT=/data/local/tmp/ouc/v02_check/$STAMP
umask 077
mkdir -p "$OUT" || exit 1
LOG=$OUT/commands.log

run() { # run <name> <command...>
    name=$1; shift
    printf '%s\t%s\n' "$name" "$*" >> "$LOG"
    timeout 20 "$@" > "$OUT/$name" 2>> "$LOG"
}

echo "[1/6] module and processes"
run module_prop cat "$M/module.prop"
run module_flags ls -la "$M"
run oucd_version "$OUCD" version
run ps_ouc sh -c 'ps -A -o PID,PPID,PGID,SID,USER,NAME,ARGS | grep -E "oucd|ouc-|PID" | grep -v grep'
for pid in $(pidof oucd) $(pgrep -f oucd-supervisor.sh) $(pgrep -f ouc-daemon.sh) $(pgrep -f ouc-watchdog.sh); do
    { echo "== $pid"; cat "/proc/$pid/cgroup"; echo "oom_score_adj=$(cat "/proc/$pid/oom_score_adj")"; } >> "$OUT/proc_cgroups" 2>> "$LOG"
done

echo "[2/6] oucd contract"
run ctl_status "$OUCD" ctl status
run ctl_config "$OUCD" ctl config get
run ctl_events "$OUCD" ctl events 100
run ctl_history "$OUCD" ctl history 120
run ctl_envelope "$OUCD" ctl envelope
run installed_list cat /data/adb/ouc/thermal_installed.list
run supervisor_pid cat /data/adb/ouc/oucd-supervisor.pid

echo "[3/6] L1 envelope and mi_thermald"
run override_ls ls -laZ /data/vendor/thermal/config
run decrypt_stat stat /data/vendor/thermal/decrypt.txt
run decrypt_head head -c 4000 /data/vendor/thermal/decrypt.txt
run thermald_props sh -c 'getprop | grep -i thermal'
run sconfig cat /sys/class/thermal/thermal_message/sconfig
run guard_script ls -la /data/adb/post-fs-data.d

echo "[4/6] charge votes (read only)"
run ichg_limit cat "$IFC/ichg_limit"
run charge_enable cat "$IFC/charge_enable"
run ifc_ls ls -laZ "$IFC"
run class_link readlink -f /sys/class/xm_power/charger/charge_interface
run chg_thermal sh -c 'for f in /sys/class/xm_power/charger/charger_thermal/*; do [ -f "$f" ] && printf "%s\t%s\n" "$f" "$(head -c 120 "$f" 2>/dev/null)"; done'
run real_type cat /sys/class/qcom-battery/real_type

echo "[5/6] sampling ${SAMPLE_S}s (1 Hz)"
i=0
{
    echo "t,soc,ibat_ua,vbat_uv,batt_temp,skin,conn,chg,cp_tdie,ichg"
    while [ "$i" -lt "$SAMPLE_S" ]; do
        b=/sys/class/power_supply/battery
        conn=""
        chg=""
        for z in /sys/class/thermal/thermal_zone*; do
            case $(cat "$z/type" 2>/dev/null) in
                conn_therm) conn=$(cat "$z/temp" 2>/dev/null) ;;
                charger_therm) chg=$(cat "$z/temp" 2>/dev/null) ;;
            esac
        done
        printf '%s,%s,%s,%s,%s,%s,%s,%s,%s,"%s"\n' "$i" "$(cat $b/capacity)" "$(cat $b/current_now)" \
            "$(cat $b/voltage_now)" "$(cat $b/temp)" \
            "$(cat /sys/class/thermal/thermal_message/board_sensor_temp 2>/dev/null)" "$conn" "$chg" \
            "$(cat /sys/class/xm_power/cp_master/tdie 2>/dev/null)" \
            "$(tr '\n' ' ' < "$IFC/ichg_limit" 2>/dev/null)"
        i=$((i + 1))
        sleep 1
    done
} > "$OUT/samples.csv" 2>> "$LOG"

echo "[6/6] logs"
run ouc_log tail -n 200 /data/adb/ouc/ouc.log
run logcat_thermal sh -c 'logcat -d -b all 2>/dev/null | grep -iE "mi_thermald|thermal_fcc|oucd" | tail -n 300'

echo "done: $OUT"
