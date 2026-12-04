#!/system/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later

module=/data/adb/modules/ouc
list=/data/adb/ouc/thermal_installed.list
vendor=/data/vendor/thermal/config
backups=/data/adb/ouc/backup/thermal_config
guard=/data/adb/post-fs-data.d/ouc-thermal-guard.sh
missing=0
if [ ! -d "$module" ]; then
    missing=1
elif [ ! -e "$module/disable" ] && [ ! -e "$module/remove" ]; then
    exit 0
fi

if [ -e "$list" ] || [ -L "$list" ]; then
    [ -f "$list" ] && [ ! -L "$list" ] && [ ! -L "$vendor" ] && [ ! -L "$backups" ] || exit 1
    failed=0
    while IFS=' 	' read -r name expected stock ts extra || [ -n "$name" ]; do
        [ -n "$name" ] || continue
        case $name in
            *[!a-zA-Z0-9._-]*|thermal-.conf) failed=1; continue ;;
            thermal-*.conf) ;;
            *) failed=1; continue ;;
        esac
        case $expected$stock in *[!a-f0-9]*) failed=1; continue ;; esac
        case $ts in ''|*[!0-9]*) failed=1; continue ;; esac
        if [ "${#expected}" -ne 64 ] || [ "${#stock}" -ne 64 ] || [ -n "$extra" ]; then
            failed=1
            continue
        fi
        target=$vendor/$name
        backup=$backups/$name
        if [ -L "$target" ] || [ -L "$backup" ]; then
            failed=1
            continue
        fi
        if [ -e "$target" ]; then
            if [ ! -f "$target" ] || ! checksum=$(toybox sha256sum "$target"); then
                failed=1
                continue
            fi
            [ "${checksum%% *}" = "$expected" ] || continue
        fi
        if [ -f "$backup" ]; then
            mv -f "$backup" "$target" || failed=1
        elif [ -f "$target" ]; then
            rm -f "$target" || failed=1
        fi
    done < "$list"
    [ "$failed" -eq 0 ] && rm -f "$list" || exit 1
fi

if [ "$missing" -eq 1 ]; then
    rm -f "$guard"
fi
