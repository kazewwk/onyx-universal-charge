#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

[ "$(getprop ro.product.device)" = onyx ] || abort 'OUC 只支持 onyx。'

awk '
    $4 == "[mca_strategy_buckchg]" {
        if ($2 == "b" && $3 == "g_buckchg_info") info = 1
        if ($2 == "t" && $3 == "strategy_buckchg_monitor_workfunc") work = 1
    }
    END { exit !(info && work) }
' /proc/kallsyms || abort '缺少匹配的 Buck 充电模块符号。'

OUC_MODULE=$MODPATH
. "$OUC_MODULE/bin/ouc-common.sh"
ouc_kpm list >/dev/null 2>&1 &&
    ouc_kpm control --help >/dev/null 2>&1 || abort 'SukiSU KPM 接口不可用。'

if [ -d /data/adb/modules/onyxcharge ] && [ ! -e /data/adb/modules/onyxcharge/disable ] &&
    [ ! -e /data/adb/modules/onyxcharge/remove ]; then
    ui_print '警告：检测到已启用的 onyxcharge，请避免与 OUC 同时使用。'
fi

set_perm "$MODPATH/bin/ouc-ctl.sh" 0 0 0755
set_perm "$MODPATH/bin/ouc-daemon.sh" 0 0 0755
ui_print 'OUC 安装完成。默认采用原厂充电策略。'
