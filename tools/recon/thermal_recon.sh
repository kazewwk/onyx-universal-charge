#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Read-only thermal/charging recon for onyx. Writes only under
# /data/local/tmp/ouc/thermal_recon/<UTC stamp>/ ; never writes sysfs, props,
# or any vendor/odm/data/vendor path.
# usage (root): sh thermal_recon.sh [sample_seconds=60]

SAMPLE_S=${1:-60}
case $SAMPLE_S in ''|*[!0-9]*) echo "bad sample seconds" >&2; exit 2 ;; esac
[ "$SAMPLE_S" -le 600 ] || SAMPLE_S=600

STAMP=$(date -u +%Y%m%dT%H%M%SZ)
OUT=/data/local/tmp/ouc/thermal_recon/$STAMP
umask 077
mkdir -p "$OUT/cfg_odm" "$OUT/cfg_vendor" "$OUT/cfg_data" "$OUT/bin" || exit 1
LOG=$OUT/commands.log

run() { # run <name> <command...>; stdout to $OUT/<name>, stderr to log
    name=$1; shift
    printf '%s\t%s\n' "$name" "$*" >> "$LOG"
    timeout 20 "$@" > "$OUT/$name" 2>> "$LOG"
}

dump_dir() { # dump_dir <dir> <out>: path, mode, value (first line, 200 chars)
    for f in "$1"/*; do
        [ -f "$f" ] || continue
        mode=$(stat -c %A "$f" 2>/dev/null)
        case $mode in -r*) v=$(timeout 2 head -c 200 "$f" 2>/dev/null | head -n 1) ;; *) v='<unreadable>' ;; esac
        printf '%s\t%s\t%s\n' "$f" "$mode" "$v"
    done > "$2"
}

echo "[1/9] thermal config files"
ls -laZ /odm/etc /vendor/etc 2>/dev/null | grep -i -E 'thermal|powerhint' > "$OUT/cfg_list.txt"
cp -p /odm/etc/thermal*.conf "$OUT/cfg_odm/" 2>> "$LOG"
cp -p /vendor/etc/thermal*.conf "$OUT/cfg_vendor/" 2>> "$LOG"
ls -laRZ /data/vendor/thermal > "$OUT/data_vendor_thermal_ls.txt" 2>> "$LOG"
[ -d /data/vendor/thermal ] && cp -rp /data/vendor/thermal/. "$OUT/cfg_data/" 2>> "$LOG"

echo "[2/9] mi_thermald service, binary, props"
cp -p /vendor/etc/init/hw/init.mi_thermald.rc "$OUT/" 2>> "$LOG"
cp -p /vendor/bin/mi_thermald "$OUT/bin/" 2>> "$LOG"
run props_thermal.txt sh -c 'getprop | grep -i -E "thermal|sconfig|charg|mca|bypass|smart|batt|mi_th"'
run ps_thermal.txt sh -c 'ps -A -o PID,PPID,USER,LABEL,NAME,ARGS | grep -i -E "thermal|charg|batt|joyose|perf|power" | grep -v grep'
run mi_thermald_fds.txt sh -c 'p=$(pidof mi_thermald); [ -n "$p" ] && ls -l /proc/$p/fd'
run mi_thermald_maps_files.txt sh -c 'p=$(pidof mi_thermald); [ -n "$p" ] && cut -c74- /proc/$p/maps | sort -u'
run mi_thermald_strings.txt sh -c 'strings -n 6 /vendor/bin/mi_thermald | grep -E "^/|sys/|proc/|vendor|odm|data|persist|\.conf|thermal|charge|level|sconfig|board|prop" | sort -u'

echo "[3/9] thermal_message and thermal zones"
dump_dir /sys/class/thermal/thermal_message "$OUT/thermal_message.tsv"
for z in /sys/class/thermal/thermal_zone*; do
    printf '%s\t%s\t%s\t%s\n' "${z##*/}" "$(cat "$z/type" 2>/dev/null)" "$(cat "$z/temp" 2>/dev/null)" "$(cat "$z/mode" 2>/dev/null)"
done > "$OUT/thermal_zones.tsv"
for c in /sys/class/thermal/cooling_device*; do
    printf '%s\t%s\t%s\t%s\n' "${c##*/}" "$(cat "$c/type" 2>/dev/null)" "$(cat "$c/cur_state" 2>/dev/null)" "$(cat "$c/max_state" 2>/dev/null)"
done > "$OUT/cooling_devices.tsv"

echo "[4/9] power_supply and MCA nodes (mode + value)"
for d in /sys/class/power_supply/*; do dump_dir "$d" "$OUT/psy_${d##*/}.tsv"; done
dump_dir /sys/class/qcom-battery "$OUT/qcom_battery.tsv"
for d in /sys/devices/platform/soc/soc:*; do
    case ${d##*/} in *mca*|*charger*|*battery*|*thermal*|*xm*) dump_dir "$d" "$OUT/soc_${d##*soc:}.tsv" ;; esac
done

echo "[5/9] screen, backlight, display"
run backlight.txt sh -c 'for b in /sys/class/backlight/*; do echo "$b $(cat $b/brightness) / $(cat $b/max_brightness) bl_power=$(cat $b/bl_power 2>/dev/null)"; done'
run drm.txt sh -c 'for d in /sys/class/drm/card*-*; do echo "$d status=$(cat $d/status 2>/dev/null) dpms=$(cat $d/dpms 2>/dev/null) enabled=$(cat $d/enabled 2>/dev/null)"; done'
run power_wakefulness.txt sh -c 'dumpsys power | grep -E "mWakefulness=|Display Power|mScreenOn|mHalInteractiveModeEnabled"'

echo "[6/9] foreground app detection paths"
run topapp.txt sh -c 'ls -ld /dev/cpuset/top-app /dev/cpuctl/top-app 2>&1; for p in $(head -n 5 /dev/cpuset/top-app/cgroup.procs 2>/dev/null); do echo "$p $(tr "\0" " " < /proc/$p/cmdline)"; done'
run activity_top.txt sh -c 'dumpsys activity activities | grep -E "topResumedActivity|mResumedActivity" | head -5'

echo "[7/9] thermal service and logs"
run dumpsys_thermalservice.txt dumpsys thermalservice
run logcat_thermal.txt sh -c 'logcat -d -b main,system,events 2>/dev/null | grep -i -E "thermal|mi_th|sconfig|charge.*level|wired_ctrl|board_sensor" | tail -n 400'
run dmesg_charge.txt sh -c 'dmesg 2>/dev/null | grep -i -E "thermal|jeita|mca_|wired|bypass|cp_|sc85" | tail -n 400'

echo "[8/9] ${SAMPLE_S}s baseline sample (1 Hz)"
MCA=/sys/devices/platform/soc
i=0
{
    printf 'uptime\tsconfig\tscreen\tboard_temp\twired_ctrl_limit\tbatt_temp\tsoc\tbatt_ua\tvbus_uv\tibus_ua\treal_type\tconn1\tconn2\tiin_limit\tichg_limit\n'
    while [ "$i" -lt "$SAMPLE_S" ]; do
        set -- $(cat /proc/uptime)
        conn1=; conn2=
        for z in /sys/class/thermal/thermal_zone*; do
            case $(cat "$z/type" 2>/dev/null) in
                conn_therm) conn1=$(cat "$z/temp") ;;
                conn_therm2) conn2=$(cat "$z/temp") ;;
            esac
        done
        printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$1" \
            "$(cat /sys/class/thermal/thermal_message/sconfig 2>/dev/null)" \
            "$(cat /sys/class/thermal/thermal_message/screen_state 2>/dev/null)" \
            "$(cat /sys/class/thermal/thermal_message/board_sensor_temp 2>/dev/null)" \
            "$(cat $MCA/soc:*/mca_charger_thermal/wired_ctrl_limit 2>/dev/null | head -n 1)" \
            "$(cat /sys/class/power_supply/battery/temp 2>/dev/null)" \
            "$(cat /sys/class/power_supply/battery/capacity 2>/dev/null)" \
            "$(cat /sys/class/power_supply/battery/current_now 2>/dev/null)" \
            "$(cat /sys/class/power_supply/usb/voltage_now 2>/dev/null)" \
            "$(cat /sys/class/power_supply/usb/current_now 2>/dev/null)" \
            "$(cat /sys/class/qcom-battery/real_type 2>/dev/null)" \
            "$conn1" "$conn2" \
            "$(cat $MCA/soc:*/mca_charge_interface/iin_limit 2>/dev/null | tr '\n' ' ')" \
            "$(cat $MCA/soc:*/mca_charge_interface/ichg_limit 2>/dev/null | tr '\n' ' ')"
        i=$((i + 1))
        sleep 1
    done
} > "$OUT/sample.tsv"

echo "[9/9] manifest"
( cd "$OUT" && find . -type f -exec sha256sum {} + > MANIFEST.sha256 )
chmod -R go+r "$OUT"
echo "done: $OUT"
