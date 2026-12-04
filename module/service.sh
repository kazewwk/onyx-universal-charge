#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}
. "$OUC_MODULE/bin/ouc-common.sh"
. "$OUC_MODULE/bin/ouc-lifecycle.sh"

while [ "$(getprop sys.boot_completed)" != 1 ]; do
    sleep 2
done

if [ -x "$OUC_MODULE/bin/oucd" ] && [ ! -e "$OUC_MODULE/disable" ] && [ ! -e "$OUC_MODULE/remove" ]; then
    if command -v setsid >/dev/null 2>&1; then
        nohup setsid /system/bin/sh "$OUC_MODULE/bin/oucd-supervisor.sh" </dev/null >/dev/null 2>&1 &
    else
        nohup /system/bin/sh "$OUC_MODULE/bin/oucd-supervisor.sh" </dev/null >/dev/null 2>&1 &
    fi
fi

ouc_load_config && [ "$persist:$mode" = 1:auto ] || exit 0
ouc_control_lock || exit 1
ouc_load_config && [ "$persist:$mode" = 1:auto ] || exit 0
ouc_enable
