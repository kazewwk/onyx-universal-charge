#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-only
# 为 onyx 提供 OUC 模块、KPM 和分区镜像的分级回滚。默认仅校验备份并显示计划。
set -euo pipefail

fail() {
    printf '错误：%s\n' "$*" >&2
    exit 1
}

usage() {
    cat >&2 <<'EOF'
用法：
  rollback L0 [--execute]
  rollback L1 [--execute]
  rollback L2
  rollback L3 <备份目录> <a|b> [分区...] [--execute]
  rollback L4
L3 省略分区时选中指定槽的六个物理分区。vendor_dlkm 须单独指定。
EOF
    exit 1
}

confirm_plan() {
    local answer
    printf '请输入「确认」或「CONFIRM」继续：'
    # 只读一行，并拒绝含有空字节的输入。
    if ! head -n 1 | (
        if IFS= read -r -d '' answer; then
            exit 1
        fi
        if [[ $answer == *$'\n' ]]; then
            answer=${answer%$'\n'}
            answer=${answer%$'\r'}
        fi
        [[ $answer == 确认 || $answer == CONFIRM ]]
    ); then
        printf '\n' >&2
        fail '未确认，已中止。'
    fi
    printf '\n'
}

fastboot_var() {
    local serial=$1 name=$2 output line value=''
    local field="^[[:blank:]]*(\\(bootloader\\)[[:blank:]]+)?$name:[[:blank:]]*([^[:space:]]+)[[:blank:]]*$"
    output=$(fastboot -s "$serial" getvar "$name" 2>&1) || return 1
    while IFS= read -r line; do
        if [[ ${line%$'\r'} =~ $field ]]; then
            [[ -z $value ]] || return 1
            value=${BASH_REMATCH[2]}
        fi
    done <<< "$output"
    [[ -n $value ]] || return 1
    printf '%s\n' "$value"
}

verified_serial() {
    local tool=$1 listing line serial='' state='' extra='' product count=0
    command -v "$tool" >/dev/null || fail "找不到 $tool，请将 Android 平台工具加入 PATH。"
    listing=$("$tool" devices 2>/dev/null) || fail "无法执行 $tool devices。"
    while IFS= read -r line; do
        line=${line%$'\r'}
        [[ $line =~ ^[[:blank:]]*$ ]] && continue
        [[ $tool == adb && $line == 'List of devices attached' ]] && continue
        IFS=$' \t' read -r serial state extra <<< "$line"
        ((count += 1))
    done <<< "$listing"
    [[ $count == 1 ]] || fail "$tool 必须恰好检测到一台设备（当前 $count 台）。"
    [[ -n $serial && $serial != -* && $serial != *[!0-9A-Za-z._:%\[\]-]* && -z $extra ]] ||
        fail "$tool 返回的设备记录无效。"

    if [[ $tool == adb ]]; then
        [[ $state == device ]] || fail 'ADB 设备需要联机并完成 USB 调试授权。'
        product=$(adb -s "$serial" shell getprop ro.product.device 2>/dev/null) ||
            fail '无法读取 ADB 设备代号。'
    else
        [[ $state == fastboot ]] || fail '设备需要处于 fastboot 模式。'
        product=$(fastboot_var "$serial" product) || fail '无法读取 fastboot 设备代号。'
    fi
    [[ ${product%$'\r'} == onyx ]] || fail '设备代号校验失败，要求 onyx。'
    printf '%s\n' "$serial"
}

adb_root() {
    # ADB 会拼接 shell 的参数。在传给设备的命令中保留 su 所需的引号。
    MSYS2_ARG_CONV_EXCL='*' adb -s "$1" shell "su -c '$2'"
}

rollback_modules() {
    local level=$1 execute=$2 serial output line
    local module_probe='if test -d /data/adb/modules/ouc; then echo present; else echo absent; fi'
    local -a commands
    if [[ $level == L0 ]]; then
        commands=("$module_probe" 'ksud module disable ouc' 'ksud module uninstall ouc')
    else
        commands=('ksud kpm list' 'ksud kpm unload ouc')
    fi

    printf '%s 回滚计划（仅当找到 ouc 时执行禁用或卸载）：\n' "$level"
    printf '%s\n' '  adb devices' '  adb -s "<设备序列号>" shell getprop ro.product.device'
    for line in "${commands[@]}"; do
        printf '  adb -s "<设备序列号>" shell "su -c '\''%s'\''"\n' "$line"
    done
    [[ $execute == true ]] || return 0
    confirm_plan
    serial=$(verified_serial adb) || exit 1

    output=$(adb_root "$serial" "${commands[0]}" 2>/dev/null) || fail '无法检查 ouc 的状态。'
    if [[ $level == L0 ]]; then
        case ${output%$'\r'} in
            absent) printf '%s\n' 'OUC 模块未安装，无需操作。'; return 0 ;;
            present) ;;
            *) fail '无法识别 OUC 模块的检查结果。' ;;
        esac
        adb_root "$serial" "${commands[1]}" >/dev/null 2>&1 || fail '禁用 OUC 模块失败。'
        adb_root "$serial" "${commands[2]}" >/dev/null 2>&1 ||
            fail 'OUC 模块已禁用，标记卸载失败。'
        printf '%s\n' 'OUC 模块已禁用，已标记为下次开机时卸载。'
    else
        local found=false
        while IFS= read -r line; do
            if [[ ${line%$'\r'} =~ ^[[:blank:]]*ouc[[:blank:]]*$ ]]; then
                found=true
                break
            fi
        done <<< "$output"
        if [[ $found == false ]]; then
            printf '%s\n' 'KPM ouc 未加载，无需操作。'
            return 0
        fi
        adb_root "$serial" "${commands[1]}" >/dev/null 2>&1 || fail '卸载 KPM ouc 失败。'
        printf '%s\n' 'KPM ouc 已卸载。'
    fi
}

inspect_image() {
    local dir=$1 target=$2 image="$1/$2.img"
    local line name node bytes extra expected_hash='' expected_size='' hash size
    local sha_record='^\\?([0-9a-fA-F]{64}) [ *](.+)$'
    [[ -f $image && -r $image ]] || fail "镜像文件不存在或不可读：$image"

    [[ -f $dir/SHA256SUMS && -r $dir/SHA256SUMS ]] || fail '缺少可读的 SHA256SUMS。'
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line#$'\xEF\xBB\xBF'}
        if [[ ${line%$'\r'} =~ $sha_record ]]; then
            name=${BASH_REMATCH[2]}
            # 清单中的路径只用于匹配文件名，实际读取固定位置的镜像。
            name=${name##*/}
            name=${name##*\\}
            if [[ $name == "$target.img" ]]; then
                [[ -z $expected_hash ]] || fail "SHA256SUMS 中有重复记录：$target.img"
                expected_hash=${BASH_REMATCH[1]}
            fi
        fi
    done < "$dir/SHA256SUMS"
    [[ -n $expected_hash ]] || fail "SHA256SUMS 中缺少有效记录：$target.img"
    expected_hash=$(printf '%s' "$expected_hash" | tr 'A-F' 'a-f') || fail '无法读取预期的 SHA256。'

    if command -v sha256sum >/dev/null; then
        hash=$(sha256sum 2>/dev/null < "$image") || fail "无法计算 SHA256：$image"
    elif command -v shasum >/dev/null; then
        hash=$(shasum -a 256 2>/dev/null < "$image") || fail "无法计算 SHA256：$image"
    else
        fail '找不到 sha256sum 或 shasum。'
    fi
    [[ ${hash%% *} == "$expected_hash" ]] || fail "SHA256 校验失败：$image"

    [[ -f $dir/partitions.txt && -r $dir/partitions.txt ]] || fail '缺少可读的 partitions.txt。'
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line#$'\xEF\xBB\xBF'}
        IFS=$' \t' read -r name node bytes extra <<< "${line%$'\r'}"
        if [[ $name == "$target" ]]; then
            [[ -z $expected_size ]] || fail "partitions.txt 中有重复记录：$target"
            [[ -n $node && $bytes =~ ^[0-9]+$ && -z $extra ]] || fail "分区大小记录无效：$target"
            expected_size=${bytes#"${bytes%%[!0]*}"}
            expected_size=${expected_size:-0}
        fi
    done < "$dir/partitions.txt"
    [[ -n $expected_size ]] || fail "partitions.txt 中缺少大小记录：$target"
    size=$(wc -c 2>/dev/null < "$image") || fail "无法读取镜像大小：$image"
    [[ ${size//[[:space:]]/} == "$expected_size" ]] ||
        fail "镜像字节数与 partitions.txt 不符：$image"
    printf '%s %s\n' "$expected_hash" "$expected_size"
}

rollback_images() {
    local execute=$1 backup_dir=$2 slot=$3
    shift 3
    [[ $slot == a || $slot == b ]] || fail '槽位必须为 a 或 b。'
    if (( $# == 0 )); then
        set -- boot init_boot vendor_boot dtbo vbmeta vbmeta_system
    fi

    local partition target record digest size index serial mode
    local logical=false
    local seen=' '
    local -a targets=() records=()
    for partition; do
        case $partition in
            boot|init_boot|vendor_boot|dtbo|vbmeta|vbmeta_system) ;;
            vendor_dlkm) logical=true ;;
            *) fail "分区不在白名单：$partition" ;;
        esac
        [[ $seen != *" $partition "* ]] || continue
        seen+="$partition "
        targets+=("${partition}_$slot")
    done
    if [[ $logical == true ]] && (( ${#targets[@]} > 1 )); then
        fail '物理分区与逻辑分区须分两次刷写，请单独运行 vendor_dlkm。'
    fi

    [[ -n $backup_dir && -d $backup_dir ]] || fail "备份目录不存在：$backup_dir"
    [[ $backup_dir != - ]] || backup_dir=./-
    backup_dir=$(CDPATH= cd -P -- "$backup_dir" >/dev/null 2>&1 && pwd -P) ||
        fail '无法访问备份目录。'
    backup_dir=${backup_dir%/}
    for target in "${targets[@]}"; do
        record=$(inspect_image "$backup_dir" "$target") || exit 1
        records+=("$record")
    done

    printf '%s\n' 'L3 回滚计划（执行前复核整批镜像）：' \
        '  fastboot devices' '  fastboot -s "<设备序列号>" getvar product'
    if [[ $logical == true ]]; then
        printf '%s\n' '  fastboot -s "<设备序列号>" getvar is-userspace'
    fi
    for index in "${!targets[@]}"; do
        target=${targets[index]}
        read -r digest size <<< "${records[index]}"
        printf '  分区：%s；槽位：%s\n' "${target%_*}" "$slot"
        printf '  镜像：%s/%s.img\n  SHA256：%s\n  字节数：%s\n' "$backup_dir" "$target" "$digest" "$size"
        printf '  回滚：再次运行本脚本刷入同一备份（槽位 %s，分区 %s）。\n' "$slot" "${target%_*}"
        printf '  fastboot -s "<设备序列号>" flash %s %q\n' "$target" "$backup_dir/$target.img"
    done
    [[ $execute == true ]] || return 0
    confirm_plan
    serial=$(verified_serial fastboot) || exit 1
    for index in "${!targets[@]}"; do
        target=${targets[index]}
        record=$(inspect_image "$backup_dir" "$target") || exit 1
        [[ $record == "${records[index]}" ]] || fail "确认后备份清单已变更：$target.img"
    done
    if [[ $logical == true ]]; then
        if ! mode=$(fastboot_var "$serial" is-userspace) || [[ $mode != yes ]]; then
            fail 'vendor_dlkm 需要 fastbootd，请先手动运行 fastboot reboot fastboot，再重新运行本脚本。'
        fi
    fi
    for target in "${targets[@]}"; do
        fastboot -s "$serial" flash "$target" "$backup_dir/$target.img" >/dev/null 2>&1 ||
            fail "刷写 $target 失败，已停止。"
        printf '已刷入 %s。\n' "$target"
    done
    printf '%s\n' '如需重启请手动运行 fastboot reboot'
}

main() {
    (( $# > 0 )) || usage
    local level=$1 execute=false
    shift
    if (( $# > 0 )) && [[ ${!#} == --execute ]]; then
        execute=true
        set -- "${@:1:$#-1}"
    fi

    case $level in
        L0|L1)
            (( $# == 0 )) || usage
            rollback_modules "$level" "$execute"
            ;;
        L2)
            [[ $execute == false && $# == 0 ]] || usage
            printf '%s\n' \
                'L2 KernelSU 安全模式' \
                '1. 开机出现第一屏后，连续快速按下并松开音量下键 3 次以上，请勿长按。' \
                '2. 进入安全模式后，KernelSU 会禁用所有模块。模块写入 initrc 的代码仍会执行。' \
                '3. 可以获得 root shell 时，用 ksud module disable ouc 或 ksud module uninstall ouc 手动救援。' \
                '官方说明：https://kernelsu.org/zh_CN/guide/rescue-from-bootloop.html'
            ;;
        L3)
            (( $# >= 2 )) || usage
            rollback_images "$execute" "$@"
            ;;
        L4)
            [[ $execute == false && $# == 0 ]] || usage
            printf '%s\n' \
                'L4 重刷完整系统包' \
                '当前系统为 crDroid 13.1（Android 17，onyx）。请从 crDroid 官方渠道下载同版本完整包，在 recovery 中刷入；版本号与下载地址待维护者提供/确认。' \
                '小米官方线刷包会换回官方系统并清除 root，只作最后手段。先备份用户数据，核对机型与官方校验值后手动操作。'
            ;;
        *) usage ;;
    esac
}

main "$@"
