// SPDX-License-Identifier: GPL-2.0-only
use super::*;

#[test]
fn allowlist_rejects_hazards_and_path_escapes() {
    let sys = FakeSys::default();
    for path in [
        "/sys/class/thermal/thermal_message/board_sensor_temp",
        "/sys/class/thermal/thermal_message/temp_state",
        "/sys/class/thermal/thermal_zone0/temp",
        "/sys/class/power_supply/battery/temp",
        "/sys/class/xm_power/charger/charger_thermal/wired_thermal_remove",
        "/sys/class/xm_power/charger/charger_thermal/wired_chg_curr",
        "/sys/class/xm_power/charger/charger_thermal/wired_ctrl_limit",
        "/sys/class/xm_power/charger/charger_thermal/debug_ctrl",
        "/sys/class/xm_power/charger/connector/connector_temp_1",
        "/sys/class/xm_power/charger/charge_interface/input_suspend",
        "/sys/class/xm_power/charger/charge_interface/shipmode_count_reset",
        "/sys/class/power_supply/usb/input_current_limit",
        "/sys/class/xm_power/charger/charge_interface/ichg_limit.impostor",
        "/data/adb/ouc-other/config.json",
        "/data/adb/ouc/../../vendor/test",
        "/data/vendor/thermal/decrypt.txt",
        "/data/vendor/thermal/config/../decrypt.txt",
        "/sdcard/Download/ouc-diag-1/escape",
    ] {
        assert!(sys.mutate(path, Mutation::Vote("ouc buck 500")).is_err(), "{path}");
        assert!(atomic(&sys, path, b"test", true).is_err(), "{path}");
        assert!(remove(&sys, path).is_err(), "{path}");
    }
}

#[test]
fn allowlist_checks_the_vote_payload() {
    for bad in [
        "ouc quick 0#0", "ouc quick 1500#1500", "ouc quick 2000#-1", "ouc quick -1#-1",
        "ouc buck -1", "ouc buck 4001", "ouc buck 499", "ouc buck 0500", "ouc buck 500 extra",
        "MTBF buck 500", "shell buck 500", "other buck 0",
    ] {
        assert!(check_mutation(ICHG, &Mutation::Vote(bad)).is_err(), "{bad}");
    }
    // The Buck ceiling equals the 0.4 boost charge cap (and the stock
    // buck_charge_curr default vote), so it never eats the boost.
    for good in ["ouc quick 2000#2000", "ouc quick 22000#22000", "ouc buck 0", "ouc buck 3600", "ouc buck 4000"] {
        assert!(check_mutation(ICHG, &Mutation::Vote(good)).is_ok(), "{good}");
        assert!(check_mutation(ICHG_REAL, &Mutation::Vote(good)).is_ok(), "{good}");
    }
    assert!(check_mutation(ENABLE, &Mutation::Vote("ouc all 0")).is_ok());
    assert!(check_mutation(ENABLE_REAL, &Mutation::Vote("ouc all 1")).is_ok());
    assert!(check_mutation(ENABLE, &Mutation::Vote("ouc all -1")).is_err());
}

#[test]
fn allowlist_checks_command_argv() {
    let good: &[(&str, &[&str])] = &[
        ("date", &["-u", "+%Y%m%dT%H%M%SZ"]),
        ("ls", &["-lZ", OVERRIDE_DIR]),
        ("getprop", &[]),
        ("getprop", &["init.svc.mi_thermald"]),
        ("setprop", &["ctl.restart", "mi_thermald"]),
        (KSUD, &["kpm", "list"]),
        (KSUD, &["kpm", "load", "/data/adb/modules/ouc/ouc.kpm"]),
        (KSUD, &["kpm", "control", "ouc", "off"]),
        (KSUD, &["kpm", "control", "ouc", "status"]),
        (KSUD, &["kpm", "control", "ouc", "version"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 2000 3600 1600 3600 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 4 500 500 500 500 500"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 7 1800 3300 1400 3300 1800"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 3000 4000 1800 4000 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 7 3000 4000 2000 4000 2000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 8500 1000 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9500 2500 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b off"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b-info"]),
    ];
    for (program, args) in good {
        assert!(allowed_command(program, args), "{program} {args:?}");
    }
    let bad: &[(&str, &[&str])] = &[
        ("ksud", &["kpm", "list"]),
        ("/system/bin/sh", &["-c", "id"]),
        ("date", &["-s", "2020"]),
        ("ls", &["-lZ", "/data"]),
        ("getprop", &["init.svc.a/b"]),
        ("getprop", &["ro.serialno"]),
        ("setprop", &["ctl.restart", "a;b"]),
        ("setprop", &["ctl.stop", "mi_thermald"]),
        ("setprop", &["persist.sys.x", "1"]),
        (KSUD, &["kpm", "unload", "ouc"]),
        (KSUD, &["kpm", "info", "ouc"]),
        (KSUD, &["kpm", "load", "/data/local/tmp/ouc.kpm"]),
        (KSUD, &["kpm", "control", "ouc", "skips"]),
        (KSUD, &["kpm", "control", "other", "off"]),
        (KSUD, &["kpm", "control", "ouc", "off", "extra"]),
        (KSUD, &["module", "list"]),
        (KSUD, &["kpm", "control", "ouc", "lease", "8000", "1", "2000", "3600", "1600", "3600", "2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 9000 1 2000 3600 1600 3600 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 0 2000 3600 1600 3600 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 8 2000 3600 1600 3600 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 3001 4000 2000 4000 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 3000 4001 2000 4000 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 2 3000 4000 2001 4000 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 2 3000 4000 2000 4001 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 4 3000 4000 2000 4000 2001"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 4 499 3600 1600 3600 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 0500 3600 1600 3600 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 2000 3600 1600 3600"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 2000 3600 1600 3600 2000 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 2000 3600 1600 3600 2000 "]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 2000  3600 1600 3600 2000"]),
        (KSUD, &["kpm", "control", "ouc", "lease 8000 1 2000 3600 1600 3600 -1"]),
        // QC3 class B: fixed TTL and power (22000 mW), three VBUS tiers, IBUS 1000-2500.
        (KSUD, &["kpm", "control", "ouc", "qc3b 7999 9000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 1000 9000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 08000 9000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 8000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9100 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 10000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 12000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 09000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 999 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 2501 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 02300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 +2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 -1 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 2300 20000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 2300 22001"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 2300"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 2300 22000 1"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b 8000 9000 2300 22000 "]),
        (KSUD, &["kpm", "control", "ouc", "qc3b  8000 9000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", " qc3b 8000 9000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "QC3B 8000 9000 2300 22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b", "8000", "9000", "2300", "22000"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b", "off"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b on"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b off "]),
        (KSUD, &["kpm", "control", "ouc", "qc3b-info 1"]),
        (KSUD, &["kpm", "control", "ouc", "qc3b_info"]),
        (KSUD, &["kpm", "control", "ouc", "version 1"]),
        (KSUD, &["kpm", "control", "ouc", "VERSION"]),
        (KSUD, &["kpm", "control", "other", "qc3b off"]),
        (KSUD, &["kpm", "control", "other", "qc3b 8000 9000 2300 22000"]),
    ];
    for (program, args) in bad {
        assert!(!allowed_command(program, args), "{program} {args:?}");
    }
    let sys = FakeSys::default();
    assert_eq!(sys.command(KSUD, &["kpm", "unload", "ouc"]).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    assert!(sys.commands.borrow().is_empty());
}

#[test]
fn appends_stay_in_the_private_directories() {
    let sys = FakeSys::default();
    for path in [
        "/data/adb/ouc/sessions/20261206-120000_pd.csv", "/data/adb/ouc/sessions/index.jsonl", "/dev/ouc/x",
    ] {
        assert!(sys.mutate(path, Mutation::Append(b"a\n")).is_ok(), "{path}");
    }
    assert_eq!(sys.read("/data/adb/ouc/sessions/index.jsonl").as_deref(), Some("a\n"));
    for path in [
        "/data/vendor/thermal/config/thermal-normal.conf", "/sdcard/Download/ouc-diag-1.txt",
        "/sys/class/xm_power/charger/charge_interface/ichg_limit", "/data/adb/ouc/sessions/../../x",
        "/data/adb/ouc", "/data/adb/ouc-other/x", "/dev/kmsg", "relative.csv",
    ] {
        assert!(sys.mutate(path, Mutation::Append(b"a\n")).is_err(), "{path}");
    }
}
