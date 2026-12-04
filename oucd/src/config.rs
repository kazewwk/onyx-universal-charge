// SPDX-License-Identifier: GPL-2.0-only
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::sys::{atomic, invalid, optional, Sys};

pub const FILE: &str = "/data/adb/ouc/config.json";

const BATT: [f64; 2] = [34.0, 44.0];
const SKIN: [f64; 2] = [36.0, 46.0];
const CONN: [f64; 2] = [38.0, 50.0];
const CHG: [f64; 2] = [40.0, 56.0];
const MAX_MA: [i32; 2] = [1000, 13500];
const HARD_BATT: [f64; 2] = [40.0, 46.0];
const HARD_SKIN: [f64; 2] = [40.0, 46.0];
const HARD_CONN: [f64; 2] = [42.0, 52.0];
const HARD_CHG: [f64; 2] = [45.0, 60.0];
const TAPER_START: [i32; 2] = [70, 100];
const TAPER_DELTA: [f64; 2] = [0.0, 5.0];
const BYPASS_SOC: [i32; 2] = [10, 80];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Aggressive,
    Smart,
    Balanced,
    Stock,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cooler {
    On,
    Off,
    Auto,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneId {
    ScreenOff,
    ScreenOn,
    Game,
    Cooler,
}

impl SceneId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ScreenOff => "screen_off",
            Self::ScreenOn => "screen_on",
            Self::Game => "game",
            Self::Cooler => "cooler",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ScreenOff => "息屏",
            Self::ScreenOn => "亮屏",
            Self::Game => "游戏",
            Self::Cooler => "散热器",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Temperatures {
    pub batt: f64,
    pub skin: f64,
    pub conn: f64,
    pub chg: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub batt: f64,
    pub skin: f64,
    pub conn: f64,
    pub chg: f64,
    pub max_ma: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profiles {
    screen_off: Profile,
    screen_on: Profile,
    game: Profile,
    cooler: Profile,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Taper {
    pub start: i32,
    pub delta_c: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bypass {
    pub enabled: bool,
    pub only_game: bool,
    pub soc_min: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    v: u32,
    pub mode: Mode,
    pub profiles: Profiles,
    pub hard: Temperatures,
    pub soc_taper: Taper,
    pub game_apps: Vec<String>,
    pub cooler: Cooler,
    pub bypass: Bypass,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            v: 2,
            mode: Mode::Smart,
            profiles: Profiles {
                screen_off: Profile { batt: 42.0, skin: 44.0, conn: 46.0, chg: 52.0, max_ma: 13500 },
                screen_on: Profile { batt: 40.0, skin: 41.0, conn: 45.0, chg: 50.0, max_ma: 13500 },
                game: Profile { batt: 38.0, skin: 40.0, conn: 44.0, chg: 48.0, max_ma: 8000 },
                cooler: Profile { batt: 41.0, skin: 43.0, conn: 46.0, chg: 52.0, max_ma: 13500 },
            },
            hard: Temperatures {
                batt: HARD_BATT[1], skin: HARD_SKIN[1], conn: HARD_CONN[1], chg: HARD_CHG[1],
            },
            soc_taper: Taper { start: 85, delta_c: 2.0 },
            game_apps: vec!["com.miHoYo.Yuanshen".into(), "com.tencent.tmgp.sgame".into()],
            cooler: Cooler::Auto,
            bypass: Bypass { enabled: false, only_game: true, soc_min: 20 },
        }
    }
}

pub fn package_like(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
}

impl Config {
    pub fn profile(&self, scene: SceneId) -> Profile {
        match scene {
            SceneId::ScreenOff => self.profiles.screen_off,
            SceneId::ScreenOn => self.profiles.screen_on,
            SceneId::Game => self.profiles.game,
            SceneId::Cooler => self.profiles.cooler,
        }
    }

    pub fn load(sys: &impl Sys) -> io::Result<Self> {
        let Some(bytes) = optional(sys.read_bytes(FILE))? else { return Ok(Self::default()) };
        let patch: Value = serde_json::from_slice(&bytes)
            .map_err(|err| invalid(format!("无法读取配置：{err}")))?;
        let mut full = json!(Self::default());
        overlay(&mut full, patch);
        Self::decode(full)
    }

    pub fn save(&self, sys: &impl Sys) -> io::Result<()> {
        let mut bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        bytes.push(b'\n');
        atomic(sys, FILE, &bytes, true)
    }

    pub fn set(&self, assignments: &[&str]) -> io::Result<Self> {
        if assignments.is_empty() {
            return Err(invalid("至少需要一个 键=值 参数"));
        }
        let mut value = json!(self);
        for assignment in assignments {
            let (path, raw) = assignment.split_once('=')
                .ok_or_else(|| invalid(format!("配置项需要 键=值 格式：{assignment}")))?;
            let mut field = &mut value;
            for part in path.split('.') {
                field = field.get_mut(part).ok_or_else(|| invalid(format!("未知配置项：{path}")))?;
            }
            let bad = || invalid(format!("配置值无效：{path}"));
            *field = match &*field {
                Value::Array(_) if path == "game_apps" => {
                    let apps = if raw.is_empty() { Vec::new() } else { raw.split(',').collect::<Vec<_>>() };
                    validate_apps(&apps)?;
                    json!(apps)
                }
                Value::String(_) => match (path, raw) {
                    ("mode", "aggressive" | "smart" | "balanced" | "stock") | ("cooler", "on" | "off" | "auto") => json!(raw),
                    _ => return Err(bad()),
                },
                Value::Bool(_) => match raw {
                    "1" | "true" => json!(true),
                    "0" | "false" => json!(false),
                    _ => return Err(bad()),
                },
                Value::Number(n) if n.is_f64() => {
                    let number = raw.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(bad)?;
                    json!(number)
                }
                Value::Number(_) if path != "v" => {
                    let number = raw.parse::<i64>().map_err(|_| bad())?;
                    json!(number.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
                }
                _ => return Err(invalid(format!("配置项不可直接设定：{path}"))),
            };
        }
        Self::decode(value)
    }

    fn decode(value: Value) -> io::Result<Self> {
        let mut cfg: Self = serde_json::from_value(value)
            .map_err(|err| invalid(format!("配置格式无效：{err}")))?;
        if cfg.v != 2 {
            return Err(invalid("配置版本必须为 2"));
        }
        validate_apps(&cfg.game_apps)?;
        for profile in [
            &mut cfg.profiles.screen_off, &mut cfg.profiles.screen_on,
            &mut cfg.profiles.game, &mut cfg.profiles.cooler,
        ] {
            profile.batt = profile.batt.clamp(BATT[0], BATT[1]);
            profile.skin = profile.skin.clamp(SKIN[0], SKIN[1]);
            profile.conn = profile.conn.clamp(CONN[0], CONN[1]);
            profile.chg = profile.chg.clamp(CHG[0], CHG[1]);
            profile.max_ma = profile.max_ma.clamp(MAX_MA[0], MAX_MA[1]);
        }
        cfg.hard.batt = cfg.hard.batt.clamp(HARD_BATT[0], HARD_BATT[1]);
        cfg.hard.skin = cfg.hard.skin.clamp(HARD_SKIN[0], HARD_SKIN[1]);
        cfg.hard.conn = cfg.hard.conn.clamp(HARD_CONN[0], HARD_CONN[1]);
        cfg.hard.chg = cfg.hard.chg.clamp(HARD_CHG[0], HARD_CHG[1]);
        cfg.soc_taper.start = cfg.soc_taper.start.clamp(TAPER_START[0], TAPER_START[1]);
        cfg.soc_taper.delta_c = cfg.soc_taper.delta_c.clamp(TAPER_DELTA[0], TAPER_DELTA[1]);
        cfg.bypass.soc_min = cfg.bypass.soc_min.clamp(BYPASS_SOC[0], BYPASS_SOC[1]);
        Ok(cfg)
    }
}

fn validate_apps(apps: &[impl AsRef<str>]) -> io::Result<()> {
    if apps.len() > 64 || !apps.iter().all(|app| package_like(app.as_ref())) {
        Err(invalid("游戏应用最多 64 个，包名只能含英文字母、数字、下划线和点"))
    } else {
        Ok(())
    }
}

fn overlay(defaults: &mut Value, patch: Value) {
    match patch {
        Value::Object(fields) => {
            if let Some(base) = defaults.as_object_mut() {
                for (key, value) in fields {
                    overlay(base.entry(key).or_insert(Value::Null), value);
                }
            } else {
                *defaults = Value::Object(fields);
            }
        }
        value => *defaults = value,
    }
}

pub fn limits() -> Value {
    json!({
        "profiles": {"batt": BATT, "skin": SKIN, "conn": CONN, "chg": CHG, "max_ma": MAX_MA},
        "hard": {"batt": HARD_BATT, "skin": HARD_SKIN, "conn": HARD_CONN, "chg": HARD_CHG},
        "soc_taper": {"start": TAPER_START, "delta_c": TAPER_DELTA},
        "bypass": {"soc_min": BYPASS_SOC}
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;

    #[test]
    fn dotted_updates_and_clamps() {
        let cfg = Config::default().set(&[
            "profiles.screen_on.batt=40.5", "profiles.game.max_ma=-9",
            "hard.conn=100", "hard.chg=30", "game_apps=a,b.com_1",
            "bypass.enabled=1", "bypass.only_game=false", "bypass.soc_min=99",
            "cooler=on", "mode=balanced",
        ]).unwrap();
        assert_eq!(cfg.profile(SceneId::ScreenOn).batt, 40.5);
        assert_eq!(cfg.profile(SceneId::Game).max_ma, 1000);
        assert_eq!(cfg.hard.conn, 52.0);
        assert_eq!(cfg.hard.chg, 45.0);
        assert_eq!(cfg.game_apps, ["a", "b.com_1"]);
        assert!(cfg.bypass.enabled && !cfg.bypass.only_game);
        assert_eq!(cfg.bypass.soc_min, 80);
        assert_eq!(cfg.cooler, Cooler::On);
        assert_eq!(cfg.mode, Mode::Balanced);
    }

    #[test]
    fn rejects_invalid_updates_and_unknown_keys() {
        let cfg = Config::default();
        for input in [
            "bad=1", "profiles.game.bogus=5", "profiles.game=1", "v=3",
            "mode=boost", "bypass.enabled=yes", "hard.batt=NaN", "game_apps=com.test,foo/bar",
        ] {
            assert!(cfg.set(&["mode=stock", input]).is_err(), "{input}");
        }
        assert!(cfg.set(&[&format!("game_apps={}", ["a"; 65].join(","))]).is_err());
        assert!(cfg.set(&["game_apps="]).unwrap().game_apps.is_empty());
        assert_eq!(cfg.mode, Mode::Smart);
    }

    #[test]
    fn partial_file_inherits_scene_defaults_and_saves_atomically() {
        let sys = FakeSys::default();
        sys.put(FILE, br#"{"profiles":{"game":{"skin":39.5}}}"#);
        let cfg = Config::load(&sys).unwrap();
        let game = cfg.profile(SceneId::Game);
        assert_eq!((game.batt, game.skin, game.max_ma), (38.0, 39.5, 8000));
        cfg.save(&sys).unwrap();
        assert_eq!(Config::load(&sys).unwrap().profile(SceneId::Game).skin, 39.5);
        sys.put(FILE, br#"{"bypass":{"unknown":true}}"#);
        assert!(Config::load(&sys).is_err());
    }
}
