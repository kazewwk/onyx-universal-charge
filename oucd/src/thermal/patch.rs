// SPDX-License-Identifier: GPL-2.0-only
use std::io;
use std::ops::Range;

use serde::Deserialize;

use super::conf::{Conf, Section};
use crate::sys::{invalid, optional, Sys};

const ENVELOPE_FILE: &str = "/data/adb/modules/ouc/etc/envelope.json";
const BUNDLED: &str = include_str!("../../../module/etc/envelope.json");
const SENSOR: &str = "VIRTUAL-SENSOR0";
const COMMON: [&str; 7] = ["algo_type", "sensor", "device", "polling", "trig", "clr", "target"];
const EXTRA_SIC: [&str; 6] = ["proportion", "ks", "ki", "kc", "max", "min"];
const GAINS: [&str; 3] = ["ks", "ki", "kc"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    game_patterns: Vec<String>,
    default: Variant,
    game: Variant,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    sic: Sic,
    monitor: Monitor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sic {
    trig: Vec<i32>,
    clr: Vec<i32>,
    target: Vec<i32>,
    max: Vec<u32>,
    min: Vec<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Monitor {
    trig: Vec<i32>,
    clr: Vec<i32>,
    target: Vec<i32>,
}

impl Envelope {
    pub fn load(sys: &impl Sys) -> io::Result<Self> {
        let bytes = optional(sys.read_bytes(ENVELOPE_FILE))?;
        Self::parse(bytes.as_deref().unwrap_or(BUNDLED.as_bytes()))
    }

    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let envelope: Self = serde_json::from_slice(bytes)
            .map_err(|err| invalid(format!("兜底曲线格式无效：{err}")))?;
        if envelope.game_patterns.iter().any(|pattern| pattern.is_empty() || !pattern.is_ascii()) {
            return Err(invalid("兜底曲线的游戏场景匹配项无效"));
        }
        envelope.default.validate("default")?;
        envelope.game.validate("game")?;
        Ok(envelope)
    }

    fn select(&self, name: &str) -> &Variant {
        let name = name.to_ascii_lowercase();
        if self.game_patterns.iter().any(|pattern| name.contains(&pattern.to_ascii_lowercase())) {
            &self.game
        } else {
            &self.default
        }
    }
}

impl Variant {
    fn validate(&self, name: &str) -> io::Result<()> {
        let sic = &self.sic;
        let monitor = &self.monitor;
        let valid_thresholds = |trig: &[i32], clr: &[i32], target: &[i32]| {
            !trig.is_empty() && trig.len() == clr.len() && trig.len() == target.len()
                && trig.windows(2).all(|pair| pair[0] < pair[1])
                && trig.iter().zip(clr).all(|(high, low)| 0 <= *low && low < high)
        };
        let sic_ok = valid_thresholds(&sic.trig, &sic.clr, &sic.target)
            && sic.target.iter().all(|v| *v >= 0)
            && sic.trig.len() == sic.max.len() && sic.trig.len() == sic.min.len()
            && sic.max.iter().zip(&sic.min).all(|(max, min)| min <= max && *max <= 15600);
        let monitor_ok = valid_thresholds(&monitor.trig, &monitor.clr, &monitor.target)
            && monitor.target.iter().all(|value| {
                let level = value / 100;
                (1..=15).contains(&level) && level != 13 && value % 100 == level
            });
        if sic_ok && monitor_ok {
            Ok(())
        } else {
            Err(invalid(format!("兜底曲线 {name} 的阈值、档位或限流数组不符合约束")))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Monitor,
    Sic,
}

pub struct Stages<'a> {
    pub kind: Kind,
    pub trig: Vec<i32>,
    pub target: Vec<i32>,
    pub max: Vec<u32>,
    gains: [Vec<&'a str>; 3],
}

pub struct SicMarker {
    pub section: String,
    pub trig: Vec<i32>,
}

pub struct Patched {
    pub text: String,
    pub sic: Vec<SicMarker>,
}

fn stages<'a>(section: &Section<'a>) -> io::Result<Option<Stages<'a>>> {
    let kind = section.entries.iter().filter(|entry| entry.key == "device").find_map(|entry| {
        match entry.value.split_whitespace().next() {
            Some("battery") => Some(Kind::Monitor),
            Some("thermal_fcc_override") => Some(Kind::Sic),
            _ => None,
        }
    });
    let Some(kind) = kind else { return Ok(None) };
    if section.value("sensor").is_some_and(|sensor| {
        !sensor.is_empty() && sensor.split_whitespace().count() == 1 && sensor != SENSOR
    }) && section.entries.iter().filter(|entry| entry.key == "sensor").count() == 1 {
        return Ok(None);
    }
    let (expected_device, algorithm, extra) = match kind {
        Kind::Monitor => ("battery", "monitor", &[][..]),
        Kind::Sic => ("thermal_fcc_override", "sic", &EXTRA_SIC[..]),
    };
    if section.malformed || section.entries.len() != COMMON.len() + extra.len()
        || COMMON.iter().chain(extra).any(|key| section.entry(key).is_none())
        || section.value("device") != Some(expected_device) || section.value("sensor") != Some(SENSOR)
        || !section.value("algo_type").is_some_and(|value| value.eq_ignore_ascii_case(algorithm))
        || section.value("polling").and_then(|value| value.parse::<u32>().ok()).is_none()
    {
        return Err(invalid(format!("段 [{}] 的键集合或字段不符合预期", section.name)));
    }
    let values = |key| section.value(key).unwrap_or_default();
    let trig = integers(values("trig"));
    let clr = integers(values("clr"));
    let target = integers(values("target"));
    let bad = || invalid(format!("段 [{}] 的阶梯数组长度或数值无效", section.name));
    let (Some(trig), Some(clr), Some(target)) = (trig, clr, target) else { return Err(bad()) };
    let count = trig.len();
    if count == 0 || clr.len() != count || target.len() != count {
        return Err(bad());
    }
    let mut result = Stages { kind, trig, target, max: Vec::new(), gains: std::array::from_fn(|_| Vec::new()) };
    if kind == Kind::Sic {
        result.max = parse_array(values("max")).ok_or_else(&bad)?;
        let min: Vec<u32> = parse_array(values("min")).ok_or_else(&bad)?;
        if result.max.len() != count || min.len() != count || !numeric(values("proportion")) {
            return Err(bad());
        }
        for (gain, key) in result.gains.iter_mut().zip(GAINS) {
            *gain = values(key).split_whitespace().collect();
            if gain.len() != count || !gain.iter().all(|value| numeric(value)) {
                return Err(bad());
            }
        }
    }
    Ok(Some(result))
}

fn parse_array<T: std::str::FromStr>(values: &str) -> Option<Vec<T>> {
    values.split_whitespace().map(|number| number.parse().ok()).collect()
}

pub fn integers(values: &str) -> Option<Vec<i32>> {
    parse_array(values)
}

fn numeric(value: &str) -> bool {
    value.parse::<f64>().is_ok_and(f64::is_finite)
}

pub fn charging_sections(text: &str) -> io::Result<Vec<Stages<'_>>> {
    let mut sections = Vec::new();
    for section in &Conf::parse(text).sections {
        sections.extend(stages(section)?);
    }
    Ok(sections)
}

fn join<T: ToString>(array: &[T]) -> String {
    array.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
}

fn change(changes: &mut Vec<(Range<usize>, String)>, section: &Section<'_>, key: &str, value: String) {
    let entry = section.entry(key).expect("section passed the schema gate");
    changes.push((entry.span.clone(), value));
}

pub fn apply(text: &str, file: &str, envelope: &Envelope) -> io::Result<Option<Patched>> {
    let conf = Conf::parse(text);
    let variant = envelope.select(file);
    let mut changes = Vec::new();
    let mut sic = Vec::new();
    for section in &conf.sections {
        let Some(stock) = stages(section)? else { continue };
        match stock.kind {
            Kind::Monitor => {
                let m = &variant.monitor;
                for (key, values) in [("trig", &m.trig), ("clr", &m.clr), ("target", &m.target)] {
                    change(&mut changes, section, key, join(values));
                }
            }
            Kind::Sic => {
                let s = &variant.sic;
                for (key, values) in [("trig", &s.trig), ("clr", &s.clr), ("target", &s.target)] {
                    change(&mut changes, section, key, join(values));
                }
                // The L1 curve may move thresholds while staying within the stock
                // section's peak current for this scene.
                let stock_peak = stock.max.iter().copied().max().expect("nonempty SIC stages");
                for (key, values) in [("max", &s.max), ("min", &s.min)] {
                    let capped: Vec<_> = values.iter().map(|&value| value.min(stock_peak)).collect();
                    change(&mut changes, section, key, join(&capped));
                }
                for (key, gain) in GAINS.into_iter().zip(&stock.gains) {
                    let resized = resize_gain(gain, &stock.target, &s.target);
                    change(&mut changes, section, key, join(&resized));
                }
                // A marker proves mi_thermald loaded OUC's file only if the stock
                // dump cannot show the same thresholds.
                if stock.trig != s.trig {
                    sic.push(SicMarker { section: section.name.to_owned(), trig: s.trig.clone() });
                }
            }
        }
    }
    Ok((!changes.is_empty()).then(|| Patched { text: conf.replace(changes), sic }))
}

fn resize_gain<'a>(gain: &[&'a str], stock_targets: &[i32], targets: &[i32]) -> Vec<&'a str> {
    // The first two stages are fixed-current stages. Each later gain comes
    // from the nearest stock PI target, breaking ties toward the first stage.
    targets.iter().enumerate().map(|(stage, &target)| {
        if stage < 2 {
            "0"
        } else {
            let (nearest, _) = stock_targets.iter().enumerate()
                .min_by_key(|(_, stock)| (i64::from(**stock) - i64::from(target)).abs())
                .expect("nonempty SIC stages");
            gain[nearest]
        }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MONITOR: &str = "[M]\r\nalgo_type monitor\r\nsensor VIRTUAL-SENSOR0\r\ndevice battery\r\npolling 2000\r\ntrig\t32000 40000  \r\nclr 31500 39000\r\ntarget 203 607\r\n";
    const SIC: &str = "[S]\r\nalgo_type sic\r\nsensor VIRTUAL-SENSOR0\r\ndevice thermal_fcc_override\r\npolling 2500\r\nproportion 3\r\ntrig 19000 38000 46000\r\nclr 18000 37000 45000\r\ntarget 20000 42000 50000\r\nks 7 9 11\r\nki 1 2 3\r\nkc 10.0 12.0 14.0\r\nmax 12000 9000 500\r\nmin 11000 4200 500\r\n";

    #[test]
    fn validates_all_envelope_variants() {
        assert!(Envelope::parse(BUNDLED.as_bytes()).is_ok());
        for (field, value) in [
            ("trig", json!([50, 50, 60, 70, 80])),
            ("clr", json!([41000, 42000, 43500, 44500, 45500])),
            ("target", json!([303, 505, 809, 1212, 1515])),
            ("target", json!([303, 505, 808, 1313, 1515])),
            ("target", json!([303, 505, 808, 1212, 1616])),
        ] {
            let mut raw: serde_json::Value = serde_json::from_str(BUNDLED).unwrap();
            raw["default"]["monitor"][field] = value;
            assert!(Envelope::parse(&serde_json::to_vec(&raw).unwrap()).is_err(), "{field}");
        }
        for (field, value) in [
            ("max", json!([15601, 15600, 13500, 10000, 6000, 3000, 1000, 600])),
            ("max", json!([1, 15600, 13500, 10000, 6000, 3000, 1000, 600])),
            ("min", json!([13000])),
        ] {
            let mut raw: serde_json::Value = serde_json::from_str(BUNDLED).unwrap();
            raw["game"]["sic"][field] = value;
            assert!(Envelope::parse(&serde_json::to_vec(&raw).unwrap()).is_err(), "{field}");
        }
    }

    #[test]
    fn patch_changes_only_charging_values_and_resizes_stock_gains() {
        let envelope = Envelope::parse(BUNDLED.as_bytes()).unwrap();
        let untouched = "[SENSOR]\r\nalgo_type virtual\r\nsensor\tOTHER  \r\n";
        let other = MONITOR.replace("VIRTUAL-SENSOR0", "OTHER");
        let stock = format!("{untouched}\r\n{other}\r\n{MONITOR}\r\n{SIC}");
        let patched = apply(&stock, "thermal-test.conf", &envelope).unwrap().unwrap();
        assert!(patched.text.starts_with(&format!("{untouched}\r\n{other}\r\n")));
        assert!(patched.text.contains("trig\t41000 43000 44500 45500 46500  \r\n"));
        assert!(patched.text.contains("polling 2500\r\nproportion 3\r\n"));
        assert!(patched.text.contains("ks 0 0 9 9 9 9 9 11\r\n"));
        assert!(patched.text.contains("kc 0 0 12.0 12.0 12.0 12.0 12.0 14.0\r\n"));
        assert!(patched.text.contains("max 12000 12000 12000 10000 6000 3000 1000 600\r\n"));
        let game = apply(&stock, "thermal-test-game.conf", &envelope).unwrap().unwrap();
        assert_eq!(game.sic[0].trig[0], 13500);
        assert!(game.text.contains("target 0 38500"));
    }

    #[test]
    fn sic_marker_only_where_trig_changes() {
        let envelope = Envelope::parse(BUNDLED.as_bytes()).unwrap();
        let ouc = &envelope.select("thermal-test.conf").sic;
        let line = |values: &[i32]| values.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
        let same = format!(
            "[S]\r\nalgo_type sic\r\nsensor VIRTUAL-SENSOR0\r\ndevice thermal_fcc_override\r\npolling 2500\r\n\
             proportion 3\r\ntrig {}\r\nclr {}\r\ntarget {}\r\nks 0 0 1 1 1 1 1 1\r\nki 0 0 1 1 1 1 1 1\r\n\
             kc 0 0 1 1 1 1 1 1\r\nmax 8000 8000 8000 7000 6000 3000 1000 600\r\n\
             min 8000 8000 6000 5000 2500 2000 1000 600\r\n",
            line(&ouc.trig), line(&ouc.clr), line(&ouc.target),
        );
        let patched = apply(&same, "thermal-test.conf", &envelope).unwrap();
        assert!(patched.map_or(true, |p| p.sic.is_empty()), "stock trig equal to OUC's is no proof");
        let changed = apply(SIC, "thermal-test.conf", &envelope).unwrap().unwrap();
        assert_eq!(changed.sic.len(), 1);
    }

    #[test]
    fn rejects_odd_charging_sections_as_a_whole() {
        let envelope = Envelope::parse(BUNDLED.as_bytes()).unwrap();
        for odd in [
            SIC.replace("ki 1 2 3", "ki 1 2"),
            SIC.replace("ks 7 9 11", "ks 7 nine 11"),
            SIC.replace("proportion", "unexpected"),
            SIC.replace("polling 2500", "polling 2500\r\npolling 3000"),
            SIC.replace("sensor VIRTUAL-SENSOR0\r\n", ""),
        ] {
            assert!(apply(&format!("{MONITOR}\r\n{odd}"), "thermal-test.conf", &envelope).is_err());
        }
    }
}
