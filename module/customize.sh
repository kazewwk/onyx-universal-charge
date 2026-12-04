#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

[ "$(getprop ro.product.device)" = onyx ] || abort 'OUC 只支持 onyx。'
case ${ARCH:-$(uname -m)} in
    arm64|aarch64) ;;
    *) abort 'OUC 需要 arm64 系统。' ;;
esac
[ -s "$MODPATH/bin/oucd" ] || abort '安装包缺少 oucd。'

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

set_perm "$MODPATH/bin/oucd" 0 0 0755 || abort '无法设置 oucd 执行权限。'
for script in "$MODPATH/"*.sh "$MODPATH/bin/"*.sh "$MODPATH/etc/"*.sh; do
    set_perm "$script" 0 0 0755 || abort '无法设置 OUC 脚本执行权限。'
done

guard_dir=/data/adb/post-fs-data.d
guard_tmp=$guard_dir/.ouc-thermal-guard.$$
if ! mkdir -p "$guard_dir" || ! cp "$MODPATH/etc/ouc-thermal-guard.sh" "$guard_tmp" ||
    ! set_perm "$guard_tmp" 0 0 0755 || ! mv -f "$guard_tmp" "$guard_dir/ouc-thermal-guard.sh"; then
    rm -f "$guard_tmp"
    abort '无法安装开机温控回滚脚本。'
fi
ui_print 'OUC 安装完成。充电温控与第三方快充提升将在开机后由 oucd 启动。'
