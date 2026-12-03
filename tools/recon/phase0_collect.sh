#!/system/bin/sh

# Phase 0 evidence collection. Device files are inputs only.
PATH=/system/bin:/system/xbin
LC_ALL=C
export PATH LC_ALL

BASE=/data/local/tmp/ouc/recon
KSUD=/data/adb/ksu/bin/ksud
BUSYBOX=/data/adb/ksu/bin/busybox
MANAGER=com.sukisu.nova
MODULE_RE='charg|batt|pmic|glink|ucsi|typec|pd|usb|qti|xm|mi_|cp|gauge|fg'
MODULE_GUESS_RE='charg|batt|thermal|temp|fast|current|ffc|pd|pps|qc|power_supply|input_current|constant_charge|acc'
DT_RE='charg|batt|pmic|glink|ucsi|typec|pd|usb|qcom,.*chg|fg|gauge|cp|sc8|bq|ln8|nu2|mp2|rt9|sy6|hl7|pca|xm|mi_|smb|sc89|cps|max77|sgm|upm|pm8|pmk|pmih|pm7'
CLASS_RE='qcom|battery|charg|xm|mi_|power|thermal|usbpd|glink|pd|bms|fg|cp'
LOG_RE='pd|pps|apdo|qc|hvdcp|aicl|icl|battery_chg|charger|charge|usbpd|typec|ucsi|glink|thermal|mipps'
TAB=$(printf '\t')
CR=$(printf '\r')
LF='
'

# Log argv with one double-quoted field per argument. Escape control
# characters and quotes so even a multiline shell or awk argument is exact.
log_step() {
    log_time=$1 log_status=$2 log_elapsed=$3 log_output=$4
    shift 4
    log_command= log_separator=
    for log_argument do
        log_command=$log_command$log_separator\"
        while [ -n "$log_argument" ]; do
            log_prefix=${log_argument%%[\"\\$TAB$CR$LF]*}
            log_command=$log_command$log_prefix
            log_argument=${log_argument#"$log_prefix"}
            [ -n "$log_argument" ] || break
            log_character=${log_argument%"${log_argument#?}"}
            log_argument=${log_argument#?}
            case "$log_character" in
                '"') log_command=$log_command'\"' ;;
                '\') log_command=$log_command'\\' ;;
                "$TAB") log_command=$log_command'\t' ;;
                "$CR") log_command=$log_command'\r' ;;
                "$LF") log_command=$log_command'\n' ;;
            esac
        done
        log_command=$log_command\"
        log_separator=' '
    done
    printf '%s\t%s\t%s\t%s\t%s\n' \
        "$log_time" "$log_status" "$log_elapsed" "$log_output" "$log_command" >> "$OUT/commands.log"
}

skip_step() {
    skip_output=$1 skip_reason=$2
    shift 2
    printf 'SKIP: %s\n' "$skip_reason" >> "$OUT/$skip_output"
    log_step "$(date -u '+%Y-%m-%dT%H:%M:%SZ')" 125 0 "$skip_output" SKIP "$skip_reason" "$@"
}

# Output files start empty in each run. Shared diagnostic files append.
run() {
    run_output=$1 run_seconds=$2
    shift 2
    run_time=$(date -u '+%s %Y-%m-%dT%H:%M:%SZ') || return 1
    run_started=${run_time%% *}
    run_remaining=$((deadline - run_started))
    if [ "$run_remaining" -le 0 ]; then
        cutoff=yes
        skip_step "$run_output" 'Collection deadline reached' "$@"
        return 125
    fi
    [ "$run_seconds" -le "$run_remaining" ] || run_seconds=$run_remaining
    timeout -k 1 "$run_seconds" "$@" >> "$OUT/$run_output" 2>&1
    run_result=$?
    run_finished=$(date +%s) || run_finished=$run_started
    log_step "${run_time#* }" "$run_result" "$((run_finished - run_started))" \
        "$run_output" timeout -k 1 "$run_seconds" "$@"
    return "$run_result"
}

find_read() {
    find_output=$1 find_seconds=$2
    shift 2
    if [ "$busybox_find" = yes ]; then
        run "$find_output" "$find_seconds" "$BUSYBOX" find -P "$@"
    else
        # Toybox defaults to physical traversal and may reject an explicit -P.
        run "$find_output" "$find_seconds" find "$@"
    fi
}

# Preserve the producer's exit status even if grep matches partial output.
run_filtered() {
    filter_output=$1 filter_seconds=$2 filter_pattern=$3
    shift 3
    run "$filter_output" "$filter_seconds" sh -c '
        status=$1 pattern=$2
        shift 2
        { "$@"; printf "%s\n" "$?" > "$status"; } | grep -iE "$pattern"
        grep_result=$?
        IFS= read -r producer_result < "$status" || exit 1
        [ "$producer_result" -eq 0 ] || exit "$producer_result"
        exit "$grep_result"
    ' sh "$WORK/filter_status" "$filter_pattern" "$@"
}

# Copy only regular files. The extra staging byte detects growth after stat.
copy_small() {
    copy_log=$1 copy_source=$2 copy_relative=$3 copy_limit=$4 copy_kind=$5
    case "$copy_relative" in
        *[\\:\*\?\"\<\>\|]*)
            skip_step "$copy_log" "Filename cannot be extracted on Windows: $copy_source"
            return 1
            ;;
    esac
    run "$copy_log" 5 sh -c '
        src=$1 dst=$2 limit=$3 kind=$4 staged=$5
        if [ -L "$src" ] || [ ! -f "$src" ]; then
            printf "SKIP %s: missing or not a regular file\n" "$src"
            exit 1
        fi
        size=$(stat -c %s "$src") || exit $?
        if [ "$size" -gt "$limit" ]; then
            printf "SKIP %s: %s bytes exceeds %s-byte limit\n" "$src" "$size" "$limit"
            exit 1
        fi
        head -c "$((limit + 1))" "$src" > "$staged" || exit $?
        size=$(stat -c %s "$staged") || exit $?
        if [ "$size" -gt "$limit" ]; then
            printf "SKIP %s: grew past %s-byte limit\n" "$src" "$limit"
            exit 1
        fi
        if [ "$kind" = text ]; then
            text_size=$(tr -d "\000" < "$staged" | wc -c) || exit $?
            if [ "$text_size" -ne "$size" ]; then
                printf "SKIP %s: contains NUL bytes\n" "$src"
                exit 1
            fi
        fi
        mkdir -p "${dst%/*}" && mv -f "$staged" "$dst" || exit $?
        printf "COPIED %s (%s bytes)\n" "$src" "$size"
    ' sh "$copy_source" "$OUT/$copy_relative" "$copy_limit" "$copy_kind" "$WORK/copy"
}

collect_device() {
    run 01_device/getprop.txt 5 getprop
    run 01_device/selected_props.txt 10 sh -c '
        result=0
        for prop do
            value=$(getprop "$prop") || result=$?
            printf "%s=%s\n" "$prop" "$value"
        done
        exit "$result"
    ' sh ro.product.device ro.product.model ro.build.fingerprint ro.build.version.release \
        ro.build.version.sdk ro.build.version.incremental ro.mi.os.version.name \
        ro.boot.slot_suffix ro.boot.verifiedbootstate ro.boot.flash.locked ro.boot.vbmeta.device_state
    run 01_device/rom_props.txt 4 grep -iE \
        'lineage|crdroid|evolution|aosp|hyperos|miui|mi[.]os|xiaomi|lx|rom|version' "$OUT/01_device/getprop.txt"
    run 01_device/by_name.txt 4 ls -l /dev/block/by-name/
    run 01_device/mapper.txt 4 ls -l /dev/block/mapper/
    run 01_device/cmdline.txt 3 cat /proc/cmdline
    run 01_device/bootconfig.txt 3 cat /proc/bootconfig

    for boot_query in current-kmi supported-kmis is-ab-device default-partition available-partitions slot-suffix; do
        run "01_device/boot_info_$boot_query.txt" 5 "$KSUD" boot-info "$boot_query"
    done
    skip_step 01_device/boot_info_read-config.txt \
        'Upstream SukiSU opens the boot partition to read ksu_config' "$KSUD" boot-info read-config
    copy_small 01_device/ksu_config_live_copy.log /ksu_config 01_device/ksu_config_live.txt 65536 text
    for build_prop in /system/build.prop /vendor/build.prop /product/etc/build.prop \
        /odm/etc/build.prop /system_ext/etc/build.prop; do
        copy_small 01_device/build_prop_copies.log "$build_prop" "01_device/build_props$build_prop" 1048576 text
    done
}

collect_kernel() {
    run 02_kernel/uname.txt 3 uname -a
    run 02_kernel/release.txt 3 uname -r
    kernel_release_ok=$?
    run 02_kernel/proc_version.txt 3 cat /proc/version
    run 02_kernel/ksu_debug_version.txt 4 "$KSUD" debug version
    ksu_version_ok=$?
    run 02_kernel/ksu_debug_info.txt 4 "$KSUD" debug info
    if run 02_kernel/config.txt 6 zcat /proc/config.gz; then
        run 02_kernel/config_selected.txt 4 grep -E \
            '^(# )?CONFIG_(MODVERSIONS|MODULE_SIG|KALLSYMS|KPROBES|DEBUG_FS|TYPEC|UCSI|KSU|KPM|LOCALVERSION|ANDROID_KABI|GKI)[A-Z0-9_]*(=| is not set$)' \
            "$OUT/02_kernel/config.txt"
    fi
    run 02_kernel/kallsyms_count.txt 6 wc -l /proc/kallsyms
    if run 02_kernel/kallsyms_first5.txt 3 head -n 5 /proc/kallsyms; then
        run 02_kernel/kallsyms_visibility.txt 3 awk '
            $1 ~ /^[[:xdigit:]]+$/ { sampled++; if ($1 !~ /^0+$/) visible++ }
            END {
                if (!sampled) print "No addresses sampled"
                else if (visible) print "Nonzero addresses in sampled rows"
                else print "All sampled addresses are zero"
            }
        ' "$OUT/02_kernel/kallsyms_first5.txt"
    fi
}

collect_root_cli() {
    run 03_root/manager_apk_path.txt 6 pm path "$MANAGER"
    run_filtered 03_root/manager_version.txt 10 'versionName|versionCode|firstInstall|lastUpdate' dumpsys package "$MANAGER"
    run 03_root/ksud_version.txt 4 "$KSUD" -V
    ksud_version_ok=$?
    run 03_root/ksud_help.txt 4 "$KSUD" --help
    run 03_root/ksud_modules.txt 6 "$KSUD" module list
    run 03_root/ksud_features.txt 5 "$KSUD" feature list
    run 03_root/kpm_directory.txt 4 ls -la /data/adb/kpm/
    run 03_root/kpm_dmesg.txt 4 grep -iE 'kpm|kernelpatch' "$OUT/05_logs/dmesg.txt"
    run 03_root/kpm_version.txt 4 "$KSUD" kpm version
    run 03_root/kpm_num.txt 4 "$KSUD" kpm num
    kpm_count_ok=$?
    run 03_root/kpm_list.txt 4 "$KSUD" kpm list
    kpm_list_ok=$?

    # SukiSU Nova returns a count and newline-delimited names. Reject extra
    # text, duplicates, flag-like tokens, and mismatches between the snapshots.
    if [ "$kpm_count_ok" -eq 0 ] && [ "$kpm_list_ok" -eq 0 ] &&
        run .work/kpm_names 4 awk '
            NF == 0 { next }
            FILENAME == ARGV[1] {
                if (NF != 1 || $1 !~ /^[0-9]+$/ || count_seen++) invalid=1
                expected=$1 + 0
                next
            }
            {
                if (NF != 1 || $1 !~ /^[A-Za-z0-9_][A-Za-z0-9_.-]*$/ || seen[$1]++) invalid=1
                names[++n]=$1
            }
            END {
                if (invalid || !count_seen || n + 0 != expected) exit 1
                for (i=1; i<=n; i++) print names[i]
            }
        ' "$OUT/03_root/kpm_num.txt" "$OUT/03_root/kpm_list.txt"; then
        while IFS= read -r kpm_name; do
            [ "$cutoff" = no ] || break
            run "03_root/kpm_info_$kpm_name.txt" 4 "$KSUD" kpm info "$kpm_name"
        done < "$WORK/kpm_names"
    else
        skip_step 03_root/kpm_info_skipped.txt 'KPM list or count unavailable or ambiguous' "$KSUD" kpm info
    fi
}

collect_module() {
    module_dir=$1
    module_id=${module_dir##*/}
    module_saved=03_root/modules/$module_id
    : > "$WORK/module_flags"
    run .work/module_flags 3 sh -c '
        dir=$1
        for flag in disable remove skip_mount update service.sh post-fs-data.sh action.sh; do
            if [ -e "$dir/$flag" ] || [ -L "$dir/$flag" ]; then
                printf "yes\t"
            else
                printf "no\t"
            fi
        done
        if [ -d "$dir/webroot" ]; then printf "yes\n"; else printf "no\n"; fi
    ' sh "$module_dir" || return
    IFS="$TAB" read -r disabled removed skip_mount updated service post_fs action webroot < "$WORK/module_flags" || return
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
        "$module_id" "$disabled" "$removed" "$skip_mount" "$updated" "$service" "$post_fs" "$action" "$webroot" \
        >> "$OUT/03_root/module_flags.tsv"
    enabled=yes
    if [ "$disabled" = yes ]; then enabled=no; fi

    set --
    if copy_small 03_root/module_copies.log "$module_dir/module.prop" "$module_saved/module.prop" 65536 text; then
        set -- "$OUT/$module_saved/module.prop"
    fi
    : > "$WORK/module_scripts"
    find_read .work/module_scripts 4 "$module_dir" \
        \( -name "*$LF*" -o -name "*$TAB*" -o -name "*$CR*" \) -prune -o -type f -name '*.sh' -print
    while IFS= read -r script_path; do
        [ "$cutoff" = no ] || break
        case "$script_path" in "$module_dir"/*)
            script_saved=$module_saved/${script_path#"$module_dir"/}
            if copy_small 03_root/module_copies.log "$script_path" "$script_saved" 65536 text; then
                set -- "$@" "$OUT/$script_saved"
            fi
            ;;
        esac
    done < "$WORK/module_scripts"
    charge_guess=no
    if [ "$#" -gt 0 ]; then
        if run 03_root/module_charge_scan.log 4 grep -qiE "$MODULE_GUESS_RE" "$@"; then charge_guess=yes; fi
        run 03_root/kpm_autoload_evidence.txt 4 grep -HniE 'kpm' "$@"
    fi

    module_props=$OUT/$module_saved/module.prop
    [ -f "$module_props" ] || module_props=$WORK/empty
    : > "$WORK/module_row"
    run .work/module_row 3 awk -v fallback="$module_id" \
        -v enabled="$enabled" -v webroot="$webroot" -v charge="$charge_guess" '
        {
            sub(/\r$/, "")
            eq=index($0, "=")
            if (eq) {
                value=substr($0, eq+1)
                gsub(/[\t\r]/, " ", value)
                props[substr($0, 1, eq-1)]=value
            }
        }
        END {
            id=(props["id"] != "" ? props["id"] : fallback)
            printf "%s\t%s\t%s\t%s\t%s\t%s\n", id, props["name"], props["version"], enabled, webroot, charge
        }
    ' "$module_props" || return
    IFS= read -r module_row < "$WORK/module_row" || return
    printf '%s\n' "$module_row" >> "$OUT/03_root/modules_summary.tsv"
}

collect_root_files() {
    printf 'id\tname\tversion\tenabled\thas_webroot\tcharge_related_guess\n' > "$OUT/03_root/modules_summary.tsv"
    printf 'directory\tdisable\tremove\tskip_mount\tupdate\tservice.sh\tpost-fs-data.sh\taction.sh\twebroot\n' \
        > "$OUT/03_root/module_flags.tsv"
    find_read 03_root/module_directories.txt 5 /data/adb/modules -mindepth 1 -maxdepth 1 \
        \( -name "*$LF*" -o -name "*$TAB*" -o -name "*$CR*" \) -prune -o -type d -print
    module_listing_ok=$?
    while IFS= read -r root_module; do
        [ "$cutoff" = no ] || break
        case "$root_module" in /data/adb/modules/*) collect_module "$root_module" ;; esac
    done < "$OUT/03_root/module_directories.txt"

    run 03_root/adb_directory.txt 4 ls -la /data/adb/
    find_read 03_root/adb_subdirs.txt 5 /data/adb -mindepth 1 -maxdepth 1 \
        \( -name "*$LF*" -o -name "*$TAB*" -o -name "*$CR*" \) -prune -o -type d -print
    while IFS= read -r adb_dir; do
        [ "$cutoff" = no ] || break
        case "$adb_dir" in /data/adb/*)
            printf '\n[%s]\n' "$adb_dir" >> "$OUT/03_root/adb_subdir_listings.txt"
            run 03_root/adb_subdir_listings.txt 4 ls -la "$adb_dir/"
            ;;
        esac
    done < "$OUT/03_root/adb_subdirs.txt"

    run .work/state_dirs 4 grep -iE '^/data/adb/[^/]*(charg|batt|thermal|power)[^/]*$' "$OUT/03_root/adb_subdirs.txt"
    while IFS= read -r state_dir; do
        [ "$cutoff" = no ] || break
        : > "$WORK/state_files"
        find_read .work/state_files 5 "$state_dir" \
            \( -name "*$LF*" -o -name "*$TAB*" -o -name "*$CR*" \) -prune -o -type f -print
        while IFS= read -r state_file; do
            [ "$cutoff" = no ] || break
            case "$state_file" in "$state_dir"/*)
                copy_small 03_root/state_copies.log "$state_file" "03_root/state/${state_file#/data/adb/}" 65536 text
                ;;
            esac
        done < "$WORK/state_files"
    done < "$WORK/state_dirs"
}

# Keep a TSV row per attribute. Escape multiline values and TSV separators.
# Errors stay in the diagnostic log, and missing or write-only nodes add no row.
TSV_AWK='
    BEGIN { printf "%s\t%s\t", path, mode }
    {
        if (NR > 1) printf "\\n"
        gsub(/\\/, "\\\\\\\\")
        gsub(/\t/, "\\t")
        gsub(/\r/, "\\r")
        printf "%s", $0
    }
    END { printf "\n" }
'

read_attribute() {
    attr_source=$1 attr_alias=$2 attr_table=$3 attr_cap=$4
    run 04_charging/sysfs_reads.log 5 sh -c '
        src=$1 alias_path=$2 table=$3 cap=$4 scratch=$5 formatter=$6
        if [ -L "$src" ] || [ ! -f "$src" ] || [ ! -r "$src" ]; then
            printf "SKIP %s: missing, symlink or unreadable\n" "$alias_path"
            exit 1
        fi
        mode=$(stat -c %A "$src") || exit $?
        case "$mode" in
            *r*) ;;
            *) printf "SKIP %s: mode %s is write-only\n" "$alias_path" "$mode"; exit 1 ;;
        esac
        timeout --foreground -k 1 2 cat "$src" > "$scratch" || exit $?
        size=$(stat -c %s "$scratch") || exit $?
        if [ "$size" -gt "$cap" ]; then
            printf "TRUNCATED %s: %s bytes to %s\n" "$alias_path" "$size" "$cap"
        fi
        head -c "$cap" "$scratch" | awk -v path="$alias_path" -v mode="$mode" "$formatter" >> "$table"
    ' sh "$attr_source" "$attr_alias" "$OUT/$attr_table" "$attr_cap" "$WORK/sysfs_value" "$TSV_AWK"
}

# Resolve a class entry explicitly. Traversals always start at a sysfs
# directory and never follow links found during the walk.
resolve_sysfs() {
    sysfs_target=
    : > "$WORK/resolved"
    run .work/resolved 3 readlink -f "$1" || return 1
    IFS= read -r sysfs_target < "$WORK/resolved" || return 1
    case "$sysfs_target" in
        /sys/devices/*|/sys/class/*) return 0 ;;
    esac
    skip_step 04_charging/sysfs_reads.log "Class entry $1 resolves outside sysfs device/class trees"
    return 1
}

walk_sysfs() {
    walk_source=$1 walk_alias=$2 walk_depth=$3 walk_table=$4 walk_cap=$5
    : > "$WORK/attributes"
    find_read .work/attributes 5 "$walk_source" -mindepth 1 -maxdepth "$walk_depth" \
        \( -name subsystem -o -name device -o -name power \) -prune -o -type f -print
    while IFS= read -r walk_attr; do
        [ "$cutoff" = no ] || break
        case "$walk_attr" in "$walk_source"/*)
            read_attribute "$walk_attr" "$walk_alias/${walk_attr#"$walk_source"/}" "$walk_table" "$walk_cap"
            ;;
        esac
    done < "$WORK/attributes"
}

collect_class() {
    class_dir=$1 class_depth=$2 class_table=$3 class_cap=$4 class_scope=$5
    class_target=$class_dir
    if [ -L "$class_dir" ]; then
        resolve_sysfs "$class_dir" || return
        class_target=$sysfs_target
    fi
    if [ ! -d "$class_target" ]; then
        skip_step 04_charging/sysfs_reads.log "Missing class directory: $class_dir"
        return
    fi
    if [ "$class_scope" = private ]; then
        walk_sysfs "$class_target" "$class_dir" 1 "$class_table" "$class_cap"
    fi
    : > "$WORK/class_entries"
    find_read .work/class_entries 5 "$class_target" -mindepth 1 -maxdepth 1 \
        \( -type d -o -type l \) -print
    while IFS= read -r class_entry; do
        [ "$cutoff" = no ] || break
        case "$class_entry" in "$class_target"/*)
            case "${class_entry##*/}" in subsystem|device|power) continue ;; esac
            resolve_sysfs "$class_entry" || continue
            if [ -d "$sysfs_target" ]; then
                class_alias=$class_dir/${class_entry#"$class_target"/}
                walk_sysfs "$sysfs_target" "$class_alias" "$class_depth" "$class_table" "$class_cap"
            fi
            ;;
        esac
    done < "$WORK/class_entries"
}

collect_thermal() {
    thermal_table=04_charging/thermal.tsv
    printf 'path\tmode\tvalue\n' > "$OUT/$thermal_table"
    find_read 04_charging/thermal_entries.txt 4 /sys/class/thermal -mindepth 1 -maxdepth 1 \
        \( -name 'thermal_zone*' -o -name 'cooling_device*' \) -print
    while IFS= read -r thermal_entry; do
        [ "$cutoff" = no ] || break
        case "$thermal_entry" in
            /sys/class/thermal/thermal_zone*) set -- type temp ;;
            /sys/class/thermal/cooling_device*) set -- type cur_state max_state ;;
            *) continue ;;
        esac
        resolve_sysfs "$thermal_entry" || continue
        for thermal_attribute do
            read_attribute "$sysfs_target/$thermal_attribute" "$thermal_entry/$thermal_attribute" "$thermal_table" 4096
        done
    done < "$OUT/04_charging/thermal_entries.txt"
}

collect_kernel_modules() {
    run 04_charging/proc_modules.txt 4 cat /proc/modules
    run 04_charging/proc_modules_charging.txt 4 grep -iE "^[^[:space:]]*($MODULE_RE)" "$OUT/04_charging/proc_modules.txt"
    for ko_root in /vendor_dlkm/lib/modules /vendor/lib/modules /lib/modules /system_dlkm/lib/modules; do
        [ "$cutoff" = no ] || break
        ko_label=${ko_root#/}
        ko_label=${ko_label%%/*}
        run "04_charging/${ko_label}_modules_ls.txt" 4 ls -la "$ko_root/"
        ko_files=04_charging/${ko_label}_modules_paths.txt
        find_read "$ko_files" 6 "$ko_root/." \
            \( -name "*$LF*" -o -name "*$TAB*" -o -name "*$CR*" \) -prune -o -type f -print

        ko_selected=04_charging/${ko_label}_modules_selected.txt
        run "$ko_selected" 4 awk -F / -v keywords="$MODULE_RE" '
            $NF ~ /^modules[.](load.*|dep|blocklist)$/ { print; next }
            $NF ~ /[.]ko$/ && tolower($NF) ~ keywords { print }
        ' "$OUT/$ko_files"
        while IFS= read -r ko_path; do
            [ "$cutoff" = no ] || break
            case "$ko_path" in "$ko_root"/./*) ;; *) continue ;; esac
            case "${ko_path##*/}" in
                *.ko)
                    [ ! -L "$ko_path" ] && [ -f "$ko_path" ] || continue
                    run_filtered 04_charging/modinfo.txt 5 \
                        '^(filename|vermagic|srcversion|depends|description|author|license|scmversion):' modinfo "$ko_path"
                    ;;
                modules.load*|modules.dep|modules.blocklist)
                    copy_small 04_charging/module_order_copies.log "$ko_path" \
                        "04_charging/module_order/$ko_label/${ko_path#"$ko_root"/./}" 1048576 bytes
                    ;;
            esac
        done < "$OUT/$ko_selected"
    done
}

collect_device_tree() {
    dt_root=/sys/firmware/devicetree/base
    if [ ! -d "$dt_root" ]; then dt_root=/proc/device-tree; fi
    dt_table=04_charging/device_tree.tsv
    printf 'path\tcompatible\n' > "$OUT/$dt_table"
    find_read 04_charging/compatible_paths.txt 10 "$dt_root/." -maxdepth 8 -type f -name compatible -print
    while IFS= read -r dt_file; do
        [ "$cutoff" = no ] || break
        case "$dt_file" in "$dt_root"/./*)
            run 04_charging/device_tree_reads.log 2 sh -c '
                [ ! -L "$1" ] && [ -f "$1" ] || exit 1
                compatible=$(tr "\000" , < "$1") || exit $?
                printf "%s\t%s\n" "$2" "$compatible" >> "$3"
            ' sh "$dt_file" "$dt_root/${dt_file#"$dt_root"/./}" "$OUT/$dt_table"
            ;;
        esac
    done < "$OUT/04_charging/compatible_paths.txt"
    run 04_charging/device_tree_charging.tsv 4 awk -v keywords="$DT_RE" \
        'NR == 1 || tolower($0) ~ keywords' "$OUT/$dt_table"
}

collect_vendor_configs() {
    for vendor_etc in /vendor/etc /odm/etc /vendor/odm/etc; do
        [ "$cutoff" = no ] || break
        case "$vendor_etc" in
            /vendor/etc) vendor_label=vendor ;;
            /odm/etc) vendor_label=odm ;;
            /vendor/odm/etc) vendor_label=vendor_odm ;;
        esac
        vendor_paths=04_charging/${vendor_label}_etc_paths.txt
        find_read "$vendor_paths" 8 "$vendor_etc/." \
            \( -name "*$LF*" -o -name "*$TAB*" -o -name "*$CR*" \) -prune -o -type f \
            \( -iname '*thermal*' -o -iname '*charg*' -o -iname '*batt*' -o -iname '*power*' \) -print
        while IFS= read -r vendor_file; do
            [ "$cutoff" = no ] || break
            case "$vendor_file" in "$vendor_etc"/./*)
                copy_small 04_charging/vendor_etc_copies.log "$vendor_file" \
                    "04_charging/vendor_etc/$vendor_label/${vendor_file#"$vendor_etc"/./}" 1048576 bytes
                ;;
            esac
        done < "$OUT/$vendor_paths"
    done
}

write_summary() {
    {
        if [ "$cutoff" = yes ]; then
            printf '%s\n' 'Collection reached its time budget. Some evidence is partial.'
        fi
        printf '%s\n' 'Charging snapshot: current PC USB connection'
    } > "$OUT/SUMMARY.txt"
    run SUMMARY.txt 5 awk -F "$TAB" -v release_ok="$kernel_release_ok" -v ksu_ok="$ksu_version_ok" \
        -v ksud_ok="$ksud_version_ok" -v kpm_ok="$kpm_count_ok" -v modules_ok="$module_listing_ok" '
        function show(value) { return value != "" ? value : "unavailable" }
        FILENAME == ARGV[1] {
            eq=index($0, "=")
            if (eq) prop[substr($0, 1, eq-1)]=substr($0, eq+1)
        }
        FILENAME == ARGV[2] && FNR == 1 && release_ok == 0 { release=$0 }
        FILENAME == ARGV[3] && FNR == 1 && ksu_ok == 0 { ksu=$0 }
        FILENAME == ARGV[4] && kpm_ok == 0 && $0 ~ /^[[:space:]]*[0-9]+[[:space:]]*$/ {
            kpm=$0
            gsub(/[[:space:]]/, "", kpm)
        }
        FILENAME == ARGV[5] && FNR > 1 && NF == 6 { modules++; if ($6 == "yes") charge++ }
        FILENAME == ARGV[6] && FNR == 1 && ksud_ok == 0 { ksud=$0 }
        END {
            print "Device: " show(prop["ro.product.device"])
            print "Model: " show(prop["ro.product.model"])
            print "Android release: " show(prop["ro.build.version.release"])
            print "Android SDK: " show(prop["ro.build.version.sdk"])
            print "Incremental: " show(prop["ro.build.version.incremental"])
            print "Fingerprint: " show(prop["ro.build.fingerprint"])
            print "Slot (boot property): " show(prop["ro.boot.slot_suffix"])
            print "Kernel release: " show(release)
            print "KSU version: " show(ksu)
            print "ksud version: " show(ksud)
            print "KPM count: " show(kpm)
            print "Module count (recorded): " (modules_ok == 0 ? modules + 0 : "unavailable")
            print "Charge-related modules (heuristic): " (modules_ok == 0 ? charge + 0 : "unavailable")
        }
    ' "$OUT/01_device/selected_props.txt" "$OUT/02_kernel/release.txt" \
        "$OUT/02_kernel/ksu_debug_version.txt" "$OUT/03_root/kpm_num.txt" \
        "$OUT/03_root/modules_summary.tsv" "$OUT/03_root/ksud_version.txt"
    printf '\nSection files (bytes and relative path)\n' >> "$OUT/SUMMARY.txt"
    (
        cd "$OUT" || exit 1
        find_read SUMMARY.txt 12 01_device 02_kernel 03_root 04_charging 05_logs -type f -exec stat -c '%s %n' '{}' +
    )
}

if [ -L /data/local/tmp/ouc ] || [ -L "$BASE" ]; then
    printf '%s\n' 'Refusing a linked OUC output parent' >&2
    exit 1
fi
start=$(date -u '+%s %Y%m%dT%H%M%SZ') || exit 1
started=${start%% *}
OUT=$BASE/${start#* }
WORK=$OUT/.work
ARCHIVE=$OUT.tar
deadline=$((started + 235))
cutoff=no

# The parent and final archive must be accessible to the ADB pull user.
umask 022
timeout -k 1 3 mkdir -p "$BASE" || exit 1
umask 077
timeout -k 1 3 mkdir "$OUT" || exit 1
timeout -k 1 3 mkdir "$OUT/01_device" "$OUT/02_kernel" "$OUT/03_root" \
    "$OUT/04_charging" "$OUT/05_logs" "$WORK" || exit 1
: > "$WORK/empty"
: > "$OUT/commands.log"
busybox_find=no
if run .work/find_probe 3 "$BUSYBOX" find -P "$WORK" -maxdepth 0 -type d -print; then busybox_find=yes; fi

# Capture live charging and logs early before walking the larger trees.
run 04_charging/dumpsys_battery.txt 8 dumpsys battery
run 05_logs/dmesg.txt 6 dmesg
run 05_logs/dmesg_charging.txt 4 grep -iE "$LOG_RE" "$OUT/05_logs/dmesg.txt"
run_filtered 05_logs/logcat_charging.txt 15 "$LOG_RE" logcat -b all -d
run 04_charging/dumpsys_thermalservice.txt 8 dumpsys thermalservice
run_filtered 04_charging/thermal_processes.txt 5 'thermal|charge|batt|power' ps -A -o PID,USER,NAME,ARGS

collect_device
collect_kernel
collect_root_cli

run 04_charging/sys_class.txt 4 ls -la /sys/class/
for core_class in power_supply typec usb_power_delivery; do
    case "$core_class" in power_supply) depth=1 ;; typec) depth=3 ;; usb_power_delivery) depth=4 ;; esac
    core_table=04_charging/$core_class.tsv
    printf 'path\tmode\tvalue\n' > "$OUT/$core_table"
    collect_class "/sys/class/$core_class" "$depth" "$core_table" 1048576 core
done

collect_thermal
collect_root_files
collect_kernel_modules
collect_vendor_configs
collect_device_tree

private_table=04_charging/private_classes.tsv
printf 'path\tmode\tvalue\n' > "$OUT/$private_table"
find_read 04_charging/sys_class_paths.txt 4 /sys/class -mindepth 1 -maxdepth 1 \( -type d -o -type l \) -print
run 04_charging/private_class_paths.txt 4 grep -iE "^/sys/class/[^/]*($CLASS_RE)[^/]*$" \
    "$OUT/04_charging/sys_class_paths.txt"
while IFS= read -r private_class; do
    [ "$cutoff" = no ] || break
    case "$private_class" in /sys/class/*) collect_class "$private_class" 1 "$private_table" 4096 private ;; esac
done < "$OUT/04_charging/private_class_paths.txt"

# Reserve time for the file inventory and archive even after a partial scan.
deadline=$((started + 255))
write_summary
timeout -k 1 3 rm -f "$WORK"/*
timeout -k 1 3 rmdir "$WORK"

# Publish a single archive beside the run. Noclobber protects earlier runs.
(
    umask 022
    set -C
    timeout -k 1 25 tar -cf - -C "$OUT" 01_device 02_kernel 03_root 04_charging 05_logs SUMMARY.txt commands.log > "$ARCHIVE"
) || {
    printf 'Could not create archive %s\n' "$ARCHIVE" >&2
    exit 1
}
printf 'OUC_ARCHIVE=%s\n' "$ARCHIVE"
