#!/system/bin/sh
# OUC phase-0 supplementary #3, READ-ONLY (Claude, 2026-12-03).
# Purpose: archive every property of the charging-related device-tree nodes
# (MCA strategy/protocol/thermal tables, charge pump, gauge, pmic_glink).
# They hold the stock ICL/FCC/step/thermal limits that serve as the baseline
# for judging "wrong software limits" in phase 3.
# Decoding is done on the PC (tools/recon/dt_decode.py) to keep this fast.
# Run as: su -c "sh /data/local/tmp/ouc/phase0_supp3.sh"
# Writes ONLY under $OUT and $OUT.tar.gz. The device tree is read-only.

TS=$(date -u +%Y%m%dT%H%M%SZ)
BASE=/data/local/tmp/ouc/recon
OUT=$BASE/supp3_$TS
mkdir -p "$OUT"
LOG=$OUT/commands.log
echo "OUC phase0 supp3 start $TS" > "$LOG"
note() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) $*" >> "$LOG"; }

DT=/sys/firmware/devicetree/base
[ -d "$DT/soc" ] || DT=/proc/device-tree
note "DT=$DT"

# 1. node list (relative to $DT/soc)
cd "$DT/soc" || { note "no $DT/soc"; exit 1; }
{
  for n in mca_* charger_partition smart_charge qcom,pmic_glink qcom,pmic_glink_log *thermal_message*; do
    [ -d "$n" ] && echo "$n"
  done
  find . -mindepth 2 -maxdepth 3 -type d \( -name 'sc8581*' -o -name 'sc8541*' -o -name 'hl7603*' \
       -o -name 'bq27z561*' -o -name 'fsa4480*' -o -name 'ln8000*' -o -name 'nu2115*' \) 2>/dev/null | sed 's#^\./##'
} | sort -u > "$OUT/dt_nodes.txt"
note "rc=$? nodes=$(wc -l < "$OUT/dt_nodes.txt") list"

# 2. raw archive of those subtrees (property files carry their real size)
# shellcheck disable=SC2046
timeout 90 tar -cf "$OUT/dt_charging_nodes.tar" $(cat "$OUT/dt_nodes.txt") 2>>"$LOG"
note "rc=$? tar dt_charging_nodes.tar"
timeout 30 tar -tvf "$OUT/dt_charging_nodes.tar" > "$OUT/dt_charging_nodes.list" 2>>"$LOG"
note "rc=$? entries=$(wc -l < "$OUT/dt_charging_nodes.list") tar list"

# 3. cheap cross-check on the phone: size of every property file
timeout 60 sh -c 'while read -r n; do find "$n" -type f -exec stat -c "%s %n" {} +; done' < "$OUT/dt_nodes.txt" > "$OUT/dt_prop_sizes.txt" 2>>"$LOG"
note "rc=$? props=$(wc -l < "$OUT/dt_prop_sizes.txt") sizes"

# 4. do the third-party module's custom interfaces exist? (read-only: ls/find only)
{
  echo "## module parameters of loaded mca_* modules"
  for d in /sys/module/mca_*/parameters; do [ -d "$d" ] && { echo "# $d"; ls "$d"; }; done
  echo "## onyx_fresh_apdo"
  ls -l /sys/module/mca_strategy_quickchg/parameters/onyx_fresh_apdo 2>&1
  echo "## onyx_manual_* under platform devices"
  find /sys/devices/platform/soc -maxdepth 2 -name 'onyx_manual_*' 2>/dev/null
  echo "## end"
} > "$OUT/onyx_custom_iface.txt" 2>&1
note "rc=$? onyx_custom_iface"

sha256sum "$OUT/dt_charging_nodes.tar" > "$OUT/dt_charging_nodes.tar.sha256"
cd "$BASE" && tar -czf "supp3_$TS.tar.gz" "supp3_$TS" 2>>"$LOG"
echo "OUC_ARCHIVE=$BASE/supp3_$TS.tar.gz"
