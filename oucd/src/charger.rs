// SPDX-License-Identifier: GPL-2.0-only
use std::ops::RangeInclusive;

use serde::Serialize;

use crate::sensors::{milli, power};
use crate::sys::{decimal, read_num, Sys};

const USB: &str = "/sys/class/power_supply/usb";
const QCOM: &str = "/sys/class/qcom-battery";
const AUTH: &str = "/sys/devices/platform/soc/soc:mca_strategy_pd_auth";
// On the charge pump path usb/current_now reads 0; the pump reports IBUS
// itself, in mA, and VBUS in mV (read only if usb/voltage_now gives none).
const CP_IBUS: &str = "/sys/class/xm_power/cp_master/ibus";
const CP_VBUS: &str = "/sys/class/xm_power/cp_master/vbus";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Path {
    Cp,
    Buck,
    #[default]
    None,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Proto {
    Mipps,
    Pps,
    Pd,
    Qc3b,
    Qc35,
    Qc3a,
    Qc2,
    Dcp,
    Sdp,
    Cdp,
    Unknown,
    #[default]
    None,
}

impl Proto {
    pub fn path(self) -> Path {
        match self {
            Self::Mipps | Self::Pps | Self::Qc3b | Self::Qc35 => Path::Cp,
            Self::None => Path::None,
            _ => Path::Buck,
        }
    }

    pub fn accepts_vote(self) -> bool {
        !matches!(self, Self::None | Self::Sdp | Self::Cdp | Self::Unknown)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mipps => "小米 MiPPS",
            Self::Pps => "USB PD PPS",
            Self::Pd => "PD 固定档",
            Self::Qc3b => "QC3 B 类",
            Self::Qc35 => "QC3.5",
            Self::Qc3a => "QC3 A 类",
            Self::Qc2 => "QC2",
            Self::Dcp => "普通充电器 (DCP)",
            Self::Sdp => "标准 USB (SDP)",
            Self::Cdp => "充电 USB (CDP)",
            Self::Unknown => "未知充电器",
            Self::None => "未连接",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Charger {
    pub online: bool,
    pub proto: Proto,
    pub label: &'static str,
    pub path: Path,
    pub vbus_mv: Option<i64>,
    pub ibus_ma: Option<i64>,
    pub power_mw: Option<i64>,
    // Any Xiaomi charger signal since plug-in (latched until unplug).
    #[serde(skip)]
    pub xiaomi: bool,
    // PD only: all three authentication flags read as numbers.
    #[serde(skip)]
    pub auth_readable: bool,
    // Charge pump protocols only: cp_master IBUS (mA), None if unreadable.
    // `path` follows the protocol; 0 here means the pump carries nothing.
    #[serde(skip)]
    pub pump_ma: Option<i64>,
}

impl Default for Charger {
    fn default() -> Self {
        Self {
            online: false, proto: Proto::None, label: Proto::None.label(), path: Path::None,
            vbus_mv: None, ibus_ma: None, power_mw: None, xiaomi: false, auth_readable: false, pump_ma: None,
        }
    }
}

#[derive(Default)]
pub struct ChargerReader {
    xiaomi_seen: bool,
}

// One sysfs read: the unplugged daemon checks this every second.
pub fn online(sys: &impl Sys) -> bool {
    read_num::<i32>(sys, &format!("{USB}/online")) == Some(1)
}

impl ChargerReader {
    pub fn read(&mut self, sys: &impl Sys) -> Charger {
        let online = online(sys);
        let raw = sys.read(&format!("{QCOM}/real_type")).unwrap_or_default();
        self.xiaomi_seen = online && (self.xiaomi_seen || xiaomi_signal(sys));
        // MCA reports both ordinary and Xiaomi-verified PPS as PD_PPS.
        // Keep fixed PD on Buck while the charger is still authenticating.
        let proto = if online {
            match raw.trim() {
                "PD_PPS" if self.xiaomi_seen => Proto::Mipps,
                "PD_PPS" => Proto::Pps,
                "PD" => Proto::Pd,
                "HVDCP_3_B" => Proto::Qc3b,
                "HVDCP_3P5" => Proto::Qc35,
                "HVDCP_3" => Proto::Qc3a,
                "HVDCP" => Proto::Qc2,
                "DCP" => Proto::Dcp,
                "SDP" => Proto::Sdp,
                "CDP" => Proto::Cdp,
                _ => Proto::Unknown,
            }
        } else {
            Proto::None
        };
        let path = proto.path();
        let (vbus_mv, ibus_ma, pump_ma) = bus(sys, path);
        Charger {
            online, proto, label: proto.label(), path, vbus_mv, ibus_ma,
            power_mw: power(vbus_mv, ibus_ma), xiaomi: self.xiaomi_seen,
            auth_readable: proto == Proto::Pd && auth_flags().iter().all(|path| flag(sys, path).is_some()),
            pump_ma,
        }
    }
}

// VBUS (mV), IBUS (mA) and, on the charge pump path, the pump's own IBUS.
// There a positive cp_master IBUS wins; 0 (pump idle, Buck charging) or
// unreadable falls back to usb. A charge pump value outside a sane range
// counts as unreadable.
fn bus(sys: &impl Sys, path: Path) -> (Option<i64>, Option<i64>, Option<i64>) {
    let vbus_mv = milli(sys, &format!("{USB}/voltage_now"));
    let ibus_ma = milli(sys, &format!("{USB}/current_now"));
    if path != Path::Cp {
        return (vbus_mv, ibus_ma, None);
    }
    let pump = |file: &str, sane: RangeInclusive<i64>| read_num::<i64>(sys, file).filter(|value| sane.contains(value));
    let pump_ma = pump(CP_IBUS, 0..=12_000);
    let ibus_ma = match (pump_ma, ibus_ma) {
        (Some(ma), _) if ma > 0 => Some(ma),
        (pump_ma, None) => pump_ma,
        (_, usb_ma) => usb_ma,
    };
    let vbus_mv = if vbus_mv.is_some_and(|mv| mv > 0) { vbus_mv } else { pump(CP_VBUS, 2_000..=25_000).or(vbus_mv) };
    (vbus_mv, ibus_ma, pump_ma)
}

fn auth_flags() -> [String; 3] {
    [format!("{AUTH}/verify_process"), format!("{AUTH}/verified"), format!("{QCOM}/pd_verifed")]
}

fn flag(sys: &impl Sys, path: &str) -> Option<u32> {
    decimal(sys.read(path)?.trim())
}

fn xiaomi_signal(sys: &impl Sys) -> bool {
    auth_flags().iter().any(|path| flag(sys, path).is_some_and(|value| value > 0))
        || sys.read(&format!("{AUTH}/adapter_svid")).is_some_and(|s| matches!(s.trim(), "2717" | "0x2717"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;
    use serde_json::json;

    #[test]
    fn recognizes_mca_types_and_latches_xiaomi_until_unplug() {
        let sys = FakeSys::default();
        let mut reader = ChargerReader::default();
        sys.put(&format!("{USB}/online"), "1\n");
        for (value, proto, path) in [
            ("PD", Proto::Pd, Path::Buck), ("PD_PPS", Proto::Pps, Path::Cp),
            ("HVDCP_3_B", Proto::Qc3b, Path::Cp), ("HVDCP_3P5", Proto::Qc35, Path::Cp),
            ("HVDCP_3", Proto::Qc3a, Path::Buck), ("HVDCP", Proto::Qc2, Path::Buck),
            ("DCP", Proto::Dcp, Path::Buck), ("SDP", Proto::Sdp, Path::Buck),
            ("CDP", Proto::Cdp, Path::Buck), ("USB_FLOAT", Proto::Unknown, Path::Buck),
        ] {
            sys.put(&format!("{QCOM}/real_type"), value);
            let charger = reader.read(&sys);
            assert_eq!((charger.proto, charger.path), (proto, path));
        }
        sys.put(&format!("{QCOM}/real_type"), "PD");
        sys.put(&format!("{AUTH}/adapter_svid"), "0x2717");
        assert_eq!(reader.read(&sys).proto, Proto::Pd);
        sys.put(&format!("{AUTH}/adapter_svid"), "0");
        sys.put(&format!("{QCOM}/real_type"), "PD_PPS");
        assert_eq!(reader.read(&sys).proto, Proto::Mipps);
        sys.put(&format!("{USB}/online"), "0");
        assert_eq!(reader.read(&sys).proto, Proto::None);
        sys.put(&format!("{USB}/online"), "1");
        assert_eq!(reader.read(&sys).proto, Proto::Pps);
    }

    #[test]
    fn reports_the_xiaomi_latch_and_pd_auth_readability() {
        let sys = FakeSys::default();
        let mut reader = ChargerReader::default();
        sys.put(&format!("{USB}/online"), "1");
        sys.put(&format!("{QCOM}/real_type"), "PD");
        for path in auth_flags() {
            sys.put(&path, "0\n");
        }
        let plain = reader.read(&sys);
        assert!(plain.auth_readable && !plain.xiaomi);
        sys.put(&auth_flags()[1], "");
        assert!(!reader.read(&sys).auth_readable);
        sys.put(&auth_flags()[1], "01");
        assert!(!reader.read(&sys).auth_readable);
        sys.put(&auth_flags()[1], "0");
        sys.put(&format!("{QCOM}/real_type"), "HVDCP");
        assert!(!reader.read(&sys).auth_readable);
        sys.put(&auth_flags()[0], "1");
        assert!(reader.read(&sys).xiaomi);
        sys.put(&auth_flags()[0], "0");
        assert!(reader.read(&sys).xiaomi);
        sys.put(&format!("{USB}/online"), "0");
        assert!(!reader.read(&sys).xiaomi);
        assert!(!json!(plain).as_object().unwrap().contains_key("xiaomi"));
    }

    #[test]
    fn charge_pump_ibus_comes_from_cp_master() {
        let sys = FakeSys::default();
        let mut reader = ChargerReader::default();
        let (vbus, ibus) = (format!("{USB}/voltage_now"), format!("{USB}/current_now"));
        sys.put(&format!("{USB}/online"), "1");
        sys.put(&vbus, "8800000");
        sys.put(&ibus, "0");
        sys.put(CP_IBUS, "1700\n");
        sys.put(CP_VBUS, "8790\n");
        sys.put(&format!("{QCOM}/real_type"), "HVDCP_3_B");
        let qc3b = reader.read(&sys);
        assert_eq!((qc3b.path, qc3b.vbus_mv, qc3b.ibus_ma, qc3b.power_mw), (Path::Cp, Some(8800), Some(1700), Some(14960)));
        assert_eq!(qc3b.pump_ma, Some(1700));
        sys.put(&format!("{AUTH}/adapter_svid"), "0x2717");
        sys.put(&format!("{QCOM}/real_type"), "PD_PPS");
        sys.put(CP_IBUS, "270");
        let mipps = reader.read(&sys);
        assert_eq!((mipps.proto, mipps.ibus_ma, mipps.power_mw), (Proto::Mipps, Some(270), Some(2376)));
        // Unreadable, out of range, or 0 with the pump idle: usb/current_now.
        sys.put(&ibus, "450000");
        for pump in ["", "x", "-5", "1700000", "0"] {
            sys.put(CP_IBUS, pump);
            let charger = reader.read(&sys);
            assert_eq!(charger.ibus_ma, Some(450), "{pump:?}");
            // The pump's own reading: 0 only when it says so.
            assert_eq!(charger.pump_ma, (pump == "0").then_some(0), "{pump:?}");
        }
        sys.put(&ibus, "0");
        assert_eq!(reader.read(&sys).ibus_ma, Some(0));
        sys.put(&ibus, "");
        assert_eq!(reader.read(&sys).ibus_ma, Some(0));
        sys.put(CP_IBUS, "");
        assert_eq!(reader.read(&sys).ibus_ma, None);
        // VBUS stays on usb; the pump's only when usb gives 0 or nothing.
        sys.put(&vbus, "0");
        assert_eq!(reader.read(&sys).vbus_mv, Some(8790));
        sys.put(&vbus, "");
        assert_eq!(reader.read(&sys).vbus_mv, Some(8790));
        sys.put(CP_VBUS, "8790000"); // not mV
        assert_eq!(reader.read(&sys).vbus_mv, None);
        sys.put(&vbus, "0");
        assert_eq!(reader.read(&sys).vbus_mv, Some(0));
        // Buck: usb only.
        sys.put(&format!("{QCOM}/real_type"), "HVDCP");
        sys.put(CP_IBUS, "1700");
        sys.put(CP_VBUS, "8790");
        sys.put(&vbus, "9000000");
        sys.put(&ibus, "0");
        let buck = reader.read(&sys);
        assert_eq!((buck.path, buck.vbus_mv, buck.ibus_ma, buck.power_mw), (Path::Buck, Some(9000), Some(0), Some(0)));
        assert_eq!(buck.pump_ma, None);
    }
}
