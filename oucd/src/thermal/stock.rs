// SPDX-License-Identifier: GPL-2.0-only
use std::collections::{BTreeMap, BTreeSet};
use std::io;

use super::crypto;
use super::patch::{self, Envelope, Kind, Stages};
use crate::charger::Path;
use crate::sys::{invalid, optional, Sys};

const ODM: &str = "/odm/etc";
const VENDOR: &str = "/vendor/etc";
// TODO verify on device (cooling_device37)
const LEVEL_HIGH_DIGITS: bool = true;
const CP: [u32; 15] = [13500, 11000, 9000, 8000, 7000, 6000, 5000, 4000, 3500, 3000, 2500, 2000, 1500, 1000, 500];
const BUCK_9V: [u32; 15] = [3000, 3000, 3000, 3000, 3000, 2800, 2600, 2310, 2200, 2000, 1800, 1600, 1500, 1300, 1000];

pub fn valid_name(name: &str) -> bool {
    name.starts_with("thermal-") && name.ends_with(".conf") && name.len() > "thermal-.conf".len()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn files(sys: &impl Sys) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for directory in [VENDOR, ODM] {
        for name in sys.list(directory).into_iter().filter(|name| valid_name(name)) {
            let path = format!("{directory}/{name}");
            files.insert(name, path);
        }
    }
    files
}

pub fn scene_name(sys: &impl Sys, sconfig: Option<u32>) -> Option<String> {
    let sconfig = sconfig?;
    for name in ["thermal-map.conf", "thermal-odm-map.conf"] {
        if let Ok(bytes) = read_file(sys, name) {
            let plaintext = std::str::from_utf8(&bytes).ok().and_then(|text| map_scene(text, sconfig));
            if let Some(file) = plaintext.or_else(|| map_scene(crypto::decode(&bytes).ok()?.text().ok()?, sconfig)) {
                return Some(file);
            }
        }
    }
    None
}

fn map_scene(text: &str, sconfig: u32) -> Option<String> {
    text.lines().find_map(|line| {
        let inside = line.trim().strip_prefix('[')?.strip_suffix(']')?;
        let (id, value) = inside.split_once(':')?;
        if id.trim().parse::<u32>().ok() != Some(sconfig) {
            return None;
        }
        let value = value.trim();
        valid_name(value).then(|| value.to_owned())
    })
}

fn read_file(sys: &impl Sys, name: &str) -> io::Result<Vec<u8>> {
    if !valid_name(name) {
        return Err(invalid("温控场景文件名无效"));
    }
    if let Some(bytes) = optional(sys.read_bytes(&format!("{ODM}/{name}")))? {
        return Ok(bytes);
    }
    sys.read_bytes(&format!("{VENDOR}/{name}"))
}

pub type Step = (f64, u32);

pub struct Curves {
    pub file: String,
    pub stock: Vec<Step>,
    pub ouc: Vec<Step>,
}

pub fn curves(sys: &impl Sys, sconfig: Option<u32>, path: Path, envelope: &Envelope) -> io::Result<Curves> {
    let file = scene_name(sys, sconfig).ok_or_else(|| invalid("无法解析当前温控场景 (sconfig)"))?;
    let source = crypto::decode(&read_file(sys, &file)?)?;
    let text = source.text()?;
    let patched = patch::apply(text, &file, envelope)?.ok_or_else(|| invalid("当前原厂温控文件没有可用充电段"))?;
    Ok(Curves {
        stock: steps(&patch::charging_sections(text)?, path),
        ouc: steps(&patch::charging_sections(&patched.text)?, path),
        file,
    })
}

pub fn current_at(steps: &[Step], temp: Option<f64>) -> Option<u32> {
    let temp = temp?;
    // Use the first stage as the estimate below the lowest plotted threshold.
    steps.iter().rev().find(|(threshold, _)| *threshold <= temp)
        .or_else(|| steps.first()).map(|(_, ma)| *ma)
}

fn steps(sections: &[Stages<'_>], path: Path) -> Vec<Step> {
    let thresholds: BTreeSet<_> = sections.iter().flat_map(|section| section.trig.iter().copied()).collect();
    let dt = if path == Path::Buck { &BUCK_9V } else { &CP };
    thresholds.into_iter().filter_map(|temp| {
        let current = sections.iter().filter_map(|section| {
            let stage = section.trig.iter().enumerate().rev().find(|(_, trig)| **trig <= temp).map(|(i, _)| i);
            match section.kind {
                Kind::Sic => section.max.get(stage.unwrap_or(0)).copied(),
                Kind::Monitor => {
                    let target = section.target[stage?];
                    let level = if LEVEL_HIGH_DIGITS { target / 100 } else { target % 100 };
                    let index = usize::try_from(level.checked_sub(1)?).ok()?;
                    dt.get(index).copied()
                }
            }
        }).min()?;
        Some((f64::from(temp) / 1000.0, current))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;

    #[test]
    fn scene_prefers_odm_and_curve_combines_both_limits_by_path() {
        let sys = FakeSys::default();
        sys.put("/odm/etc/thermal-map.conf", "[3:thermal-synthetic.conf]\n");
        sys.put("/vendor/etc/thermal-map.conf", "[3:thermal-wrong.conf]\n");
        sys.put("/odm/etc/thermal-synthetic.conf", concat!(
            "[TEST-M]\nalgo_type monitor\nsensor VIRTUAL-SENSOR0\ndevice battery\npolling 1100\n",
            "trig 34000 44000\nclr 33000 43000\ntarget 308 1015\n\n",
            "[TEST-S]\nalgo_type sic\nsensor VIRTUAL-SENSOR0\ndevice thermal_fcc_override\npolling 1300\n",
            "proportion 1\nks 3 4\nki 1 2\nkc 2 3\ntrig 30000 40000\nclr 29000 39000\n",
            "target 31000 42000\nmax 12500 3300\nmin 7000 1300\n"
        ));
        sys.put("/vendor/etc/thermal-synthetic.conf", "this should lose");
        let env = Envelope::load(&sys).unwrap();
        let cp = curves(&sys, Some(3), Path::None, &env).unwrap();
        let buck = curves(&sys, Some(3), Path::Buck, &env).unwrap();
        assert_eq!(cp.stock, [(30.0, 12500), (34.0, 9000), (40.0, 3300), (44.0, 3000)]);
        assert_eq!(buck.stock, [(30.0, 12500), (34.0, 3000), (40.0, 3000), (44.0, 2000)]);
        assert_eq!(current_at(&cp.stock, Some(43.5)), Some(3300));
        assert_eq!(cp.ouc.last(), Some(&(46.5, 500)));
    }
}
