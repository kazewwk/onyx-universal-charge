// SPDX-License-Identifier: GPL-2.0-only
use serde::Serialize;

use crate::charger::Path;
use crate::sys::{read_num, Sys, THERMAL_MSG};

const BATTERY: &str = "/sys/class/power_supply/battery";
const ZONES: &str = "/sys/class/thermal";
const CP_DIE: &str = "/sys/class/xm_power/cp_master/tdie";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SensorId {
    Batt,
    Chg,
    Conn,
    Skin,
}

pub const IDS: [SensorId; 4] = [SensorId::Batt, SensorId::Chg, SensorId::Conn, SensorId::Skin];

impl SensorId {
    pub fn label(self) -> &'static str {
        match self {
            Self::Batt => "电池",
            Self::Chg => "充电芯片",
            Self::Conn => "USB 接口",
            Self::Skin => "机身",
        }
    }

    pub fn tau(self) -> f64 {
        match self {
            Self::Batt => 90.0,
            Self::Skin => 60.0,
            Self::Chg | Self::Conn => 30.0,
        }
    }
}

pub type Readings = [Option<f64>; 4];

#[derive(Serialize)]
pub struct Battery {
    pub soc: Option<i32>,
    pub temp_c: Option<f64>,
    pub vbat_mv: Option<i64>,
    pub ibat_ma: Option<i64>,
    pub power_mw: Option<i64>,
    pub status: String,
}

impl Default for Battery {
    fn default() -> Self {
        Self {
            soc: None, temp_c: None, vbat_mv: None, ibat_ma: None, power_mw: None,
            status: "unknown".into(),
        }
    }
}

pub fn milli(sys: &impl Sys, path: &str) -> Option<i64> {
    Some(i64::from(read_num::<i32>(sys, path)?) / 1000)
}

pub fn power(mv: Option<i64>, ma: Option<i64>) -> Option<i64> {
    Some(mv? * ma? / 1000)
}

fn sane(value: f64) -> Option<f64> {
    (-20.0..=120.0).contains(&value).then_some(value)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Zone {
    Chip,
    Connector,
    Battery,
}

#[derive(Default)]
pub struct SensorReader {
    zones: Vec<(Zone, String)>,
    discovered: Option<f64>,
}

impl SensorReader {
    fn discover(&mut self, sys: &impl Sys) {
        self.zones.clear();
        for dir in sys.list(ZONES).into_iter().filter(|name| name.starts_with("thermal_zone")) {
            let base = format!("{ZONES}/{dir}");
            let kind = sys.read(&format!("{base}/type")).unwrap_or_default();
            let zone = match kind.trim() {
                "charger_therm" => Zone::Chip,
                "conn_therm" | "conn_therm2" => Zone::Connector,
                "batt_therm" => Zone::Battery,
                _ => continue,
            };
            self.zones.push((zone, format!("{base}/temp")));
        }
        self.discovered = Some(sys.monotonic());
    }

    fn zone_max(&self, sys: &impl Sys, kind: Zone) -> Option<f64> {
        self.zones.iter().filter(|(zone, _)| *zone == kind)
            .filter_map(|(_, path)| sane(read_num::<f64>(sys, path)? / 1000.0))
            .reduce(f64::max)
    }

    pub fn read(&mut self, sys: &impl Sys, path: Path) -> (Battery, Readings) {
        let now = sys.monotonic();
        if self.discovered.map_or(true, |prev| now - prev >= 60.0) {
            self.discover(sys);
        }
        let batt = read_num::<f64>(sys, &format!("{BATTERY}/temp")).and_then(|c| sane(c / 10.0));
        let skin = read_num::<f64>(sys, &format!("{THERMAL_MSG}/board_sensor_temp"))
            .and_then(|v| sane(if v.abs() > 1000.0 { v / 1000.0 } else { v }));
        let die = if path == Path::Cp {
            read_num::<f64>(sys, CP_DIE).filter(|v| *v != 0.0).and_then(sane)
        } else {
            None
        };
        let chg = self.zone_max(sys, Zone::Chip).into_iter().chain(die).reduce(f64::max);
        let conn = self.zone_max(sys, Zone::Connector);
        let soc = read_num::<i32>(sys, &format!("{BATTERY}/capacity")).filter(|v| (0..=100).contains(v));
        let vbat_mv = milli(sys, &format!("{BATTERY}/voltage_now"));
        // The Onyx fuel gauge reports negative current while charging.
        let ibat_ma = milli(sys, &format!("{BATTERY}/current_now")).map(|ma| -ma);
        let status = sys.read(&format!("{BATTERY}/status"))
            .map(|text| text.trim().to_ascii_lowercase().replace(' ', "_"))
            .filter(|text| !text.is_empty()).unwrap_or_else(|| "unknown".into());
        let battery = Battery { soc, temp_c: batt, vbat_mv, ibat_ma, power_mw: power(vbat_mv, ibat_ma), status };
        (battery, [batt, chg, conn, skin])
    }

    pub fn batt_therm(&self, sys: &impl Sys) -> Option<f64> {
        self.zone_max(sys, Zone::Battery)
    }
}

pub fn stock_level(sys: &impl Sys) -> Option<u32> {
    const THERMAL: &str = "/sys/class/xm_power/charger/charger_thermal";
    read_num(sys, &format!("{THERMAL}/wired_ctrl_limit"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;

    #[test]
    fn converts_and_combines_only_valid_sensor_values() {
        let sys = FakeSys::default();
        sys.put(&format!("{BATTERY}/temp"), "371");
        sys.put(&format!("{BATTERY}/voltage_now"), "4120000");
        sys.put(&format!("{BATTERY}/current_now"), "-5200000");
        sys.put(&format!("{THERMAL_MSG}/board_sensor_temp"), "38250");
        sys.put(CP_DIE, "60");
        for (i, (name, value)) in [
            ("charger_therm", "41000"), ("conn_therm", "37000"), ("conn_therm2", "39000"),
            ("batt_therm", "45000"), ("conn_therm", "123000"),
        ].into_iter().enumerate() {
            sys.put(&format!("{ZONES}/thermal_zone{i}/type"), name);
            sys.put(&format!("{ZONES}/thermal_zone{i}/temp"), value);
        }
        let mut reader = SensorReader::default();
        let (battery, readings) = reader.read(&sys, Path::Cp);
        assert_eq!(battery.ibat_ma, Some(5200));
        assert_eq!(readings, [Some(37.1), Some(60.0), Some(39.0), Some(38.25)]);
        assert_eq!(reader.batt_therm(&sys), Some(45.0));
        assert_eq!(reader.read(&sys, Path::Buck).1[SensorId::Chg as usize], Some(41.0));
    }
}
