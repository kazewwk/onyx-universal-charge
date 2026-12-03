#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Start tools/chglog.sh detached from the adb session, so it keeps running
# after the USB cable is moved from the PC to a charger.
#   usage: su -c "sh /data/local/tmp/ouc/chglog_start.sh [duration_s] [interval_s]"
BASE=/data/local/tmp/ouc/chglog
mkdir -p "$BASE"
if [ -s "$BASE/running.pid" ] && kill -0 "$(cat "$BASE/running.pid")" 2>/dev/null; then
  echo "already running pid=$(cat "$BASE/running.pid")"; exit 0
fi
setsid nohup sh /data/local/tmp/ouc/chglog.sh "$@" < /dev/null > "$BASE/nohup.out" 2>&1 &
sleep 2
echo "started pid=$(cat "$BASE/running.pid" 2>/dev/null)"
