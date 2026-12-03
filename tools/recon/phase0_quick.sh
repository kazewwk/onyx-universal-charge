#!/system/bin/sh
# OUC phase-0 quick READ-ONLY collector (written by Claude, 2026-12-03).
# Run as: su -c "sh /data/local/tmp/ouc/phase0_quick.sh"
# Writes ONLY under $OUT (/data/local/tmp/ouc/recon/<ts>) and $OUT.tar.gz.
# No setprop/resetprop, no sysfs writes, no dmesg -c, no logcat -c,
# no dumpsys ... set/reset, ksud read-only subcommands only.

TS=$(date -u +%Y%m%dT%H%M%SZ)
BASE=/data/local/tmp/ouc/recon
OUT=$BASE/$TS
mkdir -p "$OUT/01_device" "$OUT/02_kernel" "$OUT/03_root" "$OUT/04_charging/vendor_etc" "$OUT/04_charging/modinfo" "$OUT/05_logs" "$OUT/03_root/modules" "$OUT/03_root/adb_state" "$OUT/01_device/buildprops"
LOG=$OUT/commands.log
K=/data/adb/ksu/bin/ksud

run() { # run <outfile> <timeout_s> <command string>
  f=$1; t=$2; shift 2
  s=$(date +%s)
  timeout "$t" sh -c "$*" > "$OUT/$f" 2>&1
  rc=$?
  echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) rc=$rc dur=$(( $(date +%s) - s ))s $f :: $*" >> "$LOG"
}

# dumpnodes <dir> <maxdepth> : path<TAB>mode<TAB>value (readable regular files, no symlink following, 4 KiB cap)
dumpnodes() {
  find "$1/" -maxdepth "$2" -type f 2>/dev/null | grep -vE '/power/|/uevent_helper$' | while read -r p; do
    m=$(stat -c %A "$p" 2>/dev/null)
    case "$m" in
      *r*) v=$(timeout 2 head -c 4096 "$p" 2>&1 | tr '\n\000\t' '   ');;
      *)   v="<no read bit>";;
    esac
    printf '%s\t%s\t%s\n' "$p" "$m" "$v"
  done
}

# copy_small <src> <dstdir> : copy text file <= 64 KiB (skip binaries)
copy_small() {
  [ -f "$1" ] || return 0
  sz=$(stat -c %s "$1" 2>/dev/null || echo 0)
  if [ "$sz" -le 65536 ] && ! grep -qP '\x00' "$1" 2>/dev/null; then
    mkdir -p "$2" && cp "$1" "$2/" 2>/dev/null
  else
    echo "skip $1 size=$sz" >> "$OUT/skipped.log"
  fi
}

echo "OUC phase0 quick start $TS" > "$LOG"

# ---------------- 0.1 device / firmware ----------------
run 01_device/getprop_all.txt 20 'getprop'
run 01_device/getprop_key.txt 20 'for p in ro.product.device ro.product.model ro.product.name ro.product.brand ro.product.marketname ro.build.fingerprint ro.build.id ro.build.display.id ro.build.version.release ro.build.version.sdk ro.build.version.incremental ro.build.version.security_patch ro.build.type ro.build.tags ro.mi.os.version.name ro.mi.os.version.code ro.mi.os.version.incremental ro.miui.ui.version.name ro.miui.region ro.boot.hwc ro.boot.slot_suffix ro.boot.verifiedbootstate ro.boot.flash.locked ro.boot.vbmeta.device_state ro.boot.warranty_bit ro.vendor.build.fingerprint ro.vendor.build.version.incremental ro.system.build.fingerprint ro.odm.build.fingerprint ro.product.vendor.device ro.board.platform ro.soc.model ro.kernel.version; do echo "$p=$(getprop $p)"; done'
run 01_device/rom_id_props.txt 20 'getprop | grep -iE "lineage|crdroid|evolution|aosp|hyperos|miui|mi\.os|xiaomi|derp|pixel|rom|\.version|flavor|lx"'
run 01_device/by-name.txt 10 'ls -l /dev/block/by-name/'
run 01_device/mapper.txt 10 'ls -l /dev/block/mapper/'
run 01_device/cmdline.txt 5 'cat /proc/cmdline'
run 01_device/bootconfig.txt 5 'cat /proc/bootconfig'
for s in current-kmi supported-kmis is-ab-device default-partition available-partitions slot-suffix read-config; do
  run "01_device/ksud_boot-info_$s.txt" 15 "$K boot-info $s"
done
for bp in /system/build.prop /system/system/build.prop /vendor/build.prop /product/etc/build.prop /odm/etc/build.prop /system_ext/etc/build.prop /vendor/odm/etc/build.prop /vendor_dlkm/etc/build.prop /system_dlkm/etc/build.prop; do
  [ -f "$bp" ] && cp "$bp" "$OUT/01_device/buildprops/$(echo "$bp" | tr '/' '_')" 2>/dev/null
done
run 01_device/mounts.txt 10 'cat /proc/mounts'

# ---------------- 0.2 kernel ----------------
run 02_kernel/uname.txt 5 'uname -a'
run 02_kernel/proc_version.txt 5 'cat /proc/version'
run 02_kernel/ksud_debug_version.txt 10 "$K debug version"
run 02_kernel/ksud_debug_info.txt 10 "$K debug info"
if [ -f /proc/config.gz ]; then
  run 02_kernel/config.txt 20 'zcat /proc/config.gz'
  run 02_kernel/config_key.txt 10 "grep -E 'CONFIG_(MODVERSIONS|MODULE_SIG|KALLSYMS|KPROBES|DEBUG_FS|TYPEC|UCSI|KSU|KPM|LOCALVERSION|ANDROID_KABI|GKI|QTI_BATTERY|BATTERY_CHARGER|QCOM_PMIC_GLINK|UCSI_GLINK|USB_PD|POWER_SUPPLY|THERMAL)' $OUT/02_kernel/config.txt"
else
  echo "no /proc/config.gz" > "$OUT/02_kernel/config_key.txt"
fi
run 02_kernel/kallsyms_meta.txt 30 'echo "kptr_restrict=$(cat /proc/sys/kernel/kptr_restrict)"; echo "lines=$(wc -l < /proc/kallsyms)"; head -5 /proc/kallsyms'
run 02_kernel/kallsyms_module_counts.txt 60 "awk 'NF>=4 {print \$4}' /proc/kallsyms | sort | uniq -c | sort -rn"

# ---------------- 0.3 root / KPM / modules ----------------
run 03_root/manager_pkg.txt 20 'for p in com.sukisu.nova com.sukisu.ultra me.weishu.kernelsu; do echo "== $p"; dumpsys package $p 2>/dev/null | grep -E "versionName|versionCode|firstInstallTime|lastUpdateTime|codePath" | head -8; done'
run 03_root/data_adb_ls.txt 15 'ls -la /data/adb/; for d in /data/adb/*/; do echo "== $d"; ls -la "$d" 2>&1 | head -60; done'
run 03_root/ksud_version.txt 10 "$K -V"
run 03_root/ksud_module_list.txt 20 "$K module list"
run 03_root/ksud_kpm_version.txt 10 "$K kpm version"
run 03_root/ksud_kpm_num.txt 10 "$K kpm num"
run 03_root/ksud_kpm_list.txt 10 "$K kpm list"
run 03_root/ksud_feature_list.txt 10 "$K feature list"
run 03_root/kpm_dir.txt 10 'ls -laR /data/adb/kpm 2>&1 | head -100'
# per-module detail + summary
SUM=$OUT/03_root/modules_summary.tsv
printf 'id\tname\tversion\tenabled\thas_webroot\tcharge_related_guess\tflags\n' > "$SUM"
for m in /data/adb/modules/*/; do
  id=$(basename "$m")
  dst=$OUT/03_root/modules/$id
  mkdir -p "$dst"
  ls -la "$m" > "$dst/ls.txt" 2>&1
  for f in "$m"module.prop "$m"*.sh "$m"system.prop "$m"sepolicy.rule; do copy_small "$f" "$dst"; done
  name=$(grep -m1 '^name=' "$m/module.prop" 2>/dev/null | cut -d= -f2-)
  ver=$(grep -m1 '^version=' "$m/module.prop" 2>/dev/null | cut -d= -f2-)
  flags=""; for fl in disable remove skip_mount update; do [ -e "$m$fl" ] && flags="$flags$fl,"; done
  en=yes; case "$flags" in *disable*|*remove*) en=no;; esac
  wr=no; [ -d "${m}webroot" ] && wr=yes
  cr=no; if cat "$m"module.prop "$m"*.sh "$m"system.prop 2>/dev/null | grep -qiE 'charg|batt|thermal|fast_?charge|current|ffc|pps|hvdcp|power_supply|input_current|constant_charge|step_chg|jeita'; then cr=yes; fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$name" "$ver" "$en" "$wr" "$cr" "$flags" >> "$SUM"
  [ -d "${m}system" ] && find "${m}system" -maxdepth 6 -type f 2>/dev/null | head -200 > "$dst/system_overlay_files.txt"
done
# charge/thermal-related state dirs and boot script dirs in /data/adb
for d in /data/adb/*/; do
  case "$(basename "$d")" in
    *charg*|*batt*|*therm*|*power*|post-fs-data.d|service.d|boot-completed.d)
      dd2=$OUT/03_root/adb_state/$(basename "$d")
      mkdir -p "$dd2"; ls -la "$d" > "$dd2/ls.txt" 2>&1
      for f in "$d"*; do copy_small "$f" "$dd2"; done;;
  esac
done
run 03_root/webui_modules.txt 10 'for m in /data/adb/modules/*/; do [ -d "${m}webroot" ] && echo "$m"; done'

# ---------------- 0.4 charging stack ----------------
KW='charg|batt|pmic|glink|ucsi|typec|pd|usb|qti|xm|mi_|cp|gauge|fg|thermal|bms|pps|qc|ln8|sc8|bq2|nu2|hl7|pca9|cps|upm|sgm|max77|rt9|smb'
run 04_charging/proc_modules.txt 10 'cat /proc/modules'
run 04_charging/proc_modules_filtered.txt 10 "grep -iE '$KW' /proc/modules"
run 04_charging/module_dirs.txt 30 'for d in /vendor_dlkm/lib/modules /vendor/lib/modules /lib/modules /system_dlkm/lib/modules /system/lib/modules; do echo "== $d"; ls -la "$d" 2>&1 | head -800; done'
for d in /vendor_dlkm/lib/modules /vendor/lib/modules /lib/modules /system_dlkm/lib/modules; do
  for f in "$d"/modules.load* "$d"/modules.dep "$d"/modules.blocklist "$d"/modules.alias; do
    [ -f "$f" ] && cp "$f" "$OUT/04_charging/$(echo "$f" | tr '/' '_')" 2>/dev/null
  done
done
n=0
for ko in $(ls /vendor_dlkm/lib/modules/*.ko /vendor/lib/modules/*.ko /lib/modules/*.ko /system_dlkm/lib/modules/*.ko 2>/dev/null | grep -iE 'charg|batt|glink|ucsi|typec|usbpd|pd_|_pd|xm|mi_|cp|gauge|fg|pmic|qti_|ln8|sc8|bq2|nu2|hl7|pca9|cps|upm|sgm|thermal|bms|pps|hvdcp|qc'); do
  n=$((n+1)); [ $n -gt 200 ] && break
  timeout 5 modinfo "$ko" > "$OUT/04_charging/modinfo/$(echo "$ko" | tr '/' '_').txt" 2>&1
done
echo "modinfo_count=$n" >> "$LOG"
# device tree
run 04_charging/dt_compatible_all.txt 90 'DT=/proc/device-tree; [ -d $DT ] || DT=/sys/firmware/devicetree/base; find $DT/ -maxdepth 8 -name compatible 2>/dev/null | while read -r c; do printf "%s\t%s\n" "${c%/compatible}" "$(tr "\000" "," < "$c")"; done'
run 04_charging/dt_compatible_filtered.txt 10 "grep -iE 'charg|batt|pmic|glink|ucsi|typec|pd|usb|chg|fg|gauge|cp|sc8|bq|ln8|nu2|mp2|rt9|sy6|hl7|pca|xm|mi_|smb|cps|max77|sgm|upm|pm8|pmk|pmih|pm7|thermal|adc|vadc|bms|qbg' $OUT/04_charging/dt_compatible_all.txt"
# power_supply / typec / usb_power_delivery
run 04_charging/power_supply_list.txt 5 'ls -la /sys/class/power_supply/'
run 04_charging/power_supply_uevent.txt 20 'for d in /sys/class/power_supply/*; do echo "== $d"; timeout 3 cat $d/uevent; done'
dumpnodes_out() { dumpnodes "$1" "$2" >> "$3"; }
: > "$OUT/04_charging/power_supply_nodes.tsv"
for d in /sys/class/power_supply/*; do dumpnodes_out "$d" 1 "$OUT/04_charging/power_supply_nodes.tsv"; done
: > "$OUT/04_charging/typec_nodes.tsv"
[ -d /sys/class/typec ] && for d in /sys/class/typec/*; do dumpnodes_out "$d" 3 "$OUT/04_charging/typec_nodes.tsv"; done
run 04_charging/typec_ls.txt 10 'ls -laR /sys/class/typec/ 2>&1 | head -300'
: > "$OUT/04_charging/usb_pd_nodes.tsv"
[ -d /sys/class/usb_power_delivery ] && for d in /sys/class/usb_power_delivery/*; do dumpnodes_out "$d" 4 "$OUT/04_charging/usb_pd_nodes.tsv"; done
run 04_charging/sys_class_ls.txt 5 'ls /sys/class/'
: > "$OUT/04_charging/private_class_nodes.tsv"
for c in $(ls /sys/class/ | grep -iE 'qcom|batt|charg|xm|mi_|power|usbpd|glink|pd|bms|fg|cp|pmic|qti'); do
  [ "$c" = power_supply ] && continue
  echo "## /sys/class/$c" >> "$OUT/04_charging/private_class_nodes.tsv"
  for d in /sys/class/$c /sys/class/$c/*; do
    [ -e "$d" ] && dumpnodes_out "$d" 1 "$OUT/04_charging/private_class_nodes.tsv"
  done
done
# thermal
run 04_charging/dumpsys_battery.txt 15 'dumpsys battery'
run 04_charging/dumpsys_thermalservice.txt 20 'dumpsys thermalservice'
run 04_charging/procs.txt 10 'ps -A -o PID,USER,NAME,ARGS | grep -iE "thermal|charge|batt|power|mi_thermald|thermal-engine"'
run 04_charging/thermal_zones.tsv 30 'for z in /sys/class/thermal/thermal_zone*; do printf "%s\t%s\t%s\n" "$z" "$(cat $z/type 2>/dev/null)" "$(timeout 2 cat $z/temp 2>/dev/null)"; done'
run 04_charging/cooling_devices.tsv 30 'for c in /sys/class/thermal/cooling_device*; do printf "%s\t%s\t%s\t%s\n" "$c" "$(cat $c/type 2>/dev/null)" "$(timeout 2 cat $c/cur_state 2>/dev/null)" "$(timeout 2 cat $c/max_state 2>/dev/null)"; done'
run 04_charging/vendor_etc_thermal_list.txt 20 'for d in /vendor/etc /odm/etc /vendor/odm/etc /system/etc /product/etc; do ls -la $d 2>/dev/null | grep -iE "thermal|charg|batt|power|mi_thermald" | sed "s|^|$d: |"; done'
for d in /vendor/etc /odm/etc /vendor/odm/etc; do
  for f in $(ls "$d" 2>/dev/null | grep -iE 'thermal|charg|batt|mi_thermald'); do
    [ -f "$d/$f" ] && [ "$(stat -c %s "$d/$f")" -le 1048576 ] && cp "$d/$f" "$OUT/04_charging/vendor_etc/$(echo "$d" | tr '/' '_')__$f" 2>/dev/null
  done
done
run 04_charging/debugfs_names.txt 10 'ls /sys/kernel/debug/ 2>&1 | head -200'

# ---------------- logs ----------------
LKW='pd|pps|apdo|pdo|qc|hvdcp|aicl|icl|battery_chg|battmngr|charger|charge|usbpd|typec|ucsi|glink|thermal|mipps|verif|adapter|cp_|charge_pump|fcc|fv'
run 05_logs/dmesg_full.txt 20 'dmesg'
run 05_logs/dmesg_filtered.txt 10 "grep -iE '$LKW' $OUT/05_logs/dmesg_full.txt"
run 05_logs/logcat_filtered.txt 60 "logcat -b all -d 2>/dev/null | grep -iE '$LKW'"

# ---------------- summary + archive ----------------
{
  echo "ts=$TS"
  grep -E 'ro.product.device=|ro.product.model=|ro.build.version.release=|ro.build.version.sdk=|ro.build.version.incremental=|ro.build.fingerprint=|ro.boot.slot_suffix=' "$OUT/01_device/getprop_key.txt"
  echo "kernel=$(uname -r)"
  echo "ksud=$(cat "$OUT/03_root/ksud_version.txt" 2>/dev/null)"
  echo "kpm_num=$(cat "$OUT/03_root/ksud_kpm_num.txt" 2>/dev/null)"
  echo "modules=$(($(wc -l < "$SUM") - 1))"
  echo "charge_related_modules=$(awk -F'\t' 'NR>1 && $6=="yes"' "$SUM" | wc -l)"
  echo "--- files:"; find "$OUT" -type f -exec ls -l {} \; | awk '{print $5"\t"$NF}'
} > "$OUT/SUMMARY.txt" 2>&1
cd "$BASE" && tar -czf "$TS.tar.gz" "$TS" 2>>"$LOG"
echo "OUC_ARCHIVE=$BASE/$TS.tar.gz"
