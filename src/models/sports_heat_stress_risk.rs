//! # Sports Heat Stress Risk
//!
//! Calculate sports heat stress risk levels based on environmental conditions and
//! sport-specific parameters.
//!
//! This module assesses heat stress risk for athletes during outdoor sports by
//! combining environmental conditions with sport-specific metabolic rates and clothing
//! insulation. It uses the Predicted Heat Strain (PHS) model to determine threshold
//! temperatures for different risk categories (Low, Medium, High, Extreme).
//!
//! Based on the Sports Medicine Australia heat policy framework.
//!
//! ## Risk Levels
//!
//! - **1.0 - 2.0**: Low risk - Increase hydration & modify clothing
//! - **2.0 - 3.0**: Moderate risk - Increase frequency/duration of rest breaks
//! - **3.0 - 4.0**: High risk - Apply active cooling strategies
//! - **4.0 - 4.9**: Extreme risk - Consider suspending play. The level ramps from 4.0 at
//!   `t_extreme` to 4.9 at `t_extreme + 5°C`, and is capped there.
//!
//! ## References
//!
//! - Sports Medicine Australia heat policy framework
//! - ISO 7933 (PHS model used internally)

use crate::models::phs::{Iso7933Model, PhsInputs, PhsOptions, PhsPosture, phs_unvalidated};
use crate::numerical::brentq;
use crate::utilities::{np_maximum, py_min, round_to_exact_decimal, whole_minutes};
use crate::{ClothingInsulation, Humidity, MetabolicRate, Speed, Temperature};
use core::time::Duration;

/// The comfort inputs to [`sports_heat_stress_risk`]: pythermalcomfort requires all five
/// (no default).
///
/// `tdb` and `tr` are consecutive [`Temperature`]s; naming every field forecloses a
/// silent transposition between them.
///
/// Deliberately has no `Default`: every field must be given explicitly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SportsHeatStressRiskInputs {
    /// Dry bulb air temperature
    pub tdb: Temperature,
    /// Mean radiant temperature
    pub tr: Temperature,
    /// Relative humidity
    pub rh: Humidity,
    /// Relative air speed
    pub vr: Speed,
    /// Sport-specific parameters (use a constant from [`Sports`])
    pub sport: SportsValues,
}

/// Optional parameters for [`sports_heat_stress_risk`], with pythermalcomfort's defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SportsHeatStressRiskOptions {
    /// Round the outputs. Default: true.
    ///
    /// Rounded, the three thresholds are rounded to one decimal place, the risk level is
    /// truncated to one decimal place, and the extreme level starts at the rounded
    /// `t_extreme`. Unrounded, none of them is, so `recommendation` can differ from the
    /// rounded call where `tdb` lies between the unrounded and the rounded `t_extreme`.
    pub round_output: bool,
}

impl Default for SportsHeatStressRiskOptions {
    fn default() -> Self {
        Self { round_output: true }
    }
}

/// Sport-specific parameters for heat stress risk calculation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SportsValues {
    /// Clothing insulation
    pub clo: ClothingInsulation,
    /// Metabolic rate
    pub met: MetabolicRate,
    /// Typical activity duration.
    ///
    /// The PHS run underneath steps in one-minute increments, so the duration is rounded
    /// to the nearest whole minute; a duration under thirty seconds runs no steps.
    pub duration: Duration,
    /// Minimum relative air speed in m/s, held as a plain number so the [`Sports`] table
    /// can be `const`: `measurements::Speed` has no `const` constructor. Read it through
    /// [`SportsValues::vr`].
    vr_ms: f64,
}

impl SportsValues {
    /// Create a new sport-specific parameter set.
    pub fn new(clo: ClothingInsulation, met: MetabolicRate, vr: Speed, duration: Duration) -> Self {
        Self::from_table(clo, met, vr.as_meters_per_second(), duration)
    }

    /// The minimum relative air speed the sport itself generates; a slower ambient air
    /// speed is raised to this before the heat balance is evaluated.
    pub fn vr(&self) -> Speed {
        Speed::from_meters_per_second(self.vr_ms)
    }

    /// `const` constructor for the [`Sports`] table, which must hold the air speed as a
    /// number because `measurements::Speed` cannot be built in a `const` context.
    const fn from_table(
        clo: ClothingInsulation,
        met: MetabolicRate,
        vr_ms: f64,
        duration: Duration,
    ) -> Self {
        Self {
            clo,
            met,
            duration,
            vr_ms,
        }
    }
}

/// Predefined sport-specific parameters.
///
/// Each constant provides the clothing insulation, metabolic rate, minimum relative air
/// speed and typical activity duration for that sport.
///
/// # Examples
///
/// ```
/// use thermalcomfort::models::sports_heat_stress_risk::{
///     Sports, SportsHeatStressRiskInputs, sports_heat_stress_risk,
/// };
/// use thermalcomfort::{Temperature, Humidity, Speed};
///
/// let result = sports_heat_stress_risk(SportsHeatStressRiskInputs {
///     tdb: Temperature::from_celsius(35.0),
///     tr: Temperature::from_celsius(35.0),
///     rh: Humidity::from_percent(40.0),
///     vr: Speed::from_meters_per_second(0.1),
///     sport: Sports::RUNNING,
/// }, Default::default())
/// .expect("35°C is a determinate risk level");
/// // vr=0.1 is clamped to sport minimum (2.0 for running)
/// assert_eq!(result.risk_level_interpolated, 2.1);
/// ```
pub struct Sports;

impl Sports {
    pub const ABSEILING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.6),
        MetabolicRate::from_met(6.0),
        0.5,
        Duration::from_secs(120 * 60),
    );
    pub const ARCHERY: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.75),
        MetabolicRate::from_met(4.5),
        0.5,
        Duration::from_secs(180 * 60),
    );
    pub const AUSTRALIAN_FOOTBALL: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.47),
        MetabolicRate::from_met(7.5),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const BASEBALL: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.7),
        MetabolicRate::from_met(6.0),
        0.75,
        Duration::from_secs(120 * 60),
    );
    pub const BASKETBALL: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.37),
        MetabolicRate::from_met(7.5),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const BOWLS: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.5),
        MetabolicRate::from_met(5.0),
        0.5,
        Duration::from_secs(180 * 60),
    );
    pub const CANOEING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.6),
        MetabolicRate::from_met(7.5),
        2.0,
        Duration::from_secs(60 * 60),
    );
    pub const CRICKET: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.7),
        MetabolicRate::from_met(6.0),
        0.75,
        Duration::from_secs(120 * 60),
    );
    pub const CROQUET: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.7),
        MetabolicRate::from_met(4.5),
        0.5,
        Duration::from_secs(90 * 60),
    );
    pub const CYCLING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.4),
        MetabolicRate::from_met(7.0),
        3.0,
        Duration::from_secs(60 * 60),
    );
    pub const EQUESTRIAN: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.9),
        MetabolicRate::from_met(7.4),
        3.0,
        Duration::from_secs(60 * 60),
    );
    pub const FIELD_ATHLETICS: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.3),
        MetabolicRate::from_met(7.0),
        1.0,
        Duration::from_secs(60 * 60),
    );
    pub const FIELD_HOCKEY: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.6),
        MetabolicRate::from_met(7.4),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const FISHING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.9),
        MetabolicRate::from_met(4.0),
        0.5,
        Duration::from_secs(180 * 60),
    );
    pub const GOLF: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.5),
        MetabolicRate::from_met(5.0),
        0.5,
        Duration::from_secs(180 * 60),
    );
    pub const HORSEBACK: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.9),
        MetabolicRate::from_met(7.4),
        3.0,
        Duration::from_secs(60 * 60),
    );
    pub const KAYAKING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.6),
        MetabolicRate::from_met(7.5),
        2.0,
        Duration::from_secs(60 * 60),
    );
    pub const RUNNING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.37),
        MetabolicRate::from_met(7.5),
        2.0,
        Duration::from_secs(60 * 60),
    );
    pub const MTB: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.55),
        MetabolicRate::from_met(7.5),
        3.0,
        Duration::from_secs(60 * 60),
    );
    pub const NETBALL: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.37),
        MetabolicRate::from_met(7.5),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const OZTAG: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.4),
        MetabolicRate::from_met(7.5),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const PICKLEBALL: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.4),
        MetabolicRate::from_met(6.5),
        0.5,
        Duration::from_secs(60 * 60),
    );
    pub const CLIMBING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.6),
        MetabolicRate::from_met(7.5),
        1.0,
        Duration::from_secs(45 * 60),
    );
    pub const ROWING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.4),
        MetabolicRate::from_met(7.5),
        2.0,
        Duration::from_secs(60 * 60),
    );
    pub const RUGBY_LEAGUE: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.47),
        MetabolicRate::from_met(7.5),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const RUGBY_UNION: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.47),
        MetabolicRate::from_met(7.5),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const SAILING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(1.0),
        MetabolicRate::from_met(6.5),
        2.0,
        Duration::from_secs(180 * 60),
    );
    pub const SHOOTING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.6),
        MetabolicRate::from_met(5.0),
        0.5,
        Duration::from_secs(120 * 60),
    );
    pub const SOCCER: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.47),
        MetabolicRate::from_met(7.5),
        1.0,
        Duration::from_secs(45 * 60),
    );
    pub const SOFTBALL: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.9),
        MetabolicRate::from_met(6.1),
        1.0,
        Duration::from_secs(120 * 60),
    );
    pub const TENNIS: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.4),
        MetabolicRate::from_met(7.0),
        0.75,
        Duration::from_secs(60 * 60),
    );
    pub const TOUCH: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.4),
        MetabolicRate::from_met(7.5),
        0.75,
        Duration::from_secs(45 * 60),
    );
    pub const VOLLEYBALL: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.37),
        MetabolicRate::from_met(6.8),
        0.75,
        Duration::from_secs(60 * 60),
    );
    pub const WALKING: SportsValues = SportsValues::from_table(
        ClothingInsulation::from_clo(0.5),
        MetabolicRate::from_met(5.0),
        0.5,
        Duration::from_secs(180 * 60),
    );
}

/// A [`sports_heat_stress_risk`] calculation could not determine a risk level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SportsHeatStressRiskError {
    /// Every risk-band comparison against `tdb` was false (in practice because `tdb` was
    /// NaN, since `t_medium`/`t_high`/`extreme_entry_t` are otherwise finite), so
    /// `risk_level_interpolated` never left its NaN initial value.
    /// Python: `sports_heat_stress_risk.py:372-373`,
    /// `if np.isnan(risk_level_interpolated): raise ValueError("Risk level could not be
    /// determined due to NaN thresholds.")`.
    NanRiskLevel,
}

impl core::fmt::Display for SportsHeatStressRiskError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NanRiskLevel => {
                write!(
                    f,
                    "Risk level could not be determined due to NaN thresholds."
                )
            }
        }
    }
}

impl core::error::Error for SportsHeatStressRiskError {}

/// Result of sports heat stress risk calculation.
///
/// Every field is NaN, and `recommendation` is `None`, where `tdb`, `tr`, `rh` or `vr` is
/// NaN or infinite.
#[derive(Debug, Clone, PartialEq)]
pub struct SportsHeatStressRisk {
    /// Interpolated risk level (1.0-4.9), truncated to one decimal place unless
    /// `round_output` is false.
    /// Risk levels: 1-2 = low, 2-3 = moderate, 3-4 = high, 4 = extreme.
    pub risk_level_interpolated: f64,
    /// Temperature threshold for medium risk level
    pub t_medium: Temperature,
    /// Temperature threshold for high risk level
    pub t_high: Temperature,
    /// Temperature threshold for extreme risk level
    pub t_extreme: Temperature,
    /// Heat stress management recommendation
    pub recommendation: Option<&'static str>,
}

// Risk level threshold constants
const MAX_T_LOW: f64 = 34.5;
const MAX_T_MEDIUM: f64 = 39.0;
const MAX_T_HIGH: f64 = 43.5;
const MIN_T_LOW: f64 = 21.0;
const MIN_T_MEDIUM: f64 = 23.0;
const MIN_T_HIGH: f64 = 25.0;
const MIN_T_EXTREME: f64 = 26.0;
/// Width of the extreme band above `t_extreme` over which risk ramps 4.0 -> 4.9 [°C]
const T_UPPER_EXTREME_DELTA: f64 = 5.0;

const SWEAT_LOSS_G: f64 = 850.0; // g per hour
const T_CR_EXTREME: f64 = 40.0; // core temperature for extreme risk

/// Get recommendation text for a given risk level.
fn get_recommendation(risk_level: f64) -> &'static str {
    if risk_level < 2.0 {
        "Increase hydration & modify clothing"
    } else if risk_level < 3.0 {
        "Increase frequency and/or duration of rest breaks"
    } else if risk_level < 4.0 {
        "Apply active cooling strategies"
    } else {
        "Consider suspending play"
    }
}

/// Run PHS and return sweat loss [g]
fn phs_sweat_loss(tdb: f64, tr: f64, rh: f64, vr: f64, sport: &SportsValues) -> f64 {
    let result = phs_unvalidated(
        PhsInputs {
            tdb: Temperature::from_celsius(tdb),
            tr: Temperature::from_celsius(tr),
            v: Speed::from_meters_per_second(vr),
            rh: Humidity::from_percent(rh),
            met: sport.met,
            clo: sport.clo,
            posture: PhsPosture::Standing,
        },
        PhsOptions {
            duration: sport.duration,
            round_output: false,
            limit_inputs: false,
            acclimatized: true,
            i_mst: 0.4,
            model: Iso7933Model::Iso2023,
            ..Default::default()
        },
    );
    result.sweat_loss_g.as_grams()
}

/// Run PHS and return core temperature [°C]
fn phs_core_temp(tdb: f64, tr: f64, rh: f64, vr: f64, sport: &SportsValues) -> f64 {
    let result = phs_unvalidated(
        PhsInputs {
            tdb: Temperature::from_celsius(tdb),
            tr: Temperature::from_celsius(tr),
            v: Speed::from_meters_per_second(vr),
            rh: Humidity::from_percent(rh),
            met: sport.met,
            clo: sport.clo,
            posture: PhsPosture::Standing,
        },
        PhsOptions {
            duration: sport.duration,
            round_output: false,
            limit_inputs: false,
            acclimatized: true,
            i_mst: 0.4,
            model: Iso7933Model::Iso2023,
            ..Default::default()
        },
    );
    result.t_cr.as_celsius()
}

/// Floor-truncate to 1 decimal place toward negative infinity
fn floor1(x: f64) -> f64 {
    libm::floor(x * 10.0) / 10.0
}

/// Calculate sports heat stress risk levels based on environmental conditions and
/// sport-specific parameters.
///
/// This function assesses heat stress risk for athletes during outdoor sports by
/// combining environmental conditions with sport-specific metabolic rates and clothing
/// insulation. It uses the Predicted Heat Strain (PHS) model to determine threshold
/// temperatures for different risk categories (Low, Medium, High, Extreme). The method
/// is based on the Sports Medicine Australia heat policy framework.
///
/// # Arguments
///
/// * `inputs` - Required comfort inputs, see [`SportsHeatStressRiskInputs`]
/// * `options` - Rounding, see [`SportsHeatStressRiskOptions`]
///
/// # Returns
///
/// [`SportsHeatStressRisk`] containing:
/// - Risk level (1.0-4.9, truncated to one decimal place unless unrounded)
/// - Temperature thresholds for medium, high, and extreme risk
/// - Recommendation text
///
/// A non-finite `tdb`, `tr`, `rh` or `vr` gives NaN for every output and no
/// recommendation.
///
/// # Errors
///
/// Returns [`SportsHeatStressRiskError::NanRiskLevel`] where upstream raises
/// `ValueError` because a threshold is NaN, so that no branch of the risk-level
/// calculation fires.
///
/// # Examples
///
/// ```
/// use thermalcomfort::models::sports_heat_stress_risk::{
///     Sports, SportsHeatStressRiskInputs, SportsHeatStressRiskOptions, sports_heat_stress_risk,
/// };
/// use thermalcomfort::{Temperature, Humidity, Speed};
///
/// // Running at 35°C, 40% RH
/// let result = sports_heat_stress_risk(SportsHeatStressRiskInputs {
///     tdb: Temperature::from_celsius(35.0),
///     tr: Temperature::from_celsius(35.0),
///     rh: Humidity::from_percent(40.0),
///     vr: Speed::from_meters_per_second(0.1),
///     sport: Sports::RUNNING,
/// }, Default::default())
/// .expect("35°C is a determinate risk level");
/// assert_eq!(result.risk_level_interpolated, 2.1);
/// assert!((result.t_medium.as_celsius() - 34.5).abs() < 1e-9);
/// assert!((result.t_extreme.as_celsius() - 41.6).abs() < 1e-9);
/// assert_eq!(
///     result.recommendation,
///     Some("Increase frequency and/or duration of rest breaks")
/// );
///
/// // Soccer at moderate conditions
/// let result = sports_heat_stress_risk(SportsHeatStressRiskInputs {
///     tdb: Temperature::from_celsius(30.0),
///     tr: Temperature::from_celsius(30.0),
///     rh: Humidity::from_percent(50.0),
///     vr: Speed::from_meters_per_second(0.5),
///     sport: Sports::SOCCER,
/// }, Default::default())
/// .expect("30°C is a determinate risk level");
/// assert!(result.risk_level_interpolated < 2.0); // Low risk
///
/// // Unrounded, e.g. to draw the risk levels on a chart
/// let result = sports_heat_stress_risk(
///     SportsHeatStressRiskInputs {
///         tdb: Temperature::from_celsius(35.0),
///         tr: Temperature::from_celsius(35.0),
///         rh: Humidity::from_percent(40.0),
///         vr: Speed::from_meters_per_second(2.0),
///         sport: Sports::RUNNING,
///     },
///     SportsHeatStressRiskOptions { round_output: false },
/// )
/// .expect("35°C is a determinate risk level");
/// assert!(result.risk_level_interpolated > 1.0);
/// ```
///
/// # References
///
/// - Sports Medicine Australia heat policy framework
/// - ISO 7933 (PHS model used internally for threshold calculation)
pub fn sports_heat_stress_risk(
    inputs: SportsHeatStressRiskInputs,
    options: SportsHeatStressRiskOptions,
) -> Result<SportsHeatStressRisk, SportsHeatStressRiskError> {
    let SportsHeatStressRiskOptions { round_output } = options;
    let SportsHeatStressRiskInputs {
        tdb,
        tr,
        rh,
        vr,
        sport,
    } = inputs;
    let tdb_c = tdb.as_celsius();
    let tr_c = tr.as_celsius();
    let rh_pct = rh.as_percent();
    // Enforce the sport's minimum air speed. `sports_heat_stress_risk.py:199` is
    // `np.maximum(vr, sport.vr)`, which propagates a NaN `vr`; the same construct here
    // keeps the file on one min/max vocabulary and the NaN behaviour identical.
    let vr_ms = np_maximum(vr.as_meters_per_second(), sport.vr_ms);

    if ![tdb_c, tr_c, rh_pct, vr_ms].iter().all(|x| x.is_finite()) {
        return Ok(SportsHeatStressRisk {
            risk_level_interpolated: f64::NAN,
            t_medium: Temperature::from_celsius(f64::NAN),
            t_high: Temperature::from_celsius(f64::NAN),
            t_extreme: Temperature::from_celsius(f64::NAN),
            recommendation: None,
        });
    }

    // Early returns for temperatures outside the threshold range
    if tdb_c < MIN_T_MEDIUM {
        return Ok(SportsHeatStressRisk {
            risk_level_interpolated: 1.0,
            t_medium: Temperature::from_celsius(MIN_T_MEDIUM),
            t_high: Temperature::from_celsius(MIN_T_HIGH),
            t_extreme: Temperature::from_celsius(MIN_T_EXTREME),
            recommendation: Some(get_recommendation(1.0)),
        });
    }

    // Find t_medium: temperature where sweat loss rate equals threshold
    let t_medium = find_threshold_water_loss(tr_c, rh_pct, vr_ms, &sport);

    // Find t_extreme: temperature where core temperature reaches t_cr_extreme
    let t_extreme = find_threshold_core_temp(tr_c, rh_pct, vr_ms, &sport);

    // t_high is the average of t_medium and t_extreme
    let mut t_high = if t_medium.is_nan() || t_extreme.is_nan() {
        f64::NAN
    } else {
        (t_medium + t_extreme) / 2.0
    };

    // Clamp thresholds to max limits
    let mut t_medium = if t_medium > MAX_T_LOW {
        MAX_T_LOW
    } else {
        t_medium
    };
    if t_high > MAX_T_MEDIUM {
        t_high = MAX_T_MEDIUM;
    }
    let mut t_extreme = if t_extreme > MAX_T_HIGH {
        MAX_T_HIGH
    } else {
        t_extreme
    };

    // Clamp thresholds to min limits
    if t_extreme < MIN_T_EXTREME {
        t_extreme = MIN_T_EXTREME;
    }
    if t_high < MIN_T_HIGH {
        t_high = MIN_T_HIGH;
    }
    if t_medium < MIN_T_MEDIUM {
        t_medium = MIN_T_MEDIUM;
    }

    // Rounded, the extreme band is entered at the *rounded* t_extreme — the same value
    // returned to callers — so the reported threshold and the risk level stay consistent.
    //
    // `sports_heat_stress_risk.py:356` is the builtin `min(round(t_extreme, 1),
    // max_t_high)`, so a NaN threshold survives. That matters beyond the returned value:
    // in Python a NaN here makes every risk-band comparison false, leaving
    // `risk_level_interpolated` NaN and raising `ValueError`. `f64::min` returned
    // `MAX_T_HIGH` instead, manufacturing a finite risk level for an unsolved threshold.
    let extreme_entry_t = if round_output {
        py_min(round_to_exact_decimal(t_extreme, 1), MAX_T_HIGH)
    } else {
        t_extreme
    };

    // Calculate interpolated risk level (1.0-4.9 scale).
    //
    // `sports_heat_stress_risk.py:357-370` seeds `risk_level_interpolated = np.nan` and
    // then only ever assigns it inside one of four `if`/`elif` branches -- there is no
    // trailing `else`. For finite tdb, t_medium, t_high and extreme_entry_t the four
    // conditions are exhaustive (`MIN_T_LOW <= tdb_c` always holds here: the early return
    // above already handles `tdb_c < MIN_T_MEDIUM`, and `MIN_T_MEDIUM > MIN_T_LOW`), so
    // this reproduces the same branch selection as an unconditional final `else` would --
    // except when `tdb_c` (or a threshold) is NaN, where every comparison is false and
    // `risk_level` deliberately stays NaN, exactly as Python's does. Rewriting the last
    // branch as an unconditional `else` (as an earlier version of this function did) would
    // silently manufacture a finite risk level here instead of surfacing the same
    // `ValueError` Python raises just below.
    let mut risk_level = f64::NAN;
    if MIN_T_LOW <= tdb_c && tdb_c < t_medium {
        risk_level = 1.0 + (tdb_c - MIN_T_MEDIUM) / (t_medium - MIN_T_MEDIUM);
    } else if t_medium <= tdb_c && tdb_c < t_high {
        risk_level = 2.0 + (tdb_c - t_medium) / (t_high - t_medium);
    } else if t_high <= tdb_c && tdb_c < extreme_entry_t {
        risk_level = 3.0 + (tdb_c - t_high) / (extreme_entry_t - t_high);
    } else if tdb_c >= extreme_entry_t {
        // Scale to [4.0, 4.9] so risk reaches 4.9 exactly at
        // extreme_entry_t + T_UPPER_EXTREME_DELTA. Without the 0.9 factor the formula
        // would hit 4.9 already at +4.5°C, leaving the last 0.5°C of the range dead.
        risk_level = 4.0 + (tdb_c - extreme_entry_t) / T_UPPER_EXTREME_DELTA * 0.9;
    }

    // `sports_heat_stress_risk.py:372-373`: `if np.isnan(risk_level_interpolated): raise
    // ValueError(...)`. Checked here, after the branch chain above and nowhere earlier,
    // to mirror exactly where Python gives up rather than reporting a confident-looking
    // answer built from missing data.
    if risk_level.is_nan() {
        return Err(SportsHeatStressRiskError::NanRiskLevel);
    }

    if !round_output {
        // `sports_heat_stress_risk.py`: builtin `min(risk_level_interpolated, 4.9)`.
        let risk_level = py_min(risk_level, 4.9);
        return Ok(SportsHeatStressRisk {
            risk_level_interpolated: risk_level,
            t_medium: Temperature::from_celsius(t_medium),
            t_high: Temperature::from_celsius(t_high),
            t_extreme: Temperature::from_celsius(t_extreme),
            recommendation: Some(get_recommendation(risk_level)),
        });
    }

    // Floor-truncate to one decimal place. The 1e-9 epsilon guards against the float
    // representation of 4.9 (e.g. 4.8999…) flooring to 4.8.
    // `sports_heat_stress_risk.py:377`: builtin `min(np.floor(...) / 10.0, 4.9)`.
    let risk_level_floor = py_min(floor1(risk_level + 1e-9), 4.9);

    Ok(SportsHeatStressRisk {
        risk_level_interpolated: risk_level_floor,
        t_medium: Temperature::from_celsius(round_to_exact_decimal(t_medium, 1)),
        t_high: Temperature::from_celsius(round_to_exact_decimal(t_high, 1)),
        t_extreme: Temperature::from_celsius(round_to_exact_decimal(t_extreme, 1)),
        recommendation: Some(get_recommendation(risk_level_floor)),
    })
}

/// Find temperature threshold for water loss (medium risk boundary).
fn find_threshold_water_loss(tr: f64, rh: f64, vr: f64, sport: &SportsValues) -> f64 {
    let duration = whole_minutes(sport.duration) as f64;
    let target = |x: f64| -> f64 {
        let sl = phs_sweat_loss(x, tr, rh, vr, sport);
        sl / duration * 45.0 - SWEAT_LOSS_G
    };

    // Try two bracket ranges, matching Python
    for &(min_t, max_t) in &[(0.0, 36.0), (20.0, 50.0)] {
        if let Ok(root) = brentq(target, min_t, max_t, None, None) {
            return root;
        }
    }

    // Fallback to max threshold
    MAX_T_LOW
}

/// Find temperature threshold for core temperature (extreme risk boundary).
fn find_threshold_core_temp(tr: f64, rh: f64, vr: f64, sport: &SportsValues) -> f64 {
    let target = |x: f64| -> f64 {
        let tcr = phs_core_temp(x, tr, rh, vr, sport);
        tcr - T_CR_EXTREME
    };

    // Try two bracket ranges, matching Python
    for &(min_t, max_t) in &[(0.0, 36.0), (20.0, 50.0)] {
        if let Ok(root) = brentq(target, min_t, max_t, None, None) {
            return root;
        }
    }

    // Fallback to max threshold
    MAX_T_HIGH
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(
        tdb: f64,
        tr: f64,
        rh: f64,
        vr: f64,
        sport: SportsValues,
    ) -> SportsHeatStressRiskInputs {
        SportsHeatStressRiskInputs {
            tdb: Temperature::from_celsius(tdb),
            tr: Temperature::from_celsius(tr),
            rh: Humidity::from_percent(rh),
            vr: Speed::from_meters_per_second(vr),
            sport,
        }
    }

    /// Compares a [`Temperature`] against a Celsius literal with a tiny tolerance.
    ///
    /// `Temperature` stores kelvin internally, so `from_celsius(x).as_celsius()` can lose
    /// the last ULP on the round trip; `assert_eq!` against a literal is too strict for
    /// values produced that way (e.g. 38.2 comes back as 38.19999999999999). This is a
    /// float-representation artifact of the newtype, not a difference worth pinning
    /// exactly.
    fn assert_temp_eq(actual: Temperature, expected_celsius: f64) {
        let actual_celsius = actual.as_celsius();
        assert!(
            (actual_celsius - expected_celsius).abs() < 1e-9,
            "expected {expected_celsius}, got {actual_celsius}"
        );
    }

    #[test]
    fn test_running_vr_clamped() {
        // vr=0.1 is clamped to sport minimum (2.0 for running)
        let result = sports_heat_stress_risk(
            inputs(35.0, 35.0, 40.0, 0.1, Sports::RUNNING),
            Default::default(),
        )
        .unwrap();
        assert_eq!(result.risk_level_interpolated, 2.1);
        assert_temp_eq(result.t_medium, 34.5);
        assert_temp_eq(result.t_high, 39.0);
        assert_temp_eq(result.t_extreme, 41.6);
        assert_eq!(
            result.recommendation,
            Some("Increase frequency and/or duration of rest breaks")
        );
    }

    #[test]
    fn test_soccer_low_risk() {
        let result = sports_heat_stress_risk(
            inputs(30.0, 30.0, 50.0, 0.5, Sports::SOCCER),
            Default::default(),
        )
        .unwrap();
        assert_eq!(result.risk_level_interpolated, 1.6);
        assert_temp_eq(result.t_medium, 34.5);
        // t_high/t_extreme moved by 0.1 in upstream 4.4.1: this model brentq-solves
        // over `phs`, so ISO 7933:2023's Annex E minute-1 skin-temperature case shifts
        // the accumulated sweat loss enough to cross a 0.1 °C rounding boundary. Values
        // taken from pythermalcomfort 4.4.2, not from this port's own output.
        assert_temp_eq(result.t_high, 38.3);
        assert_temp_eq(result.t_extreme, 39.8);
        assert_eq!(
            result.recommendation,
            Some("Increase hydration & modify clothing")
        );
    }

    #[test]
    fn test_low_temperature() {
        let result = sports_heat_stress_risk(
            inputs(20.0, 20.0, 50.0, 0.5, Sports::WALKING),
            Default::default(),
        )
        .unwrap();
        assert_eq!(result.risk_level_interpolated, 1.0);
        assert_temp_eq(result.t_medium, 23.0);
        assert_temp_eq(result.t_high, 25.0);
        assert_temp_eq(result.t_extreme, 26.0);
        assert_eq!(
            result.recommendation,
            Some("Increase hydration & modify clothing")
        );
    }

    #[test]
    fn test_very_high_temperature() {
        let result = sports_heat_stress_risk(
            inputs(45.0, 45.0, 30.0, 0.5, Sports::CYCLING),
            Default::default(),
        )
        .unwrap();
        // 45°C is 1.5°C above t_extreme (43.5), so risk ramps into the extreme band:
        // 4.0 + 1.5/5.0*0.9 = 4.27 -> floored to 4.2
        assert_eq!(result.risk_level_interpolated, 4.2);
        assert_temp_eq(result.t_medium, 34.5);
        assert_temp_eq(result.t_high, 39.0);
        assert_temp_eq(result.t_extreme, 43.5);
        assert_eq!(result.recommendation, Some("Consider suspending play"));
    }

    #[test]
    fn test_tennis_high_radiant() {
        let result = sports_heat_stress_risk(
            inputs(33.0, 70.0, 60.0, 0.1, Sports::TENNIS),
            Default::default(),
        )
        .unwrap();
        // 33°C is 3.6°C above t_extreme (29.4): 4.0 + 3.6/5.0*0.9 = 4.65 -> floored to 4.6
        assert_eq!(result.risk_level_interpolated, 4.6);
        assert_temp_eq(result.t_medium, 23.0);
        assert_temp_eq(result.t_high, 25.0);
        // 29.5 before upstream 4.4.1; see `test_soccer_low_risk` for why it moved.
        assert_temp_eq(result.t_extreme, 29.4);
        assert_eq!(result.recommendation, Some("Consider suspending play"));
    }

    #[test]
    fn test_croquet_preset() {
        let result = sports_heat_stress_risk(
            inputs(35.0, 35.0, 40.0, 0.1, Sports::CROQUET),
            Default::default(),
        )
        .unwrap();
        assert_eq!(result.risk_level_interpolated, 2.1);
        assert_temp_eq(result.t_medium, 34.5);
        assert_temp_eq(result.t_high, 39.0);
        // 43.3 before upstream 4.4.1; see `test_soccer_low_risk` for why it moved.
        assert_temp_eq(result.t_extreme, 43.2);
    }

    #[test]
    fn test_extreme_band_caps_at_4_9() {
        // Far above t_extreme the risk level must clamp at 4.9, not grow without bound.
        let result = sports_heat_stress_risk(
            inputs(70.0, 70.0, 30.0, 0.5, Sports::CYCLING),
            Default::default(),
        )
        .unwrap();
        assert_eq!(result.risk_level_interpolated, 4.9);
    }

    #[test]
    fn test_sports_values() {
        assert_eq!(Sports::RUNNING.clo.as_clo(), 0.37);
        assert_eq!(Sports::RUNNING.met.as_met(), 7.5);
        assert_eq!(Sports::RUNNING.vr().as_meters_per_second(), 2.0);
        assert_eq!(Sports::RUNNING.duration, Duration::from_secs(60 * 60));
    }

    /// A non-finite input gives NaN everywhere and no recommendation, where 4.8.1 raised
    /// for a NaN `tdb` and never returned for a NaN `tr`, `rh` or `vr`.
    #[test]
    fn test_non_finite_input_is_nan() {
        for (tdb, tr, rh, vr) in [
            (f64::NAN, 35.0, 40.0, 0.1),
            (35.0, f64::NAN, 40.0, 0.1),
            (35.0, 35.0, f64::NAN, 0.1),
            (35.0, 35.0, 40.0, f64::NAN),
            (f64::INFINITY, 35.0, 40.0, 0.1),
        ] {
            let result = sports_heat_stress_risk(
                inputs(tdb, tr, rh, vr, Sports::RUNNING),
                Default::default(),
            )
            .unwrap();
            assert!(result.risk_level_interpolated.is_nan());
            assert!(result.t_medium.as_celsius().is_nan());
            assert!(result.t_high.as_celsius().is_nan());
            assert!(result.t_extreme.as_celsius().is_nan());
            assert_eq!(result.recommendation, None);
        }
    }

    #[test]
    fn test_unrounded_keeps_full_precision() {
        let unrounded = SportsHeatStressRiskOptions {
            round_output: false,
        };
        let result =
            sports_heat_stress_risk(inputs(35.0, 35.0, 40.0, 0.1, Sports::RUNNING), unrounded)
                .unwrap();
        let t_extreme = result.t_extreme.as_celsius();
        assert!((t_extreme - 41.6).abs() < 0.05);
        assert_ne!(t_extreme, round_to_exact_decimal(t_extreme, 1));
        assert_ne!(
            result.risk_level_interpolated,
            floor1(result.risk_level_interpolated)
        );
    }
}
