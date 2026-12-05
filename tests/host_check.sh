#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Host-side checks for the OUC module scripts. Fake sysfs/procfs trees only;
# nothing here talks to a phone.
#   bash tests/host_check.sh static   # syntax + forbidden-pattern scan
#   bash tests/host_check.sh          # shell helper checks
set -eu
cd -- "$(dirname -- "$0")/.."

if [[ ${1:-} = static ]]; then
    mapfile -t module_scripts < <(find module -type f -name '*.sh' | sort)
    scripts=("${module_scripts[@]}" scripts/build.sh tests/host_check.sh)
    for file in "${scripts[@]}"; do
        bash -n "$file"
        printf 'bash -n OK  %s\n' "$file"
    done
    if command -v dash >/dev/null; then
        for file in "${module_scripts[@]}"; do dash -n "$file"; done
        printf 'dash -n OK  all module shell files\n'
    fi

    # Read-only telemetry can name these nodes. Shell redirections and voters
    # using them are forbidden, including paths built with a directory variable.
    hazards='board_sensor_temp|board_temp|temp_state|connector_temp[[:alnum:]_]*|wired_thermal_remove|wired_chg_curr|wired_ctrl_limit|debug_ctrl|input_suspend|shipmode[[:alnum:]_]*|fake_[[:alnum:]_]+|pd_verifed|mos_ctrl|lpd_[[:alnum:]_]+|ovpgate|fsw|input_current_limit|constant_charge_current|charge_control_limit|power_limit'
    clients='[[:alnum:]_]*(MTBF|mtbf|shell)[[:alnum:]_]*[[:space:]]+(buck|quick|all|main_buck|aux_buck|quick_main|quick_aux|div[124])([[:space:]]|$)'
    # The module scripts never write sysfs/procfs, set props or touch partitions.
    # One reviewed exception, tagged "ouc-allow: cgroup-detach": ouc_detach
    # moves a daemon out of the app cgroup and resets its OOM score (process
    # management, not charging). Exactly two tagged lines, in ouc-common.sh.
    shell_pattern='setprop|resetprop|> */sys|> */proc|>> */sys|tee +/sys|thermal.*>|dd |fastboot|insmod|rmmod|/dev/block|> *"?\$\{?OUC_(SYS|PROC|ACCT)'
    sinks="(>|tee[[:space:]])[[:space:]]*[^[:space:];|<>]*($hazards|thermal_zone[0-9]+/temp|power_supply/[^/]+/temp)([^[:alnum:]_]|$)"
    tag='ouc-allow: cgroup-detach'
    if [ "$(cat "${module_scripts[@]}" | grep -c "$tag")" != 2 ] ||
        [ "$(grep -c "$tag" module/bin/ouc-common.sh)" != 2 ]; then
        printf 'FAIL the cgroup-detach exception must be exactly 2 lines in ouc-common.sh\n' >&2
        exit 1
    fi
    if grep -nE "$shell_pattern|$sinks|$clients" "${module_scripts[@]}" | grep -v "$tag"; then
        printf 'FAIL forbidden shell pattern\n' >&2
        exit 1
    fi
    # The Rust reader takes a directory and a field name separately. Whole
    # hazard paths belong only in the write-allowlist rejection fixtures.
    rust_paths="/sys/[^\"[:space:]]*/($hazards|thermal_zone[0-9]+/temp|power_supply/[^/]+/temp)([^[:alnum:]_]|$)"
    if grep -RnE --include='*.rs' --exclude='allowlist_tests.rs' "$rust_paths|\"$clients" oucd/src; then
        printf 'FAIL forbidden Rust path or voter name\n' >&2
        exit 1
    fi
    printf 'forbidden-pattern scan: 0 matches\n'
    exit 0
fi

# Since v0.3 the charging policy is Rust (oucd unit tests). These cover what
# the remaining shell does: helpers, process checks and the action summary.
test_dir=$(mktemp -d "${TMPDIR:-/tmp}/ouc-host.XXXXXX")
trap 'rm -rf -- "$test_dir"' EXIT
OUC_MODULE=module
. module/bin/ouc-common.sh
OUC_DIR=$test_dir/data
OUC_PROC=$test_dir/proc
mkdir -p "$OUC_DIR" "$OUC_PROC/4242"

pass=0
check() { # check <name> <command...>
    if "${@:2}"; then pass=$((pass + 1)); else printf 'FAIL %s\n' "$1" >&2; exit 1; fi
}
not() { ! "$@"; }

check 'uint accepts 0 and 9 digits' ouc_uint 0
check 'uint rejects leading zero' not ouc_uint 012
check 'uint rejects 10 digits' not ouc_uint 1234567890
printf '1234.56 99.00\n' > "$test_dir/uptime"
check 'uptime truncates' ouc_uptime "$test_dir/uptime"
check 'uptime value' test "$now" = 1234
printf '4242 (sh (x) y) S 1 4242 4242 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 777 0 0\n' > "$OUC_PROC/4242/stat"
check 'proc start with parens in name' ouc_proc_start 4242
check 'proc start value' test "$proc_start" = 777
printf '4242 (sh) Z 1 4242 4242 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 777 0 0\n' > "$OUC_PROC/4242/stat"
check 'zombie is not running' not ouc_proc_start 4242
if command -v flock >/dev/null 2>&1; then
    check 'no supervisor when the lock is free' not ouc_supervisor_running
    exec 4>>"$OUC_DIR/oucd-supervisor.lock"
    flock -n -x 4
    check 'supervisor running while the lock is held' ouc_supervisor_running
    exec 4>&-
fi

summary_dir=$test_dir/module
mkdir -p "$summary_dir/bin"
cp module/action.sh "$summary_dir/"
cp module/bin/ouc-common.sh "$summary_dir/bin/"
cat > "$summary_dir/bin/oucd" <<'JSON'
#!/bin/sh
echo '{"charger":{"label":"PD","power_mw":18500},"control":{"limiter":"max"},"kpm":{"enabled":true,"loaded":true,"lease":true,"values":{"pd_in":2000},"reason":"PD 固定档"},"bypass":{"reason":"旁路供电未启用"},"state":"full","ts":1}'
JSON
chmod +x "$summary_dir/bin/oucd"
out=$(sh "$summary_dir/action.sh")
check 'action summary: state' grep -qF '智能温控 场景电流上限 · 输入功率 18500 mW' <<<"$out"
check 'action summary: boost' grep -qFx '快充提升 正在提升 · PD 固定档' <<<"$out"

# v0.4: keys come sorted, so kpm.qc3b sits before kpm.reason.
cat > "$summary_dir/bin/oucd" <<'JSON'
#!/bin/sh
echo '{"charger":{"label":"QC3 B 类","power_mw":19800},"control":{"limiter":"none"},"kpm":{"enabled":true,"hooked":true,"lease":false,"loaded":true,"qc3b":{"active":true,"delta_mv":600,"ibus_ma":2280,"lease":true,"reason":"已到上限，保持","vbus_mv":9080},"reason":"QC3 B 类走电荷泵，由 QC3 B 类升压处理","sig_ok":true,"values":null},"state":"full","ts":1}'
JSON
out=$(sh "$summary_dir/action.sh")
check 'action summary: boost skips qc3b' grep -qFx '快充提升 未提升 · QC3 B 类走电荷泵，由 QC3 B 类升压处理' <<<"$out"
check 'action summary: qc3b line' grep -qFx 'QC3 B 升压 已抬高 600 mV · 已到上限，保持' <<<"$out"

printf '\n%d shell checks passed\n' "$pass"
