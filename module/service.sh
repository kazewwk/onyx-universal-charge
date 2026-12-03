#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}
. "$OUC_MODULE/bin/ouc-common.sh"
. "$OUC_MODULE/bin/ouc-lifecycle.sh"

while [ "$(getprop sys.boot_completed)" != 1 ]; do
    sleep 2
done

ouc_load_config && [ "$persist:$mode" = 1:auto ] || exit 0
ouc_control_lock || exit 1
ouc_load_config && [ "$persist:$mode" = 1:auto ] || exit 0
ouc_enable
