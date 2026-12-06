// SPDX-License-Identifier: GPL-2.0-only
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::sys::{atomic, decimal, invalid, optional, Sys};

pub const FILE: &str = "/data/adb/ouc/config.json";
// v0.1 boost settings (key=value). Read once for migration, never written.
pub const LEGACY: &str = "/data/adb/ouc/config";
const VERSION: u32 = 3;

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
// KPM caps (kpm/ouc-control.h, docs/13 §2.1); the KPM clamps again.
const PD_IN: [i32; 2] = [500, 3000];
const QC2_IN: [i32; 2] = [500, 2000];
const QC3_IN: [i32; 2] = [500, 2000];
const CHG_MA: [i32; 2] = [500, 4000];
// QC2's 9 V step is an 18 W (2 A) design; the default stays below it.
const QC2_IN_DEFAULT: i32 = 1800;
// QC3 class B assist (docs/13 §2.2): VBUS ceiling tiers and the charger-side
// current cap. The 22 W power cap is fixed (boost::QC3B_PMAX_MW).
const QC3B_VMAX: [i32; 3] = [8500, 9000, 9500];
const QC3B_IBUS: [i32; 2] = [1000, 2500];
// v0.3 caps of pd_in, pd_chg, qc2_in, qc2_chg. v0.3 saved every boost field,
// so a value at its cap there meant "as high as allowed".
const V03_CAPS: [i32; 4] = [2000, 3600, 1600, 3600];
// Charge session log size cap (MiB).
const LOG_MB: [i32; 2] = [64, 4096];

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

// KPM lease values: Buck per-type defaults, raised only for these protocols.
// qc3b*: the QC3 class B assist lease (charge pump, absolute VBUS steps).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Boost {
    pub enabled: bool,
    pub pd: bool,
    pub qc2: bool,
    pub qc3: bool,
    pub pd_in_ma: i32,
    pub pd_chg_ma: i32,
    pub qc2_in_ma: i32,
    pub qc2_chg_ma: i32,
    pub qc3_in_ma: i32,
    pub qc3b: bool,
    pub qc3b_vmax_mv: i32,
    pub qc3b_ibus_ma: i32,
}

impl Boost {
    // A value left at its v0.3 cap takes the 0.4 default; a lower one was the
    // user's choice and stays. True if anything changed.
    fn lift_v03_caps(&mut self) -> bool {
        let defaults = Config::default().boost;
        let new = [defaults.pd_in_ma, defaults.pd_chg_ma, defaults.qc2_in_ma, defaults.qc2_chg_ma];
        let fields = [&mut self.pd_in_ma, &mut self.pd_chg_ma, &mut self.qc2_in_ma, &mut self.qc2_chg_ma];
        let mut lifted = false;
        for ((value, cap), default) in fields.into_iter().zip(V03_CAPS).zip(new) {
            if *value == cap {
                *value = default;
                lifted = true;
            }
        }
        lifted
    }
}

// Charge session log (charge_log.rs): every plug-in recorded, the files kept
// under max_mb in total. A file without the key takes the defaults through
// the overlay in load_origin.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Log {
    pub enabled: bool,
    pub max_mb: i32,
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
    pub boost: Boost,
    pub log: Log,
}

// Where a loaded config came from. Upgraded, Migrated and Lifted are not yet
// on disk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Current,
    Default,
    Upgraded,
    Migrated,
    // A v3 file from v0.3 with boost values at the old caps, raised to the
    // 0.4 defaults.
    Lifted,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            v: VERSION,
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
            boost: Boost {
                enabled: false, pd: true, qc2: true, qc3: true,
                pd_in_ma: PD_IN[1], pd_chg_ma: CHG_MA[1], qc2_in_ma: QC2_IN_DEFAULT, qc2_chg_ma: CHG_MA[1],
                qc3_in_ma: QC3_IN[1],
                // Off by default: down requests never move VBUS, so a raise cannot be
                // undone (docs/13 §5.4); only the KPM 0.2.4 safe exit (leaving the
                // charge pump) ends it, and oucd requires that build. A file without
                // the key takes this default through the overlay in load_origin.
                qc3b: false,
                // Stock records 2·VBAT + 300 mV on QC3 B (9.1 V at 4.41 V), so 9.0 V
                // would stop the assist from stepping above VBAT 4.35 V; 9.5 V is stock's
                // own QC adapter maximum.
                qc3b_vmax_mv: QC3B_VMAX[2], qc3b_ibus_ma: QC3B_IBUS[1],
            },
            log: Log { enabled: true, max_mb: 2048 },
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
        Self::load_origin(sys).map(|(cfg, _)| cfg)
    }

    // A v2 file gains the boost defaults. A v3 file written by v0.3 (its boost
    // has no qc3b key) gains the qc3b defaults and, once, the 0.4 caps for
    // values left at the v0.3 caps; it stays v3. A missing or v2 file also
    // takes the v0.1 boost settings, once. The daemon saves these results.
    pub fn load_origin(sys: &impl Sys) -> io::Result<(Self, Origin)> {
        let file = optional(sys.read_bytes(FILE))?;
        let mut full = json!(Self::default());
        let mut from_v03 = false;
        if let Some(bytes) = &file {
            let patch: Value = serde_json::from_slice(bytes)
                .map_err(|err| invalid(format!("无法读取配置：{err}")))?;
            from_v03 = patch.get("boost").map_or(true, |boost| boost.get("qc3b").is_none());
            overlay(&mut full, patch);
        }
        let mut cfg = Self::decode(full)?;
        if file.is_some() && cfg.v == VERSION {
            let lifted = from_v03 && cfg.boost.lift_v03_caps();
            return Ok((cfg, if lifted { Origin::Lifted } else { Origin::Current }));
        }
        cfg.v = VERSION;
        let origin = match Legacy::read(sys) {
            Some(legacy) => {
                legacy.apply(&mut cfg.boost);
                Origin::Migrated
            }
            None if file.is_some() => Origin::Upgraded,
            None => Origin::Default,
        };
        Ok((cfg, origin))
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
                    ("mode", "aggressive" | "smart" | "balanced" | "stock")
                    | ("cooler", "on" | "off" | "auto") => json!(raw),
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
        if !matches!(cfg.v, 2 | VERSION) {
            return Err(invalid("配置版本必须为 2 或 3"));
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
        let boost = &mut cfg.boost;
        boost.pd_in_ma = boost.pd_in_ma.clamp(PD_IN[0], PD_IN[1]);
        boost.pd_chg_ma = boost.pd_chg_ma.clamp(CHG_MA[0], CHG_MA[1]);
        boost.qc2_in_ma = boost.qc2_in_ma.clamp(QC2_IN[0], QC2_IN[1]);
        boost.qc2_chg_ma = boost.qc2_chg_ma.clamp(CHG_MA[0], CHG_MA[1]);
        boost.qc3_in_ma = boost.qc3_in_ma.clamp(QC3_IN[0], QC3_IN[1]);
        boost.qc3b_vmax_mv = nearest_tier(boost.qc3b_vmax_mv);
        boost.qc3b_ibus_ma = boost.qc3b_ibus_ma.clamp(QC3B_IBUS[0], QC3B_IBUS[1]);
        cfg.log.max_mb = cfg.log.max_mb.clamp(LOG_MB[0], LOG_MB[1]);
        Ok(cfg)
    }
}

// Snaps to the closest VBUS tier; a value halfway between takes the lower.
fn nearest_tier(mv: i32) -> i32 {
    QC3B_VMAX.into_iter().min_by_key(|tier| (i64::from(*tier) - i64::from(mv)).abs()).unwrap_or(QC3B_VMAX[1])
}

// The v0.1 file, parsed with the v0.1 rules: any bad line made the whole
// file invalid (boost off), so an invalid file migrates nothing.
struct Legacy {
    enabled: bool,
    pd: bool,
    qc2: bool,
    qc3: bool,
    mid: bool,
    cap: Option<i32>,
}

impl Legacy {
    fn read(sys: &impl Sys) -> Option<Self> {
        let text = sys.read(LEGACY)?;
        let mut seen = Vec::new();
        let (mut auto, mut persist) = (false, false);
        let mut legacy = Self { enabled: false, pd: true, qc2: true, qc3: true, mid: false, cap: None };
        for line in text.lines() {
            let (key, value) = line.split_once('=')?;
            if seen.contains(&key) {
                return None;
            }
            seen.push(key);
            let flag = || match value {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            };
            match key {
                "mode" => auto = match value {
                    "auto" => true,
                    "off" => false,
                    _ => return None,
                },
                "persist" => persist = flag()?,
                "pd" => legacy.pd = flag()?,
                "qc2" => legacy.qc2 = flag()?,
                "qc3" => legacy.qc3 = flag()?,
                "tier_max" => legacy.mid = match value {
                    "1" => true,
                    "2" => false,
                    _ => return None,
                },
                "cap_in_ma" if value == "none" => legacy.cap = None,
                "cap_in_ma" => legacy.cap = Some(decimal(value).filter(|ma| (500..=2000).contains(ma))? as i32),
                _ => return None,
            }
        }
        legacy.enabled = auto && persist;
        Some(legacy)
    }

    fn apply(&self, boost: &mut Boost) {
        boost.enabled = self.enabled;
        boost.pd = self.pd;
        boost.qc2 = self.qc2;
        boost.qc3 = self.qc3;
        if self.mid {
            (boost.pd_in_ma, boost.pd_chg_ma, boost.qc2_in_ma, boost.qc2_chg_ma, boost.qc3_in_ma) =
                (1800, 3300, 1400, 3300, 1800);
        }
        if let Some(cap) = self.cap {
            for ma in [&mut boost.pd_in_ma, &mut boost.qc2_in_ma, &mut boost.qc3_in_ma] {
                *ma = (*ma).min(cap);
            }
        }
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
        "bypass": {"soc_min": BYPASS_SOC},
        "boost": {
            "pd_in_ma": PD_IN, "pd_chg_ma": CHG_MA, "qc2_in_ma": QC2_IN, "qc2_chg_ma": CHG_MA,
            "qc3_in_ma": QC3_IN, "qc3b_vmax_mv": QC3B_VMAX, "qc3b_ibus_ma": QC3B_IBUS
        },
        "log": {"max_mb": LOG_MB}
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
            "boost.bogus=1", "boost=1", "boost.enabled=on", "boost.pd_in_ma=1.5e3x",
            "boost.qc3b=2", "boost.qc3b_vmax_mv=9.5", "boost.qc3b_vmax_mv=9000mv", "boost.qc3b_ibus_ma=",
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
        sys.put(FILE, br#"{"boost":{"unknown":true}}"#);
        assert!(Config::load(&sys).is_err());
        sys.put(FILE, br#"{"v":4}"#);
        assert!(Config::load(&sys).is_err());
    }

    #[test]
    fn aggressive_mode_and_boost_values_clamp_to_kpm_caps() {
        let cfg = Config::default().set(&[
            "mode=aggressive", "boost.enabled=1", "boost.qc2=0", "boost.pd_in_ma=5000",
            "boost.pd_chg_ma=100", "boost.qc2_in_ma=2001", "boost.qc2_chg_ma=4001", "boost.qc3_in_ma=1900",
        ]).unwrap();
        assert_eq!(cfg.mode, Mode::Aggressive);
        let b = &cfg.boost;
        assert!(b.enabled && b.pd && !b.qc2 && b.qc3);
        assert_eq!((b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma, b.qc3_in_ma), (3000, 500, 2000, 4000, 1900));
        assert_eq!(json!(cfg)["mode"], "aggressive");
        let raised = Config::default().set(&["boost.pd_in_ma=2999", "boost.qc2_chg_ma=3601"]).unwrap().boost;
        assert_eq!((raised.pd_in_ma, raised.qc2_chg_ma), (2999, 3601));
        let d = Config::default().boost;
        assert!(!d.enabled && d.pd && d.qc2 && d.qc3 && !d.qc3b);
        assert_eq!((d.pd_in_ma, d.pd_chg_ma, d.qc2_in_ma, d.qc2_chg_ma, d.qc3_in_ma), (3000, 4000, 1800, 4000, 2000));
        assert_eq!((d.qc3b_vmax_mv, d.qc3b_ibus_ma), (9500, 2500));
        assert_eq!(limits()["boost"], json!({
            "pd_in_ma": [500, 3000], "pd_chg_ma": [500, 4000], "qc2_in_ma": [500, 2000],
            "qc2_chg_ma": [500, 4000], "qc3_in_ma": [500, 2000],
            "qc3b_vmax_mv": [8500, 9000, 9500], "qc3b_ibus_ma": [1000, 2500]
        }));
    }

    #[test]
    fn qc3b_settings_snap_to_a_voltage_tier_and_clamp_the_current() {
        let cfg = Config::default().set(&["boost.qc3b=0", "boost.qc3b_vmax_mv=9500", "boost.qc3b_ibus_ma=1500"]).unwrap();
        assert_eq!((cfg.boost.qc3b, cfg.boost.qc3b_vmax_mv, cfg.boost.qc3b_ibus_ma), (false, 9500, 1500));
        assert!(cfg.set(&["boost.qc3b=true"]).unwrap().boost.qc3b);
        for (raw, tier) in [
            ("8500", 8500), ("9000", 9000), ("9500", 9500), ("8749", 8500), ("8750", 8500), ("8751", 9000),
            ("9250", 9000), ("9251", 9500), ("0", 8500), ("-1", 8500), ("12000", 9500), ("99999999999", 9500),
            ("-99999999999", 8500),
        ] {
            let cfg = Config::default().set(&[&format!("boost.qc3b_vmax_mv={raw}")]).unwrap();
            assert_eq!(cfg.boost.qc3b_vmax_mv, tier, "{raw}");
        }
        for (raw, ma) in [("999", 1000), ("1000", 1000), ("2300", 2300), ("2500", 2500), ("2501", 2500), ("-5", 1000)] {
            let cfg = Config::default().set(&[&format!("boost.qc3b_ibus_ma={raw}")]).unwrap();
            assert_eq!(cfg.boost.qc3b_ibus_ma, ma, "{raw}");
        }
    }

    // As v0.3 saved it: every v0.3 boost field, no qc3b key.
    fn v03_file(pd_in: i32) -> String {
        format!(r#"{{"v":3,"mode":"aggressive","boost":{{"enabled":true,"pd":true,"qc2":false,"qc3":true,
            "pd_in_ma":{pd_in},"pd_chg_ma":3600,"qc2_in_ma":1600,"qc2_chg_ma":3600,"qc3_in_ma":2000}}}}"#)
    }

    #[test]
    fn v03_file_at_the_old_caps_takes_the_new_defaults_once() {
        let sys = FakeSys::default();
        sys.put(FILE, v03_file(2000));
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Lifted);
        let b = &cfg.boost;
        assert_eq!((b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma, b.qc3_in_ma), (3000, 4000, 1800, 4000, 2000));
        // Everything else is kept; the qc3b fields take their defaults.
        assert_eq!((cfg.mode, b.enabled, b.pd, b.qc2, b.qc3), (Mode::Aggressive, true, true, false, true));
        assert_eq!((b.qc3b, b.qc3b_vmax_mv, b.qc3b_ibus_ma), (false, 9500, 2500));
        // Saved with the qc3b fields it is a 0.4 file: no second lift.
        cfg.save(&sys).unwrap();
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!((origin, cfg.boost.pd_in_ma, cfg.boost.qc2_in_ma), (Origin::Current, 3000, 1800));
    }

    #[test]
    fn v03_values_below_the_old_caps_are_kept() {
        let sys = FakeSys::default();
        sys.put(FILE, v03_file(1500));
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Lifted);
        let b = &cfg.boost;
        assert_eq!((b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma), (1500, 4000, 1800, 4000));
        // Nothing at a cap: nothing to lift, nothing to save.
        sys.put(FILE, br#"{"v":3,"boost":{"pd_in_ma":1500,"pd_chg_ma":3000,"qc2_in_ma":1200,"qc2_chg_ma":3599}}"#);
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Current);
        let b = &cfg.boost;
        assert_eq!((b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma), (1500, 3000, 1200, 3599));
    }

    #[test]
    fn a_04_file_at_the_old_cap_values_stays() {
        let sys = FakeSys::default();
        let saved = Config::default()
            .set(&["boost.pd_in_ma=2000", "boost.pd_chg_ma=3600", "boost.qc2_in_ma=1600", "boost.qc2_chg_ma=3600"])
            .unwrap();
        saved.save(&sys).unwrap();
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Current);
        let b = &cfg.boost;
        assert_eq!((b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma), (2000, 3600, 1600, 3600));
        sys.put(FILE, br#"{"v":3,"boost":{"qc3b":false,"pd_in_ma":2000,"qc3b_vmax_mv":9100,"qc3b_ibus_ma":3000}}"#);
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        let b = &cfg.boost;
        assert_eq!((origin, b.pd_in_ma, b.qc3b, b.qc3b_vmax_mv, b.qc3b_ibus_ma), (Origin::Current, 2000, false, 9000, 2500));
        sys.put(FILE, br#"{"v":3,"boost":{"qc3b":"yes"}}"#);
        assert!(Config::load(&sys).is_err());
    }

    #[test]
    fn qc3b_is_off_unless_the_file_turns_it_on() {
        let sys = FakeSys::default();
        assert!(!Config::load(&sys).unwrap().boost.qc3b);
        // No qc3b key: the default, whatever else the file sets.
        for text in [r#"{"v":3}"#, r#"{"v":3,"boost":{"enabled":true,"qc3b_vmax_mv":9000}}"#, r#"{"v":2}"#] {
            sys.put(FILE, text);
            assert!(!Config::load(&sys).unwrap().boost.qc3b, "{text}");
        }
        sys.put(FILE, br#"{"v":3,"boost":{"enabled":true,"qc3b":true}}"#);
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!((origin, cfg.boost.qc3b), (Origin::Current, true));
        cfg.save(&sys).unwrap();
        assert!(Config::load(&sys).unwrap().boost.qc3b);
    }

    #[test]
    fn log_settings_default_clamp_and_fill_in_for_older_files() {
        let d = Config::default().log;
        assert!(d.enabled);
        assert_eq!(d.max_mb, 2048);
        assert_eq!(limits()["log"], json!({"max_mb": [64, 4096]}));
        for (raw, mb) in [("63", 64), ("64", 64), ("1024", 1024), ("4096", 4096), ("4097", 4096), ("-1", 64)] {
            let cfg = Config::default().set(&[&format!("log.max_mb={raw}")]).unwrap();
            assert_eq!(cfg.log.max_mb, mb, "{raw}");
        }
        assert!(!Config::default().set(&["log.enabled=0"]).unwrap().log.enabled);
        for input in ["log.enabled=maybe", "log.max_mb=1.5", "log.bogus=1", "log=1"] {
            assert!(Config::default().set(&[input]).is_err(), "{input}");
        }
        let sys = FakeSys::default();
        // A v3 file from before the log: defaults, nothing to save.
        sys.put(FILE, br#"{"v":3,"mode":"balanced","boost":{"qc3b":false}}"#);
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!((origin, cfg.log.enabled, cfg.log.max_mb), (Origin::Current, true, 2048));
        sys.put(FILE, br#"{"v":3,"boost":{"qc3b":false},"log":{"enabled":false,"max_mb":99999}}"#);
        let cfg = Config::load(&sys).unwrap();
        assert_eq!((cfg.log.enabled, cfg.log.max_mb), (false, 4096));
        cfg.save(&sys).unwrap();
        let saved: Value = serde_json::from_slice(&sys.read_bytes(FILE).unwrap()).unwrap();
        assert_eq!(saved["log"], json!({"enabled": false, "max_mb": 4096}));
        sys.put(FILE, br#"{"v":3,"log":{"enabled":true,"keep":1}}"#);
        assert!(Config::load(&sys).is_err());
    }

    #[test]
    fn v2_file_loads_with_boost_defaults_and_saves_as_v3() {
        let sys = FakeSys::default();
        sys.put(FILE, br#"{"v":2,"mode":"balanced","cooler":"off"}"#);
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!((origin, cfg.mode, cfg.cooler, cfg.boost.enabled), (Origin::Upgraded, Mode::Balanced, Cooler::Off, false));
        cfg.save(&sys).unwrap();
        let saved: Value = serde_json::from_slice(&sys.read_bytes(FILE).unwrap()).unwrap();
        assert_eq!((saved["v"].as_u64(), saved["boost"]["pd_in_ma"].as_u64()), (Some(3), Some(3000)));
        assert_eq!((&saved["boost"]["qc3b"], &saved["boost"]["qc3b_vmax_mv"]), (&json!(false), &json!(9500)));
        assert_eq!(Config::load_origin(&sys).unwrap().1, Origin::Current);
        assert_eq!(Config::load_origin(&FakeSys::default()).unwrap().1, Origin::Default);
    }

    #[test]
    fn migrates_v01_boost_settings_once_and_keeps_the_old_file() {
        let sys = FakeSys::default();
        sys.put(LEGACY, "mode=auto\npersist=1\npd=1\nqc2=0\nqc3=1\ntier_max=1\ncap_in_ma=1500\n");
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Migrated);
        let b = &cfg.boost;
        assert!(b.enabled && b.pd && !b.qc2 && b.qc3);
        assert_eq!((b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma, b.qc3_in_ma), (1500, 3300, 1400, 3300, 1500));
        // v0.1 had no QC3 class B assist: the 0.4 defaults apply.
        assert_eq!((b.qc3b, b.qc3b_vmax_mv, b.qc3b_ibus_ma), (false, 9500, 2500));
        cfg.save(&sys).unwrap();
        assert!(sys.exists(LEGACY));
        // Saved as v3: the old file no longer applies, even after a reset.
        sys.put(FILE, br#"{"v":3,"boost":{"enabled":false}}"#);
        assert_eq!(Config::load_origin(&sys).unwrap().1, Origin::Current);
        assert!(!Config::load(&sys).unwrap().boost.enabled);

        // A v2 file takes the old boost settings too; full tier ("protocol
        // maximum" in v0.1) keeps the defaults, which are the 0.4 maxima
        // except QC2 input (1800 of 2000).
        sys.put(FILE, br#"{"v":2}"#);
        sys.put(LEGACY, "mode=auto\npersist=1\ntier_max=2\ncap_in_ma=none");
        let (cfg, origin) = Config::load_origin(&sys).unwrap();
        assert_eq!(origin, Origin::Migrated);
        let b = &cfg.boost;
        assert_eq!((b.enabled, b.pd_in_ma, b.pd_chg_ma, b.qc2_in_ma, b.qc2_chg_ma, b.qc3_in_ma), (true, 3000, 4000, 1800, 4000, 2000));
        // The v0.1 input cap (500-2000) still lowers all three inputs.
        sys.put(LEGACY, "mode=auto\npersist=1\ntier_max=2\ncap_in_ma=2000");
        let b = Config::load(&sys).unwrap().boost;
        assert_eq!((b.pd_in_ma, b.qc2_in_ma, b.qc3_in_ma, b.pd_chg_ma), (2000, 1800, 2000, 4000));
        for text in ["mode=auto\npersist=0", "mode=off\npersist=1"] {
            sys.put(LEGACY, text);
            assert!(!Config::load(&sys).unwrap().boost.enabled, "{text}");
        }
        // Invalid by the v0.1 rules: nothing migrates.
        for text in ["mode=auto\nmode=auto\npersist=1", "mode=auto\npersist=1\ncap_in_ma=01500",
            "mode=auto\npersist=1\ncap_in_ma=2001", "mode=auto\npersist=1\nbogus=1", "mode=auto\npersist=1\n\n"] {
            sys.put(LEGACY, text);
            let (cfg, origin) = Config::load_origin(&sys).unwrap();
            assert_eq!((origin, cfg.boost.enabled), (Origin::Upgraded, false), "{text:?}");
        }
    }
}
