#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Host-side checks for the OUC module scripts. Fake sysfs/procfs trees only;
# nothing here talks to a phone.
#   bash tests/host_check.sh static   # syntax + forbidden-pattern scan
#   bash tests/host_check.sh          # policy scenarios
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

root=$(pwd -P)
test_dir=$(mktemp -d "${TMPDIR:-/tmp}/ouc-host.XXXXXX")
trap 'rm -rf -- "$test_dir"' EXIT

OUC_MODULE=module
. module/bin/ouc-common.sh
. module/bin/ouc-lifecycle.sh
OUC_DIR=$test_dir/data
OUC_SYS=$test_dir/sys
OUC_PROC=$test_dir/proc
# Windows cannot create a directory with a colon. Only the fixture path changes.
OUC_MCA_DEVICES=$OUC_SYS/devices/platform/soc/soc_
mkdir -p "$OUC_DIR"

# No KPM on the host: status must report "not loaded".
ouc_kpm() { return 1; }

write() {
    mkdir -p "$(dirname "$1")"
    printf '%s\n' "$2" > "$1"
}

usb=$OUC_SYS/class/power_supply/usb
batt=$OUC_SYS/class/power_supply/battery
qcom=$OUC_SYS/class/qcom-battery
auth=${OUC_MCA_DEVICES}mca_strategy_pd_auth
iface=${OUC_MCA_DEVICES}mca_charge_interface
thermal=${OUC_MCA_DEVICES}mca_charger_thermal
zone=$OUC_SYS/class/thermal/thermal_zone71
zone2=$OUC_SYS/class/thermal/thermal_zone72

write "$usb/online" 1
write "$usb/voltage_now" 9000000
write "$usb/current_now" 1900000
write "$batt/voltage_now" 4000000
write "$batt/current_now" -2700000
write "$batt/temp" 300
write "$batt/capacity" 50
write "$batt/health" Good
write "$qcom/real_type" PD
write "$qcom/pd_verifed" 0
write "$auth/verify_process" 0
write "$auth/verified" 0
write "$auth/adapter_svid" 0000
# As on the device: suspend_status is the OR of the suspend votes and
# input_suspend lists them, empty (0 bytes) when no client has voted.
write "$iface/suspend_status" 0
: > "$iface/input_suspend"
write "$batt/status" Charging
write "$iface/iin_limit" '  buck eff_client:wire_chg_type 1600  '
write "$iface/ichg_limit" $'buck "eff_client" wire\\chg_type 3000\nraw second line\t'
write "$thermal/wired_ctrl_limit" 0
write "$zone/type" conn_therm
write "$zone/temp" 35000
write "$zone2/type" conn_therm2
write "$zone2/temp" 34000

t=1000
at() { t=$1; write "$OUC_PROC/uptime" "$t.25 99.00"; }
at 1000

ouc_defaults
mode=auto
ouc_find_conn_temp "$OUC_SYS"
[ "$conn_path" = "$zone/temp" ] && [ "$conn2_path" = "$zone2/temp" ]
ouc_reset_attach
lease_active=0
lease_until=0

pass=0
check() {
    local name="$1" want="$2" expected="$3"
    ouc_collect
    ouc_decide
    if [ "$desired_mask" != "$want" ] || [[ $reason != *"$expected"* ]]; then
        printf 'FAIL %s: mask=%s tier=%s reason=%s\n' "$name" "$desired_mask" "${tier:-}" "$reason" >&2
        exit 1
    fi
    pass=$((pass + 1))
    printf 'OK %-28s mask=%s tier=%-2s %s\n' "$name" "$desired_mask" "${tier:-}" "$reason"
}
values() {
    local got="$l_pd_in/$l_pd_chg $l_qc2_in/$l_qc2_chg $l_qc3_in"
    if [ "$got" != "$1" ]; then
        printf 'FAIL values: got %s want %s\n' "$got" "$1" >&2
        exit 1
    fi
}

# --- plain PD: must be stable 30 s, then full tier
check 'PD 刚出现' 0 '等待充电器类型稳定'
at 1029; check 'PD 29 s' 0 '等待充电器类型稳定（1 秒）'
at 1030; check 'PD 30 s 满档' 1 '满档'; values '2000/3600 1600/3600 2000'

# --- battery temperature tiers with hysteresis
write "$batt/temp" 380; at 1032; check '电池 38.0 立即降中档' 1 '中档'; values '1800/3300 1400/3300 1800'
write "$batt/temp" 370; at 1034; check '电池 37.0 仍中档(回差)' 1 '中档'
write "$batt/temp" 360; at 1036; check '电池 36.0 等升档' 1 '秒后升档'
at 1065; check '29 s 后仍中档' 1 '中档'
at 1066; check '30 s 后升满档' 1 '满档'
write "$batt/temp" 420; at 1068; check '电池 42.0 回原厂' 0 '电池 42.0 ℃'; values '1600/3000 1200/2600 1600'
write "$batt/temp" 410; at 1070; check '电池 41.0 仍原厂(回差)' 0 '原厂策略'
write "$batt/temp" 400; at 1072; check '电池 40.0 等升中档' 0 '原厂策略'
at 1102; check '30 s 后升中档' 1 '中档'
write "$batt/temp" 149; at 1104; check '电池 14.9 偏低' 0 '偏低'
write "$batt/temp" 160; at 1106; check '电池 16.0 仍偏低(回差)' 0 '偏低'
write "$batt/temp" 300; at 1108; check '电池 30.0 等升档' 0 '原厂策略'
at 1138; check '30 s 后满档' 1 '满档'

# --- connector: the hotter of conn_therm / conn_therm2 counts
write "$zone2/temp" 42000; at 1140; check '接口2 42.0 中档' 1 '接口 42.0 ℃'
write "$zone2/temp" 50000; at 1142; check '接口2 50.0 原厂' 0 '接口 50.0 ℃'
write "$zone2/temp" ''; at 1144; check '接口2 不可读' 0 '接口温度不可读'
write "$zone2/temp" 34000; write "$zone/temp" 35000
at 1146; check '接口恢复开始计时' 0 '秒后升档'
at 1176; check '接口恢复 30 s 后' 1 '满档'

# --- other gates
write "$batt/capacity" 80; at 1177; check 'SOC 80' 0 'SOC 80%'
write "$batt/capacity" 50
write "$auth/verified" ''; at 1178; check '认证读数缺失' 0 '认证状态不可读'
write "$auth/verified" 0
pd=0; at 1180; check 'PD 开关关闭' 0 '该协议的优化已关闭'; pd=1
cap_in_ma=1500; at 1182; check '用户上限 1500' 1 '满档'; values '1500/3600 1500/3600 1500'
cap_in_ma=
tier_max=1; at 1183; check '手动选中档' 1 '中档（手动选档）'; values '1800/3300 1400/3300 1800'; tier_max=2

# --- Xiaomi charger: any signal latches "no boost" until unplug
write "$auth/adapter_svid" 2717; at 1184; check 'SVID 2717' 0 '检测到小米充电器'
write "$auth/adapter_svid" 0000; at 1186; check 'SVID 消失仍锁存' 0 '检测到小米充电器'
write "$usb/online" 0; at 1188; check '拔出' 0 '未连接'
[ "$xm_seen" = 0 ] && [ -z "$tier" ] && [ "$cooldown" = 0 ]
write "$usb/online" 1; at 1190; check '重新插入 PD' 0 '等待充电器类型稳定'
write "$auth/verify_process" 1; at 1192; check '认证进行中' 0 '检测到小米充电器'
write "$auth/verify_process" 0; at 1240; check '认证结束仍锁存' 0 '检测到小米充电器'
write "$qcom/real_type" PD_PPS; at 1242; check 'PD_PPS' 0 'PPS / 小米快充'
write "$usb/online" 0; at 1244; check '拔出 2' 0 '未连接'

# --- QC3 class A and QC2
write "$qcom/real_type" HVDCP_3; write "$usb/online" 1
at 1246; check 'QC3 刚出现' 0 '等待充电器类型稳定'
at 1266; check 'QC3 20 s 满档' 4 '满档'; values '2000/3600 1600/3600 2000'
qc3=0; at 1268; check 'QC3 开关关闭' 0 '该协议的优化已关闭'; qc3=1
write "$qcom/real_type" HVDCP_3_B; at 1270; check 'QC3 B 类' 0 '类型 HVDCP_3_B：原厂策略'
write "$qcom/real_type" HVDCP; at 1272; check 'QC2 刚出现' 0 '等待'
at 1292; check 'QC2 满档' 2 '满档'

# --- VBUS collapse: 4 low samples within 60 s while leased
write "$usb/voltage_now" 7500000
lease_active=1
for sec in 1294 1296 1298; do
    at $sec; lease_until=$((sec + 8)); check "塌陷 t=$sec" 2 '满档'
done
at 1300; lease_until=1308; check '塌陷第 4 次' 0 '不再提升'
write "$usb/voltage_now" 9000000; at 1302; check '冷却保持' 0 '不再提升'
lease_active=0
write "$usb/online" 0; at 1304; check '拔出清冷却' 0 '未连接'

# --- input suspend gate (v0.1.2 bug: the empty vote list read as "unknown")
write "$qcom/real_type" PD; write "$usb/online" 1
at 1306; check 'PD 再插入' 0 '等待充电器类型稳定'
at 1336; check '空投票列表+充电中 满档' 1 '满档'
write "$iface/suspend_status" 1; at 1338; check 'suspend_status=1' 0 '驱动报告输入已暂停'
write "$iface/suspend_status" 0
write "$iface/input_suspend" 'buck eff_client:thermal 1'; at 1340; check '投票明细为暂停' 0 '驱动报告输入已暂停'
write "$iface/input_suspend" $'buck eff_client:a 0\nbuck eff_client:b 0'; at 1342; check '多条 0 票' 1 '满档'
write "$iface/input_suspend" $'buck eff_client:a 0\ngarbled'; at 1344; check '明细无法识别' 0 '暂停状态不可确认'
: > "$iface/input_suspend"
rm -f "$iface/suspend_status"; at 1346; check 'suspend_status 缺失' 0 '暂停状态不可确认'
write "$iface/suspend_status" 2; at 1348; check 'suspend_status 异常值' 0 '暂停状态不可确认'
write "$iface/suspend_status" 0
write "$batt/status" 'Not charging'; at 1350; check '未在充电' 0 '尚未确认持续充电'
write "$batt/status" Charging; write "$usb/current_now" 0; at 1352; check 'IBUS 为 0' 0 '尚未确认持续充电'
write "$usb/current_now" -1900000; at 1354; check 'IBUS 为负' 0 '尚未确认持续充电'
write "$usb/current_now" 1900000
write "$iface/iin_limit" 'buck eff_client:x 0'; at 1356; check 'Buck 限流为 0' 0 '输入限流回读未确认'
write "$iface/iin_limit" 'cp eff_client:x 1600'; at 1358; check '非 Buck 限流' 0 '输入限流回读未确认'
write "$iface/iin_limit" $'buck eff_client:x 1600\nbuck eff_client:y 900'; at 1360; check '限流多行' 0 '输入限流回读未确认'
write "$iface/iin_limit" 'buck eff_client:volt_limit 500'; at 1362; check '真机格式 限流 500' 1 '满档'
write "$iface/iin_limit" '  buck eff_client:wire_chg_type 1600  '
write "$usb/online" 0; at 1364; check '拔出 3' 0 '未连接'

# --- lock helper: the lock must outlive the flock child and block others
if command -v flock >/dev/null 2>&1; then
    exec 8>"$OUC_DIR/t.lock"
    ouc_flock 8 -n -x
    if ( exec 9>"$OUC_DIR/t.lock"; ouc_flock 9 -n -x ); then
        printf 'FAIL lock not held\n' >&2; exit 1
    fi
    exec 8>&-
    ( exec 9>"$OUC_DIR/t.lock"; ouc_flock 9 -n -x )
    if ouc_flock 1 -n -x; then
        printf 'FAIL fd 1 accepted\n' >&2; exit 1
    fi
    printf 'OK 文件锁：子进程退出后仍持有，第二个进程被拒绝\n'
fi

# --- config: round trip, qc3 key, old config without qc3
cap_in_ma=1550; persist=1; qc3=0; tier_max=1
ouc_save_config
ouc_defaults
ouc_load_config
[ "$mode:$persist:$pd:$qc2:$qc3:$tier_max:$cap_in_ma" = auto:1:1:1:0:1:1550 ]
write "$OUC_DIR/config" $'mode=auto\npersist=0\npd=1\nqc2=1\ncap_in_ma=none'
ouc_load_config
[ "$qc3:$tier_max" = 1:2 ]
write "$OUC_DIR/config" $'mode=auto\nmode=off'
if ouc_load_config; then exit 1; fi
ouc_cap_ok 500 && ouc_cap_ok 2000 && ! ouc_cap_ok 499 && ! ouc_cap_ok 2001 &&
    ! ouc_cap_ok 01550 && ! ouc_cap_ok '1500; id'
printf 'OK 配置往返、旧配置兼容、重复键与 cap 非法输入\n'

# --- status JSON without daemon / KPM
ouc_defaults; mode=auto; ouc_save_config
out=$(ouc_status)
case $out in
    *'"active":false'*'"tier":null'*'"reason":"守护进程无新读数'*'"qc3":1,"tier_max":2,'*'"kpm":{"loaded":false}}') ;;
    *) printf 'FAIL status JSON: %s\n' "$out" >&2; exit 1 ;;
esac
printf 'OK 无守护进程/无 KPM 时状态 JSON\n%s\n' "$out"

# --- KPM status word decoding
ouc_kpm() { [ "$1" = control ] && [ "$3" = status ] && printf '%s\n' $(( (5 << 8) | 7 )); }
ouc_flock() { :; }
ouc_kernel_status
[ "$kpm_json" = '"kpm":{"loaded":true,"sig_ok":1,"hooked":1,"lease":1,"applied":5}' ]
printf 'OK KPM 状态字解码 %s\n' "$kpm_json"

# --- shutdown order with replacements; no platform command runs
events=$test_dir/events
ouc_stop_daemon() { printf 'stop\n' >> "$events"; }
ouc_kpm() {
    case $1 in
        list) printf 'other\nouc\n' ;;
        control) printf 'control %s\n' "$3" >> "$events"; printf '0\n' ;;
        unload) printf 'unload %s\n' "$2" >> "$events" ;;
        *) return 1 ;;
    esac
}
ouc_defaults; mode=auto
ouc_disable
[ "$(cat "$events")" = $'control off\nstop\nunload ouc' ]
ouc_load_config
[ "$mode" = off ]
printf 'OK disable: off -> stop -> unload, mode=off\n'

# --- leave the app cgroup, reset OOM score, boot-session marker (fake trees)
OUC_ACCT=$test_dir/acct
write "$OUC_SYS/fs/cgroup/cgroup.procs" ''
write "$OUC_ACCT/cgroup.procs" ''
write "$OUC_PROC/$$/oom_score_adj" 905
ouc_detach
[ "$(cat "$OUC_SYS/fs/cgroup/cgroup.procs")" = "$$" ]
[ "$(cat "$OUC_ACCT/cgroup.procs")" = "$$" ]
[ "$(cat "$OUC_PROC/$$/oom_score_adj")" = 0 ]
write "$OUC_PROC/sys/kernel/random/boot_id" aaaa-1111
ouc_session_clear
if ouc_session_active; then exit 1; fi
ouc_session_mark
ouc_session_active
write "$OUC_PROC/sys/kernel/random/boot_id" bbbb-2222
if ouc_session_active; then exit 1; fi
ouc_session_mark
ouc_session_active
ouc_disable
if ouc_session_active; then exit 1; fi
printf 'OK 脱离 App cgroup、OOM 复位、开机会话标记（换开机即失效，disable 清除）\n'
printf '\n%d scenario checks passed\n' "$pass"
