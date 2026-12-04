#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}

while [ "$(getprop sys.boot_completed)" != 1 ]; do
    sleep 2
done

[ -x "$OUC_MODULE/bin/oucd" ] && [ ! -e "$OUC_MODULE/disable" ] && [ ! -e "$OUC_MODULE/remove" ] || exit 0

# Both detach themselves (setsid, root cgroup). oucd owns the whole charging
# policy (thermal control and the KPM boost lease); the watchdog restarts the
# supervisor if something kills it.
nohup /system/bin/sh "$OUC_MODULE/bin/oucd-supervisor.sh" </dev/null >/dev/null 2>&1 &
nohup /system/bin/sh "$OUC_MODULE/bin/ouc-watchdog.sh" </dev/null >/dev/null 2>&1 &
