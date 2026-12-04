// SPDX-License-Identifier: GPL-2.0-only
use std::collections::VecDeque;

use crate::sensors::{Readings, IDS};

#[derive(Clone, Copy, Debug, Default)]
pub struct Estimate {
    pub prediction: Option<f64>,
    pub rate: Option<f64>, // °C/s
}

#[derive(Default)]
struct Trend {
    samples: VecDeque<(f64, f64)>,
}

impl Trend {
    fn update(&mut self, now: f64, temp: Option<f64>, tau: f64) -> Estimate {
        while self.samples.front().is_some_and(|&(time, _)| now - time > 60.0) {
            self.samples.pop_front();
        }
        let Some(temp) = temp else { return Estimate::default() };
        let filtered = self.samples.back().map_or(temp, |&(_, last)| 0.3 * temp + 0.7 * last);
        self.samples.push_back((now, filtered));
        let count = self.samples.len() as f64;
        let (sum_t, sum_c, sum_tt, sum_tc) = self.samples.iter().fold(
            (0.0, 0.0, 0.0, 0.0),
            |(st, sc, stt, stc), &(time, value)| {
                let t = time - now;
                (st + t, sc + value, stt + t * t, stc + t * value)
            },
        );
        let denom = sum_tt - sum_t * sum_t / count;
        let rate = (denom > 0.0).then(|| (sum_tc - sum_t * sum_c / count) / denom);
        Estimate { prediction: Some(filtered + (tau * rate.unwrap_or(0.0)).max(-1.0)), rate }
    }
}

#[derive(Default)]
pub struct Estimator {
    trends: [Trend; 4],
}

impl Estimator {
    pub fn update(&mut self, now: f64, readings: &Readings) -> [Estimate; 4] {
        std::array::from_fn(|i| self.trends[i].update(now, readings[i], IDS[i].tau()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ema_slope_tracks_a_ramp_even_with_large_uptime() {
        let mut trend = Trend::default();
        let mut value = Estimate::default();
        for i in 0..=120 {
            value = trend.update(1_000_000.0 + f64::from(i), Some(20.0 + f64::from(i) * 0.1), 30.0);
        }
        assert!((value.rate.unwrap() - 0.1).abs() < 1e-8);
        assert!((value.prediction.unwrap() - (32.0 - 0.7 / 0.3 * 0.1 + 3.0)).abs() < 1e-8);
        assert_eq!(trend.samples.len(), 61);
    }

    #[test]
    fn negative_slope_cannot_take_off_more_than_one_degree() {
        let mut trend = Trend::default();
        trend.update(0.0, Some(42.0), 90.0);
        let down = trend.update(1.0, Some(40.0), 90.0);
        assert!((down.prediction.unwrap() - 40.4).abs() < 1e-8);
        assert!(trend.update(2.0, None, 90.0).prediction.is_none());
        assert_eq!(trend.update(63.0, Some(11.0), 90.0).prediction, Some(11.0));
    }
}
