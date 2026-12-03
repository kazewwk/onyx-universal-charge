#!/system/bin/sh
# OUC phase 1: READ-ONLY partition backup (Claude, 2026-12-03).
# Reads an explicit allow-list of partitions with `cat` and writes the images
# plus sha256 into /data/local/tmp/ouc/backup/<ts>/ for `adb pull`.
# Never touches modem/persist/efs/modemst*/fsg/fsc/xbl/abl or any other
# partition; never writes to a block device.
# Usage: su -c "sh /data/local/tmp/ouc/phase1_backup.sh [info]"

ALLOW="boot init_boot vendor_boot dtbo vbmeta vbmeta_system"
MAPPER="vendor_dlkm"

TS=$(date -u +%Y%m%dT%H%M%SZ)
OUT=/data/local/tmp/ouc/backup/$TS

list() {
  for p in $ALLOW; do for s in _a _b; do
    d=/dev/block/by-name/$p$s
    [ -e "$d" ] && echo "$p$s $(readlink -f "$d") $(blockdev --getsize64 "$(readlink -f "$d")")"
  done; done
  for m in $MAPPER; do for s in _a _b; do
    d=/dev/block/mapper/$m$s
    [ -e "$d" ] && echo "$m$s $(readlink -f "$d") $(blockdev --getsize64 "$d")"
  done; done
}

if [ "$1" = "info" ]; then
  echo "slot=$(getprop ro.boot.slot_suffix)"
  echo "fingerprint=$(getprop ro.build.fingerprint)"
  echo "crdroid=$(getprop ro.crdroid.build.version) $(getprop ro.crdroid.version)"
  list
  df -k /data | tail -1
  exit 0
fi

mkdir -p "$OUT"
{
  echo "slot=$(getprop ro.boot.slot_suffix)"
  echo "fingerprint=$(getprop ro.build.fingerprint)"
  echo "crdroid=$(getprop ro.crdroid.build.version) $(getprop ro.crdroid.version)"
  echo "proc_version=$(cat /proc/version)"
} > "$OUT/source.txt"
list > "$OUT/partitions.txt"

# sizes in KiB: mksh arithmetic is 32-bit, bytes would overflow
need_k=0; while read -r n d sz; do need_k=$((need_k + sz / 1024)); done < "$OUT/partitions.txt"
free_k=$(df -k /data | tail -1 | awk '{print $4}')
echo "need_kib=$need_k free_kib=$free_k" >> "$OUT/source.txt"
if [ "$free_k" -le $((need_k + 1048576)) ]; then
  echo "ERROR: not enough space (need ${need_k} KiB + 1 GiB margin, free ${free_k} KiB)"; exit 1
fi

while read -r n d sz; do
  cat "$d" > "$OUT/$n.img" || echo "ERROR reading $n" >> "$OUT/errors.txt"
  got=$(stat -c %s "$OUT/$n.img")
  [ "$got" = "$sz" ] || echo "SIZE MISMATCH $n dev=$sz img=$got" >> "$OUT/errors.txt"
done < "$OUT/partitions.txt"
cd "$OUT" && sha256sum *.img > SHA256SUMS
cat "$OUT/SHA256SUMS"
[ -s "$OUT/errors.txt" ] && cat "$OUT/errors.txt"
echo "OUC_BACKUP=$OUT"
