// SPDX-License-Identifier: GPL-2.0-only
use serde::Serialize;

use crate::sensors::{milli, power};
use crate::sys::{decimal, read_num, Sys};

const USB: &str = "/sys/class/power_supply/usb";
const QCOM: &str = "/sys/class/qcom-battery";
const AUTH: &str = "/sys/devices/platform/soc/soc:mca_strategy_pd_auth";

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
}

impl Default for Charger {
    fn default() -> Self {
        Self {
            online: false, proto: Proto::None, label: Proto::None.label(), path: Path::None,
            vbus_mv: None, ibus_ma: None, power_mw: None, xiaomi: false, auth_readable: false,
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
        let vbus_mv = milli(sys, &format!("{USB}/voltage_now"));
        let ibus_ma = milli(sys, &format!("{USB}/current_now"));
        Charger {
            online, proto, label: proto.label(), path: proto.path(), vbus_mv, ibus_ma,
            power_mw: power(vbus_mv, ibus_ma), xiaomi: self.xiaomi_seen,
            auth_readable: proto == Proto::Pd && auth_flags().iter().all(|path| flag(sys, path).is_some()),
        }
    }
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
}
