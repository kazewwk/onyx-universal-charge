// SPDX-License-Identifier: GPL-2.0-only
use std::io;

use crate::charger::Path;
use crate::controller::Vote;
use crate::sys::{optional, Mutation, Sys, ENABLE, ENABLE_REAL, ICHG, ICHG_REAL};

const QUICK_RELEASE: u32 = 22000;
// The highest Buck vote (the allowlist cap, the stock Buck default).
const BUCK_CEILING_MA: u32 = 4000;
const HEARTBEAT_S: f64 = 30.0;

fn send(sys: &impl Sys, alias: &str, resolved: &str, value: &str) -> io::Result<()> {
    match sys.mutate(alias, Mutation::Vote(value)) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => sys.mutate(resolved, Mutation::Vote(value)),
        result => result,
    }
}

fn current_vote(sys: &impl Sys, path: Path, ma: u32) -> io::Result<()> {
    let value = match path {
        Path::Buck => format!("ouc buck {ma}"),
        Path::Cp => format!("ouc quick {ma}#{ma}"),
        Path::None => return Ok(()),
    };
    let result = send(sys, ICHG, ICHG_REAL, &value);
    if ma == neutral(path) { optional(result).map(|_| ()) } else { result }
}

fn charging(sys: &impl Sys, enabled: bool) -> io::Result<()> {
    let value = if enabled { "ouc all 1" } else { "ouc all 0" };
    let result = send(sys, ENABLE, ENABLE_REAL, value);
    if enabled { optional(result).map(|_| ()) } else { result }
}

fn neutral(path: Path) -> u32 {
    if path == Path::Cp { QUICK_RELEASE } else { 0 }
}

pub fn bypass_supported(sys: &impl Sys) -> bool {
    sys.exists(ENABLE) || sys.exists(ENABLE_REAL)
}

pub fn release(sys: &impl Sys) -> io::Result<()> {
    let buck = current_vote(sys, Path::Buck, 0);
    let quick = current_vote(sys, Path::Cp, QUICK_RELEASE);
    let enable = charging(sys, true);
    buck.and(quick).and(enable)
}

#[derive(Clone, Copy)]
struct Written {
    ma: u32,
    sent: f64,
    changed: f64,
}

#[derive(Default)]
pub struct Actuator {
    buck: Option<Written>,
    cp: Option<Written>,
    enabled: Option<(bool, f64)>,
    last_route: Option<(bool, Path)>,
    last_change: Option<f64>,
}

impl Actuator {
    pub fn apply(
        &mut self, sys: &impl Sys, vote: Vote, route: (bool, Path), force: bool, now: f64,
    ) -> io::Result<()> {
        let force = force || self.last_route != Some(route);
        let bypass = vote == Vote::Bypass;
        if bypass {
            // Keep the existing current limit if the disable vote fails.
            self.enable(sys, false, force, now)?;
        }

        let (buck, cp) = match vote {
            Vote::Limit(Path::Buck, ma) => (ma, QUICK_RELEASE),
            // Charge-pump protocols charge through the Buck before the pump
            // starts and after it stops: cap that phase too, while the limit
            // is below the Buck ceiling (at or above it the Buck vote is moot).
            Vote::Limit(Path::Cp, ma) => (if ma < BUCK_CEILING_MA { ma } else { 0 }, ma),
            _ => (0, QUICK_RELEASE),
        };
        let mut write = |path, ma| self.write_path(sys, path, ma, force, now);
        // Release the old path before voting on the new one.
        let (first, second) = match route.1 {
            Path::Buck => (write(Path::Cp, cp), write(Path::Buck, buck)),
            _ => (write(Path::Buck, buck), write(Path::Cp, cp)),
        };
        // Apply the current limit before re-enabling charging after bypass.
        let enable = if bypass { Ok(()) } else { self.enable(sys, true, force, now) };
        let result = first.and(second).and(enable);
        self.last_route = Some(route);
        result
    }

    pub fn applied_ma(&self, path: Path) -> Option<u32> {
        let slot = match path {
            Path::Buck => self.buck,
            Path::Cp => self.cp,
            Path::None => None,
        }?;
        (slot.ma != neutral(path)).then_some(slot.ma)
    }

    pub fn bypass_active(&self) -> bool {
        self.enabled.is_some_and(|(enabled, _)| !enabled)
    }

    pub fn since_change(&self, now: f64) -> Option<u64> {
        self.last_change.map(|last| (now - last).max(0.0) as u64)
    }

    fn enable(&mut self, sys: &impl Sys, wanted: bool, force: bool, now: f64) -> io::Result<()> {
        let changed = self.enabled.map_or(true, |(old, _)| old != wanted);
        if changed || force || self.enabled.is_some_and(|(_, sent)| now - sent >= HEARTBEAT_S) {
            if let Err(err) = charging(sys, wanted) {
                if let Some((_, sent)) = self.enabled.as_mut() {
                    *sent = f64::NEG_INFINITY;
                }
                return Err(err);
            }
            self.enabled = Some((wanted, now));
            if changed {
                self.last_change = Some(now);
            }
        }
        Ok(())
    }

    fn write_path(&mut self, sys: &impl Sys, path: Path, target: u32, force: bool, now: f64) -> io::Result<()> {
        let slot = if path == Path::Cp { &mut self.cp } else { &mut self.buck };
        let Some(value) = due(*slot, target, neutral(path), force, now) else { return Ok(()) };
        if let Err(err) = current_vote(sys, path, value) {
            if let Some(previous) = slot.as_mut() {
                previous.sent = f64::NEG_INFINITY;
            }
            return Err(err);
        }
        let changed = slot.map_or(true, |previous| previous.ma != value);
        let changed_at = if changed { now } else { slot.map_or(now, |previous| previous.changed) };
        *slot = Some(Written { ma: value, sent: now, changed: changed_at });
        if changed {
            self.last_change = Some(now);
        }
        Ok(())
    }
}

fn due(old: Option<Written>, target: u32, neutral: u32, force: bool, now: f64) -> Option<u32> {
    let Some(old) = old else { return Some(target) };
    if force || (target != old.ma && (target == neutral || old.ma == neutral)) {
        return Some(target);
    }
    let heartbeat = now - old.sent >= HEARTBEAT_S;
    if target > old.ma {
        // Quantization can bunch several PI steps together. Cap each actual rise,
        // with at least five seconds between increases on the same path.
        if now - old.changed >= 5.0 && (target - old.ma >= 200 || heartbeat) {
            return Some(target.min(old.ma + 300));
        }
    } else if old.ma - target >= 100 || heartbeat {
        return Some(target);
    }
    heartbeat.then_some(old.ma)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeSys;

    #[test]
    fn release_uses_only_the_three_neutral_votes() {
        let sys = FakeSys::default();
        release(&sys).unwrap();
        let writes = sys.votes.borrow();
        let values: Vec<_> = writes.iter().map(|(_, vote)| vote.as_str()).collect();
        assert_eq!(values, ["ouc buck 0", "ouc quick 22000#22000", "ouc all 1"]);
    }

    #[test]
    fn quantization_heartbeat_and_path_change() {
        let sys = FakeSys::default();
        let mut actuator = Actuator::default();
        let cp = (true, Path::Cp);
        actuator.apply(&sys, Vote::Limit(Path::Cp, 5000), cp, false, 0.0).unwrap();
        sys.votes.borrow_mut().clear();
        actuator.apply(&sys, Vote::Limit(Path::Cp, 5199), cp, false, 5.0).unwrap();
        assert!(sys.votes.borrow().is_empty());
        actuator.apply(&sys, Vote::Limit(Path::Cp, 5200), cp, false, 6.0).unwrap();
        assert_eq!(actuator.applied_ma(Path::Cp), Some(5200));
        actuator.apply(&sys, Vote::Limit(Path::Cp, 5500), cp, false, 7.0).unwrap();
        assert_eq!(actuator.applied_ma(Path::Cp), Some(5200));
        actuator.apply(&sys, Vote::Limit(Path::Cp, 5100), cp, false, 8.0).unwrap();
        assert_eq!(actuator.applied_ma(Path::Cp), Some(5100));
        let count = sys.votes.borrow().len();
        actuator.apply(&sys, Vote::Limit(Path::Cp, 5100), cp, false, 38.0).unwrap();
        assert!(sys.votes.borrow().len() > count);
        sys.votes.borrow_mut().clear();
        actuator.apply(&sys, Vote::Limit(Path::Buck, 1500), (true, Path::Buck), false, 39.0).unwrap();
        let votes = sys.votes.borrow();
        assert_eq!(votes[0].1, "ouc quick 22000#22000");
        assert_eq!(votes[1].1, "ouc buck 1500");
    }

    fn drained(sys: &FakeSys) -> Vec<String> {
        sys.votes.borrow_mut().drain(..).map(|(_, vote)| vote).collect()
    }

    #[test]
    fn charge_pump_limits_cap_the_buck_phase_below_its_ceiling() {
        let sys = FakeSys::default();
        let mut actuator = Actuator::default();
        let cp = (true, Path::Cp);
        actuator.apply(&sys, Vote::Limit(Path::Cp, 3000), cp, false, 0.0).unwrap();
        assert_eq!(drained(&sys), ["ouc buck 3000", "ouc quick 3000#3000", "ouc all 1"]);
        // The guard's charge-pump floor.
        actuator.apply(&sys, Vote::Limit(Path::Cp, 2000), cp, false, 1.0).unwrap();
        assert_eq!(drained(&sys), ["ouc buck 2000", "ouc quick 2000#2000"]);
        assert_eq!(actuator.applied_ma(Path::Cp), Some(2000));
        // At or above the Buck ceiling the Buck vote is released.
        actuator.apply(&sys, Vote::Limit(Path::Cp, 4000), cp, true, 2.0).unwrap();
        assert_eq!(drained(&sys), ["ouc buck 0", "ouc quick 4000#4000", "ouc all 1"]);
        actuator.apply(&sys, Vote::Limit(Path::Cp, 3999), cp, true, 3.0).unwrap();
        assert_eq!(drained(&sys), ["ouc buck 3999", "ouc quick 3999#3999", "ouc all 1"]);
        // Release frees both.
        actuator.apply(&sys, Vote::Release, cp, false, 4.0).unwrap();
        assert_eq!(drained(&sys), ["ouc buck 0", "ouc quick 22000#22000"]);
        assert_eq!(actuator.applied_ma(Path::Cp), None);
    }
}
