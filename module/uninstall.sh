#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

OUC_MODULE=${0%/*}
. "$OUC_MODULE/bin/ouc-common.sh"
. "$OUC_MODULE/bin/ouc-lifecycle.sh"

ouc_control_lock || exit 1
ouc_defaults
ouc_disable || exit 1
rm -rf /data/adb/ouc
