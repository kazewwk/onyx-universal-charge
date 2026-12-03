#!/system/bin/sh
# OUC phase-0 supplementary #2, READ-ONLY (Claude, 2026-12-03).
# Run as: su -c "sh /data/local/tmp/ouc/phase0_supp2.sh"
# Writes ONLY under $OUT and $OUT.tar.gz.

TS=$(date -u +%Y%m%dT%H%M%SZ)
BASE=/data/local/tmp/ouc/recon
OUT=$BASE/supp2_$TS
mkdir -p "$OUT/init_rc" "$OUT/sysfs"
LOG=$OUT/commands.log
echo "OUC phase0 supp2 start $TS" > "$LOG"
run() { f=$1; t=$2; shift 2; s=$(date +%s); timeout "$t" sh -c "$*" > "$OUT/$f" 2>&1; echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) rc=$? dur=$(( $(date +%s) - s ))s $f :: $*" >> "$LOG"; }
dumpnodes() {
  find "$1/" -maxdepth "$2" -type f 2>/dev/null | grep -vE '/power/|/uevent_helper$' | while read -r p; do
    m=$(stat -c %A "$p" 2>/dev/null)
    case "$m" in *r*) v=$(timeout 2 head -c 4096 "$p" 2>&1 | tr '\n\000\t' '   ');; *) v="<no read bit>";; esac
    printf '%s\t%s\t%s\n' "$p" "$m" "$v"
  done
}

# security / boot state side-evidence (props, cmdline, bootconfig may be spoofed by SUSFS/PIF)
run selinux.txt 5 'getenforce; cat /sys/fs/selinux/enforce'
run susfs_info.txt 10 'ls -la /data/adb/ksu/ 2>&1; ls /sys/kernel/ 2>&1 | head -80'
run dmesg_boot_avb.txt 10 "dmesg | grep -iE 'avb|verity|vbmeta|verifiedboot|orange|unlocked|green|androidboot' | head -100"
run soc_info.txt 10 'for f in /sys/devices/soc0/*; do [ -f "$f" ] && printf "%s\t%s\n" "$f" "$(timeout 2 head -c 512 "$f" | tr "\n\000" "  ")"; done'
run firmware_images.txt 15 'ls -la /vendor/firmware_mnt/image/ 2>&1 | head -120; echo ---; ls -la /vendor/firmware/ 2>&1 | grep -iE "adsp|charg|batt|pd|cp|mca|sc85|bq27" | head -60'
run adsp_version_strings.txt 30 'for f in /vendor/firmware_mnt/image/adsp.mdt /vendor/firmware_mnt/image/adsp.b00 /vendor/firmware_mnt/image/adsp.mbn; do [ -f "$f" ] && { echo "== $f"; strings -n 8 "$f" 2>/dev/null | grep -iE "QC_IMAGE_VERSION|OEM_IMAGE|ADSP\.|BUILD|version" | head -20; }; done'

# who owns / writes charging nodes: SELinux labels + processes + init services + HALs
run ls_Z_power_supply.txt 15 'for d in /sys/class/power_supply/*; do echo "== $d"; ls -lZL "$d/" 2>&1 | head -120; done'
run ls_Z_private.txt 15 'for c in xm_power qcom-battery smart_charge; do for d in /sys/class/$c /sys/class/$c/*; do [ -e "$d" ] && { echo "== $d"; ls -lZL "$d/" 2>&1 | head -150; }; done; done'
run ps_full.txt 15 'ps -A -Z -o LABEL,PID,PPID,USER,NAME'
run vendor_bin_charge.txt 10 'for d in /vendor/bin /vendor/bin/hw /odm/bin /system/bin /system_ext/bin; do ls -la $d 2>/dev/null | grep -iE "thermal|charg|batt|mca|power|health|micharge|mi_thermald" | sed "s|^|$d: |"; done'
run hal_services.txt 30 'service list 2>/dev/null | grep -iE "charg|batt|health|thermal|power|usb|xiaomi|mi"; echo ---; lshal -i 2>/dev/null | grep -iE "charg|batt|health|thermal|power|usb|xiaomi" | head -60'
run init_grep.txt 20 "grep -lE 'micharge|mca|charg|batt|thermal|mi_thermald|thermal-engine|health' /vendor/etc/init/*.rc /odm/etc/init/*.rc /system/etc/init/*.rc /system_ext/etc/init/*.rc /product/etc/init/*.rc 2>/dev/null"
for f in $(cat "$OUT/init_grep.txt" 2>/dev/null); do
  [ -f "$f" ] && [ "$(stat -c %s "$f")" -le 262144 ] && cp "$f" "$OUT/init_rc/$(echo "$f" | tr '/' '_')" 2>/dev/null
done
run init_svc_state.txt 10 'getprop | grep -E "init\.svc\.(.*charg|.*batt|.*thermal|.*health|.*micharge|.*mca|.*power)"'
run dumpsys_list_charge.txt 10 'dumpsys -l | grep -iE "charg|batt|thermal|health|power|usb"'

# Xiaomi thermal_message + MCA platform device dirs (not all nodes live under /sys/class)
run sysfs/thermal_message.tsv 20 'for d in /sys/class/thermal/thermal_message /sys/devices/virtual/thermal/thermal_message; do [ -d "$d" ] && find "$d/" -maxdepth 1 -type f | while read -r p; do printf "%s\t%s\t%s\n" "$p" "$(stat -c %A "$p")" "$(timeout 2 head -c 1024 "$p" 2>&1 | tr "\n\000\t" "   ")"; done; done'
: > "$OUT/sysfs/mca_platform_devices.tsv"
for d in /sys/devices/platform/soc/soc:mca_* /sys/devices/platform/soc/soc:qcom,pmic_glink /sys/devices/platform/soc/soc:xm_*; do
  [ -d "$d" ] && dumpnodes "$d" 1 >> "$OUT/sysfs/mca_platform_devices.tsv"
done
run sysfs/mca_platform_ls.txt 10 'ls -la /sys/devices/platform/soc/ | grep -iE "mca|glink|charg|batt|xm_|thermal|usb|typec"'
run sysfs/i2c_charging_chips.txt 20 'for d in /sys/bus/i2c/devices/*; do n=$(cat $d/name 2>/dev/null); case "$n" in *sc85*|*bq*|*hl76*|*ln8*|*nu2*|*cp*|*charg*|*fg*|*gauge*|*pca*|*fsa*|*rt*|*sgm*|*upm*|*cps*) printf "%s\t%s\t%s\n" "$d" "$n" "$(readlink $d/driver)";; esac; done'
run sysfs/drivers_charging.txt 10 'ls /sys/bus/platform/drivers/ /sys/bus/i2c/drivers/ 2>/dev/null | grep -iE "mca|sc85|bq|hl76|charg|batt|glink|ucsi|pd|cp|fg|gauge|thermal"'

# onyxcharge runtime state (read-only): what has it recorded about this phone
run onyxcharge_state_ls.txt 10 'ls -la /data/adb/onyxcharge-state/ 2>&1'

cd "$BASE" && tar -czf "supp2_$TS.tar.gz" "supp2_$TS" 2>>"$LOG"
echo "OUC_ARCHIVE=$BASE/supp2_$TS.tar.gz"
