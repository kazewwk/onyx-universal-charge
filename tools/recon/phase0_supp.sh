#!/system/bin/sh
# OUC phase-0 supplementary READ-ONLY collector (Claude, 2026-12-03).
# Run as: su -c "sh /data/local/tmp/ouc/phase0_supp.sh"
# Writes ONLY under $OUT and $OUT.tar.gz. Same rules as phase0_quick.sh.

TS=$(date -u +%Y%m%dT%H%M%SZ)
BASE=/data/local/tmp/ouc/recon
OUT=$BASE/supp_$TS
mkdir -p "$OUT/modinfo" "$OUT/onyxcharge_module" "$OUT/onyxcharge_update" "$OUT/sysfs"
LOG=$OUT/commands.log
echo "OUC phase0 supp start $TS" > "$LOG"

run() { f=$1; t=$2; shift 2; s=$(date +%s); timeout "$t" sh -c "$*" > "$OUT/$f" 2>&1; echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) rc=$? dur=$(( $(date +%s) - s ))s $f :: $*" >> "$LOG"; }

dumpnodes() {
  find "$1/" -maxdepth "$2" -type f 2>/dev/null | grep -vE '/power/|/uevent_helper$' | while read -r p; do
    m=$(stat -c %A "$p" 2>/dev/null)
    case "$m" in *r*) v=$(timeout 2 head -c 4096 "$p" 2>&1 | tr '\n\000\t' '   ');; *) v="<no read bit>";; esac
    printf '%s\t%s\t%s\n' "$p" "$m" "$v"
  done
}

# 1) modinfo for every LOADED charging-stack module (by name -> .ko path)
MODRE='^(mca_[a-z0-9_]*|sc8541|sc8581|bq27z561|hl7603|charger_partition|qti_battery_debug|pmic_glink_debug|charger_ulog_glink|qti_glink_adc|qcom_spmi_adc5_gen3|mi_thermal_interface|thermal_config|typec_analog_acc_dlkm|fsa4480_i2c|qti_ocp_notifier|qcom_adsp_pd_protocol|glink_pkt|xiaomi_[a-z0-9_]*|mi_[a-z0-9_]*|xm_[a-z0-9_]*|qti_[a-z0-9_]*charg[a-z0-9_]*|battery_charger|ucsi_glink|pmic_glink[a-z0-9_]*)$'
awk '{print $1}' /proc/modules | grep -E "$MODRE" > "$OUT/charging_module_names.txt"
while read -r name; do
  ko=""
  for d in /vendor_dlkm/lib/modules /vendor/lib/modules /lib/modules /system_dlkm/lib/modules; do
    [ -f "$d/$name.ko" ] && { ko="$d/$name.ko"; break; }
  done
  if [ -n "$ko" ]; then
    timeout 5 modinfo "$ko" > "$OUT/modinfo/$name.txt" 2>&1
    printf '%s\t%s\t%s\n' "$name" "$ko" "$(sha256sum "$ko" | cut -d' ' -f1)" >> "$OUT/charging_module_paths.tsv"
  else
    printf '%s\t%s\t-\n' "$name" "<not found by name>" >> "$OUT/charging_module_paths.tsv"
  fi
done < "$OUT/charging_module_names.txt"

# 2) kallsyms of those modules: type + name + [module], NO addresses
run kallsyms_charging_modules.txt 60 "awk 'NF>=4 {print \$2\"\t\"\$3\"\t\"\$4}' /proc/kallsyms | grep -E '\\[(mca_[a-z0-9_]*|sc8541|sc8581|bq27z561|hl7603|charger_partition|qti_battery_debug|pmic_glink_debug|charger_ulog_glink|qti_glink_adc|mi_thermal_interface|thermal_config|qcom_adsp_pd_protocol)\\]'"
run kallsyms_core_charging.txt 60 "awk 'NF==3 {print \$2\"\t\"\$3}' /proc/kallsyms | grep -iE 'battery_chg|pmic_glink|ucsi|typec|power_supply|usbpd|tcpm|pd_|pps|hvdcp|qc3|charger'"

# 3) existing onyxcharge module: full copy (read-only source), plus pending update
run onyxcharge_tree.txt 20 'ls -laR /data/adb/modules/onyxcharge /data/adb/modules_update/onyxcharge 2>&1'
run onyxcharge_sha256.txt 30 'find /data/adb/modules/onyxcharge /data/adb/modules_update/onyxcharge -type f -exec sha256sum {} \; 2>&1'
[ -d /data/adb/modules/onyxcharge ] && (cd /data/adb/modules/onyxcharge && tar -cf - . 2>/dev/null) | (cd "$OUT/onyxcharge_module" && tar -xf - 2>>"$LOG")
[ -d /data/adb/modules_update/onyxcharge ] && (cd /data/adb/modules_update/onyxcharge && tar -cf - . 2>/dev/null) | (cd "$OUT/onyxcharge_update" && tar -xf - 2>>"$LOG")
run onyxcharge_procs.txt 10 'ps -A -o PID,PPID,USER,NAME,ARGS | grep -iE "onyx|ouc|charge" | grep -v grep'

# 4) Xiaomi/Qualcomm private sysfs classes, depth 2 under each child
for c in xm_power qcom-battery smart_charge mi_t1_chip miev; do
  [ -d "/sys/class/$c" ] || continue
  o=$OUT/sysfs/$c.tsv; : > "$o"
  ls -la "/sys/class/$c/" > "$OUT/sysfs/$c.ls.txt" 2>&1
  dumpnodes "/sys/class/$c" 1 >> "$o"
  for d in /sys/class/$c/*; do [ -e "$d" ] && dumpnodes "$d" 2 >> "$o"; done
done

# 5) snapshot of key live values (phone on PC USB)
run live_snapshot.txt 20 'date; for d in /sys/class/power_supply/*; do echo "== $d"; timeout 3 cat $d/uevent; done; dumpsys battery'

cd "$BASE" && tar -czf "supp_$TS.tar.gz" "supp_$TS" 2>>"$LOG"
echo "OUC_ARCHIVE=$BASE/supp_$TS.tar.gz"
