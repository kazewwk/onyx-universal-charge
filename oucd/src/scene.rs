// SPDX-License-Identifier: GPL-2.0-only
use serde::Serialize;

use crate::config::{package_like, Config, Cooler, SceneId};
use crate::sys::{read_num, Sys, THERMAL_MSG};

const BACKLIGHT: &str = "/sys/class/backlight";
const DRM: &str = "/sys/class/drm";
const TOP: &str = "/dev/cpuset/top-app/cgroup.procs";

#[derive(Serialize)]
pub struct Scene {
    pub active: SceneId,
    pub screen: bool,
    pub top_pkg: Option<String>,
    pub game: bool,
    pub cooler: Cooler,
    pub cooler_detected: bool,
    pub sconfig: Option<u32>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            active: SceneId::ScreenOff, screen: false, top_pkg: None, game: false,
            cooler: Cooler::Auto, cooler_detected: false, sconfig: None,
        }
    }
}

#[derive(Default)]
pub struct SceneReader {
    candidate: Option<String>,
    candidate_ticks: u8,
    top_pkg: Option<String>,
    cooling: Option<(f64, i64, i64)>,
    warming_since: Option<f64>,
    cooler_detected: bool,
}

impl SceneReader {
    pub fn read(
        &mut self,
        sys: &impl Sys,
        cfg: &Config,
        online: bool,
        ibat_ma: Option<i64>,
        skin_rate: Option<f64>,
    ) -> Scene {
        // Unplugged, the scene changes nothing: skip the top-app scan.
        if online {
            self.update_app(top_package(sys));
        }
        let screen = screen_on(sys);
        let game = screen && self.top_pkg.as_ref().is_some_and(|pkg| cfg.game_apps.contains(pkg));

        let now = sys.monotonic();
        if !online || cfg.cooler != Cooler::Auto {
            self.cooler_detected = false;
            self.cooling = None;
            self.warming_since = None;
        } else {
            self.update_cooler(now, ibat_ma, skin_rate);
        }
        let cooler = cfg.cooler == Cooler::On || self.cooler_detected;
        let active = match (cooler, game, screen) {
            (true, _, _) => SceneId::Cooler,
            (_, true, _) => SceneId::Game,
            (_, _, true) => SceneId::ScreenOn,
            _ => SceneId::ScreenOff,
        };
        Scene {
            active, screen, game, top_pkg: self.top_pkg.clone(), cooler: cfg.cooler,
            cooler_detected: self.cooler_detected,
            sconfig: read_num(sys, &format!("{THERMAL_MSG}/sconfig")),
        }
    }

    fn update_app(&mut self, next: Option<String>) {
        if next == self.candidate {
            self.candidate_ticks = self.candidate_ticks.saturating_add(1);
        } else {
            self.candidate = next;
            self.candidate_ticks = 1;
        }
        if self.candidate_ticks == 3 {
            self.top_pkg.clone_from(&self.candidate);
        }
    }

    fn update_cooler(&mut self, now: f64, ibat_ma: Option<i64>, skin_rate: Option<f64>) {
        let slope = skin_rate.map(|rate| rate * 60.0);
        if self.cooler_detected {
            if slope.is_some_and(|rate| rate >= 0.5) {
                let start = *self.warming_since.get_or_insert(now);
                if now - start >= 60.0 {
                    self.cooler_detected = false;
                    self.warming_since = None;
                }
            } else {
                self.warming_since = None;
            }
            return;
        }
        let Some(current) = ibat_ma.filter(|v| *v >= 5000 && slope.is_some_and(|r| r <= -0.8)) else {
            self.cooling = None;
            return;
        };
        let (start, min, max) = self.cooling.get_or_insert((now, current, current));
        *min = (*min).min(current);
        *max = (*max).max(current);
        // A spread of at most 500 mA over the observation window counts as stable.
        if *max - *min > 500 {
            self.cooling = Some((now, current, current));
        } else if now - *start >= 60.0 {
            self.cooler_detected = true;
            self.cooling = None;
        }
    }
}

fn screen_on(sys: &impl Sys) -> bool {
    let first_backlight = sys.list(BACKLIGHT).into_iter()
        .filter_map(|name| read_num::<u32>(sys, &format!("{BACKLIGHT}/{name}/brightness")))
        .map(|value| value > 0)
        .reduce(|left, right| left || right);
    if let Some(on) = first_backlight {
        return on;
    }
    let first_drm = sys.list(DRM).into_iter()
        .filter(|name| name.starts_with("card") && name.contains('-'))
        .filter_map(|name| sys.read(&format!("{DRM}/{name}/dpms")))
        .filter_map(|mode| match mode.trim() {
            "On" => Some(true),
            "Off" | "Standby" | "Suspend" => Some(false),
            _ => None,
        })
        .reduce(|left, right| left || right);
    first_drm.unwrap_or_else(|| {
        sys.read(&format!("{THERMAL_MSG}/screen_state"))
            .is_some_and(|value| matches!(value.trim(), "1" | "on" | "On"))
    })
}

fn top_package(sys: &impl Sys) -> Option<String> {
    let pids = sys.read(TOP)?;
    pids.split_whitespace().filter_map(|pid| pid.parse::<u32>().ok()).find_map(|pid| {
        let command = sys.read(&format!("/proc/{pid}/cmdline"))?;
        let name = command.split('\0').find(|item| !item.is_empty())?;
        let name = name.split(':').next()?;
        (name.contains('.') && package_like(name)).then(|| name.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;

    #[test]
    fn screen_priority_and_three_tick_game_detection() {
        let sys = FakeSys::default();
        let mut reader = SceneReader::default();
        let cfg = Config::default();
        sys.put(TOP, "3\n10\n");
        sys.put("/proc/3/cmdline", "init\0");
        sys.put("/proc/10/cmdline", "com.miHoYo.Yuanshen:game\0");
        sys.put(&format!("{BACKLIGHT}/display/brightness"), "0");
        sys.put(&format!("{DRM}/card0-eDP-1/dpms"), "On");
        for _ in 0..3 {
            assert!(!reader.read(&sys, &cfg, true, None, None).game);
        }
        sys.put(&format!("{BACKLIGHT}/display/brightness"), "1");
        assert_eq!(reader.read(&sys, &cfg, true, None, None).active, SceneId::Game);
        sys.put(TOP, "3");
        for _ in 0..2 {
            assert!(reader.read(&sys, &cfg, true, None, None).game);
        }
        assert!(!reader.read(&sys, &cfg, true, None, None).game);
    }

    #[test]
    fn auto_cooler_needs_sustained_cooling_and_warming() {
        let sys = FakeSys::default();
        let mut reader = SceneReader::default();
        let cfg = Config::default();
        for second in 0..=60 {
            sys.time.set(second);
            let scene = reader.read(&sys, &cfg, true, Some(5400), Some(-0.9 / 60.0));
            assert_eq!(scene.cooler_detected, second == 60);
        }
        for second in 61..=121 {
            sys.time.set(second);
            let scene = reader.read(&sys, &cfg, true, Some(5200), Some(0.6 / 60.0));
            assert_eq!(scene.cooler_detected, second != 121);
        }
    }

    #[test]
    fn unplugged_reads_skip_the_top_app_scan() {
        let sys = FakeSys::default();
        let mut reader = SceneReader::default();
        let mut cfg = Config::default();
        cfg.game_apps.push("com.example.game".into());
        sys.put(TOP, "10\n");
        sys.put("/proc/10/cmdline", "com.example.game\0");
        sys.put(&format!("{BACKLIGHT}/display/brightness"), "1");
        for _ in 0..5 {
            assert_eq!(reader.read(&sys, &cfg, false, None, None).top_pkg, None);
        }
        for tick in 1..=3 {
            let scene = reader.read(&sys, &cfg, true, None, None);
            assert_eq!(scene.game, tick == 3, "{tick}");
        }
        // The last package stays known while unplugged.
        sys.put(TOP, "");
        assert_eq!(reader.read(&sys, &cfg, false, None, None).top_pkg.as_deref(), Some("com.example.game"));
    }
}
