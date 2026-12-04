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
        "ouc buck -1", "ouc buck 4000", "ouc buck 0500", "ouc buck 500 extra",
        "MTBF buck 500", "shell buck 500", "other buck 0",
    ] {
        assert!(check_mutation(ICHG, &Mutation::Vote(bad)).is_err(), "{bad}");
    }
    for good in ["ouc quick 2000#2000", "ouc quick 22000#22000", "ouc buck 0", "ouc buck 3600"] {
        assert!(check_mutation(ICHG, &Mutation::Vote(good)).is_ok(), "{good}");
        assert!(check_mutation(ICHG_REAL, &Mutation::Vote(good)).is_ok(), "{good}");
    }
    assert!(check_mutation(ENABLE, &Mutation::Vote("ouc all 0")).is_ok());
    assert!(check_mutation(ENABLE_REAL, &Mutation::Vote("ouc all 1")).is_ok());
    assert!(check_mutation(ENABLE, &Mutation::Vote("ouc all -1")).is_err());
}
