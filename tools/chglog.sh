#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# OUC phase 2: on-phone charging logger, READ-ONLY (Claude, 2026-12-03).
# Samples charging state to CSV so a charge session can be recorded while the
# USB port is busy with a charger; pull the files afterwards over USB.
#   usage: sh chglog.sh [duration_s=5400] [interval_s=1]
#   stop early: touch /data/local/tmp/ouc/chglog/STOP
# Writes ONLY under /data/local/tmp/ouc/chglog/. Reads sysfs/procfs, runs a
# read-only `dmesg -w`. Never writes sysfs, never changes settings.
# Units as the kernel reports them: power_supply V/I in uV/uA; battery
# current sign is to be confirmed from this log (phase 0 inferred
# positive = discharging).

DUR=${1:-5400}; IV=${2:-1}
BASE=/data/local/tmp/ouc/chglog
TS=$(date -u +%Y%m%dT%H%M%SZ)
OUT=$BASE/$TS
mkdir -p "$OUT"
rm -f "$BASE/STOP"
echo $$ > "$BASE/running.pid"

PS=/sys/class/power_supply
QB=/sys/class/qcom-battery
CP=/sys/class/xm_power/cp_master
FG=/sys/class/xm_power/fg_master
SOC=/sys/devices/platform/soc
TH=/sys/class/thermal

# resolve thermal zones by type (indexes are not stable across builds)
zone() { for z in $TH/thermal_zone*; do read -r t < "$z/type" 2>/dev/null; [ "$t" = "$1" ] && { echo "$z/temp"; return; }; done; echo /dev/null; }
Z_CONN=$(zone conn_therm); Z_CONN2=$(zone conn_therm2); Z_CHG=$(zone charger_therm); Z_QUIET=$(zone quiet_therm)

read -r UP0 _ < /proc/uptime
{
  echo "start_utc=$TS"
  echo "start_epoch=$(date +%s)"
  echo "start_uptime=$UP0"
  echo "duration_s=$DUR interval_s=$IV"
  echo "zones conn=$Z_CONN conn2=$Z_CONN2 charger=$Z_CHG quiet=$Z_QUIET"
  echo "kernel=$(cat /proc/version)"
} > "$OUT/meta.txt"

# kernel log: snapshot + live follow (read-only, never -c)
dmesg > "$OUT/dmesg_start.txt" 2>&1
dmesg -w > "$OUT/dmesg_live.txt" 2>&1 &
DPID=$!

rd() { v=; read -r v < "$1" 2>/dev/null; v=${v//,/;}; v=${v// /_}; }

COLS="uptime,usb_online,usb_uV,usb_uA,usb_icl,real_type,pd_verified,adapter_id,power_max,cp_mode,cp_vbus,cp_ibus,cp_vusb,cp_tdie,batt_uV,batt_uA,soc,batt_temp,batt_status,fg_vbatt,fg_ibatt,fg_temp,thermal_level,wired_chg_curr,iin_limit,ichg_limit,power_limit,input_suspend,conn_therm,conn_therm2,charger_therm,quiet_therm"
echo "$COLS" > "$OUT/chglog.csv"

n=0; max=$((DUR / IV))
while [ $n -lt $max ] && [ ! -e "$BASE/STOP" ]; do
  read -r up _ < /proc/uptime
  line=$up
  for f in $PS/usb/online $PS/usb/voltage_now $PS/usb/current_now $PS/usb/input_current_limit \
           $QB/real_type $QB/pd_verifed $SOC/soc:mca_strategy_pd_auth/adapter_id $QB/power_max \
           $SOC/soc:mca_platform_cp/cp_mode $CP/vbus $CP/ibus $CP/vusb $CP/tdie \
           $PS/battery/voltage_now $PS/battery/current_now $PS/battery/capacity $PS/battery/temp $PS/battery/status \
           $FG/vbatt $FG/ibatt $FG/temp \
           $SOC/soc:mca_charger_thermal/wired_ctrl_limit $SOC/soc:mca_charger_thermal/wired_chg_curr \
           $SOC/soc:mca_charge_interface/iin_limit $SOC/soc:mca_charge_interface/ichg_limit \
           $SOC/soc:mca_charge_interface/power_limit $SOC/soc:mca_charge_interface/input_suspend \
           $Z_CONN $Z_CONN2 $Z_CHG $Z_QUIET; do
    rd "$f"; line="$line,$v"
  done
  echo "$line" >> "$OUT/chglog.csv"
  n=$((n + 1))
  sleep "$IV"
done

kill "$DPID" 2>/dev/null
dmesg > "$OUT/dmesg_end.txt" 2>&1
cat /sys/class/xm_power/charge_log/dump_log_buff > "$OUT/mca_charge_log.txt" 2>&1
read -r UP1 _ < /proc/uptime
echo "end_uptime=$UP1 samples=$n stopped_by=$([ -e "$BASE/STOP" ] && echo STOP || echo duration)" >> "$OUT/meta.txt"
chmod -R a+rX "$OUT"
rm -f "$BASE/running.pid"
echo "$OUT" > "$BASE/last_run"
