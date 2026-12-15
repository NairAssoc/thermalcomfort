//! Standard Effective Temperature (SET) calculation
//!
//! This module provides a wrapper around the two-node Gagge model
//! to calculate SET values.

use crate::models::two_nodes_gagge::GaggePosture;
use crate::models::two_nodes_gagge::{GaggeTwoNodesInputs, GaggeTwoNodesOptions, two_nodes_gagge};
use crate::{ClothingInsulation, MassFluxDensity, MetabolicRate, VolumeFluxDensity};
use measurements::{Area, Humidity, Pressure, Speed, Temperature};

/// The comfort inputs to [`set_tmp`]: pythermalcomfort requires all six (no default).
///
/// Deliberately has no `Default`: every field must be given explicitly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetInputs {
    /// Dry bulb air temperature
    pub tdb: Temperature,
    /// Mean radiant temperature
    pub tr: Temperature,
    /// Air speed
    pub v: Speed,
    /// Relative humidity
    pub rh: Humidity,
    /// Metabolic rate
    pub met: MetabolicRate,
    /// Clothing insulation
    pub clo: ClothingInsulation,
}

/// Options for SET calculation
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetOptions {
    /// External work
    pub wme: MetabolicRate,
    /// Body surface area
    pub body_surface_area: Area,
    /// Atmospheric pressure
    pub p_atm: Pressure,
    /// Body position
    pub position: GaggePosture,
    /// Has no effect. Up to 4.8.1, `true` (the default) returned NaN outside 10–40 °C for
    /// `tdb` and `tr`, above 2 m/s, and outside 1–4 met and 0–1.5 clo. Those are the
    /// sensor measurement ranges of ASHRAE 55 Table 7-1 and the scope of that standard,
    /// not limits of the SET model. Removed in 4.11 or 5.0, whichever comes first, as
    /// upstream's argument is.
    #[deprecated(
        since = "4.9.0",
        note = "has no effect: set_tmp no longer limits its inputs to the ASHRAE 55 ranges"
    )]
    pub limit_inputs: bool,
    /// Round output value
    pub round_output: bool,
    /// Use the reduced solver path that only produces SET.
    ///
    /// Defaults to `false`, matching pythermalcomfort. This is **not** merely a speed
    /// switch: the `calculate_ce` path is a different calculation (it forces a standing
    /// position internally), so leaving it on changes the returned SET by up to ~3.5 °C
    /// at higher air speeds and metabolic rates. Only [`cooling_effect`] should enable
    /// it, which is exactly what Python does.
    ///
    /// [`cooling_effect`]: fn@crate::models::cooling_effect
    pub calculate_ce: bool,
}

impl Default for SetOptions {
    #[allow(deprecated)]
    fn default() -> Self {
        Self {
            wme: MetabolicRate::from_met(0.0),
            body_surface_area: Area::from_square_meters(1.8258),
            p_atm: Pressure::from_pascals(101325.0),
            position: GaggePosture::Standing,
            limit_inputs: true,
            round_output: true,
            calculate_ce: false,
        }
    }
}

/// Calculate Standard Effective Temperature (SET)
///
/// The SET is the temperature of a hypothetical isothermal environment at 50% RH,
/// <0.1 m/s air speed, and tr = tdb, in which the total heat loss from the skin
/// of an imaginary occupant wearing clothing standardized for the activity concerned
/// is the same as that from a person in the actual environment with actual clothing
/// and activity level (Gagge1986).
///
/// # Returns
///
/// Standard Effective Temperature: the same SET as [`two_nodes_gagge`] returns.
///
/// # Outdoor use
///
/// SET comes from the two-node model of Gagge et al. (1986), which its authors presented
/// for hot or cold, dry or humid environments, at rest and during exercise. The inputs are
/// not restricted to the ASHRAE 55 ranges, so it can be used outdoors, with three caveats:
///
/// * `tr` must include absorbed short-wave solar radiation, because the model has no
///   separate solar input. Derive it from a globe temperature with
///   [`mean_radiant_temperature`](crate::environment::mean_radiant_temperature), or
///   estimate it with a radiation model.
/// * The model simulates 60 minutes of exposure, starting from a thermally neutral person.
///   SET describes the state after that hour, not after a longer exposure.
/// * The model has no upper limit on body temperature. Under extreme heat loads it returns
///   core temperatures no person would survive, for example 47.8 °C at `tdb = 50`,
///   `tr = 90`, `v = 0.1`, `rh = 90`, `met = 4`, `clo = 0.5`. Check `t_core` from
///   [`two_nodes_gagge`] before interpreting SET in such conditions.
///
/// # Examples
///
/// ```
/// use thermalcomfort::models::set_tmp::{set_tmp, SetInputs, SetOptions};
/// use thermalcomfort::{Temperature, Speed, Humidity, MetabolicRate, ClothingInsulation};
///
/// let set = set_tmp(
///     SetInputs {
///         tdb: Temperature::from_celsius(25.0),
///         tr: Temperature::from_celsius(25.0),
///         v: Speed::from_meters_per_second(0.1),
///         rh: Humidity::from_percent(50.0),
///         met: MetabolicRate::from_met(1.2),
///         clo: ClothingInsulation::from_clo(0.5),
///     },
///     Default::default(),
/// );
/// println!("SET: {:.1}°C", set.as_celsius());
/// ```
pub fn set_tmp(inputs: SetInputs, options: SetOptions) -> Temperature {
    let SetInputs {
        tdb,
        tr,
        v,
        rh,
        met,
        clo,
    } = inputs;

    let gagge_options = GaggeTwoNodesOptions {
        wme: options.wme,
        body_surface_area: options.body_surface_area,
        p_atm: options.p_atm,
        position: options.position,
        max_skin_blood_flow: VolumeFluxDensity::from_liters_per_hour_per_square_meter(90.0),
        round_output: false, // Don't round in Gagge, we'll round here if needed
        max_sweating: MassFluxDensity::from_grams_per_hour_per_square_meter(500.0),
        w_max: None,
        calculate_ce: options.calculate_ce,
    };

    let result = two_nodes_gagge(
        GaggeTwoNodesInputs {
            tdb,
            tr,
            v,
            rh,
            met,
            clo,
        },
        gagge_options,
    );
    let set = result.set.as_celsius();

    if options.round_output {
        Temperature::from_celsius(crate::utilities::round_half_even(set * 10.0) / 10.0)
    } else {
        Temperature::from_celsius(set)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(tdb: f64, tr: f64, v: f64, rh: f64, met: f64, clo: f64) -> SetInputs {
        SetInputs {
            tdb: Temperature::from_celsius(tdb),
            tr: Temperature::from_celsius(tr),
            v: Speed::from_meters_per_second(v),
            rh: Humidity::from_percent(rh),
            met: MetabolicRate::from_met(met),
            clo: ClothingInsulation::from_clo(clo),
        }
    }

    #[test]
    fn test_set_tmp_basic() {
        let set = set_tmp(inputs(25.0, 25.0, 0.1, 50.0, 1.2, 0.5), Default::default());
        let set = set.as_celsius();
        assert!(set > 20.0 && set < 30.0);
        assert!(!set.is_nan());
    }

    #[test]
    fn test_set_tmp_outside_ashrae55_ranges_is_not_nan() {
        // Each of these was NaN up to 4.8.1: tdb, tr, met and clo outside the ASHRAE 55
        // ranges, and v above 2 m/s. Outdoors in the sun is the case that motivated it.
        for case in [
            inputs(5.0, 25.0, 0.1, 50.0, 1.2, 0.5),
            inputs(35.0, 60.0, 0.1, 50.0, 1.2, 0.5),
            inputs(25.0, 25.0, 3.0, 50.0, 1.2, 0.5),
            inputs(25.0, 25.0, 0.1, 50.0, 0.8, 0.5),
            inputs(25.0, 25.0, 0.1, 50.0, 1.2, 2.0),
        ] {
            assert!(!set_tmp(case, Default::default()).as_celsius().is_nan());
        }
    }

    #[test]
    #[allow(deprecated)]
    fn test_set_tmp_limit_inputs_has_no_effect() {
        let case = inputs(45.0, 60.0, 0.1, 50.0, 1.2, 0.5);
        let on = SetOptions {
            limit_inputs: true,
            ..Default::default()
        };
        let off = SetOptions {
            limit_inputs: false,
            ..Default::default()
        };
        assert_eq!(set_tmp(case, on), set_tmp(case, off));
    }

    #[test]
    fn test_set_tmp_reference_values() {
        // pythermalcomfort with round_output=False:
        // set_tmp(25, 25, 0.1, 50, 1.2, 0.5) = 24.3149 and set_tmp(28, 28, 0.3, 60, 1.5, 0.3) = 26.3632
        let unrounded = SetOptions {
            round_output: false,
            ..Default::default()
        };
        let set = set_tmp(inputs(25.0, 25.0, 0.1, 50.0, 1.2, 0.5), unrounded).as_celsius();
        assert!((set - 24.3149).abs() < 0.05, "set = {set}");

        let set = set_tmp(inputs(28.0, 28.0, 0.3, 60.0, 1.5, 0.3), unrounded).as_celsius();
        assert!((set - 26.3632).abs() < 0.05, "set = {set}");
    }

    #[test]
    fn test_set_tmp_calculate_ce() {
        // Above 0.85 met, calculate_ce skips the metabolic increase of the convective
        // coefficient (used by the cooling effect), so the two results differ
        let default = set_tmp(inputs(28.0, 28.0, 0.3, 60.0, 1.5, 0.3), Default::default());
        let ce = set_tmp(
            inputs(28.0, 28.0, 0.3, 60.0, 1.5, 0.3),
            SetOptions {
                calculate_ce: true,
                ..Default::default()
            },
        );
        let (default, ce) = (default.as_celsius(), ce.as_celsius());
        assert!(
            (default - ce).abs() > 0.5,
            "default {default}, calculate_ce {ce}"
        );
    }

    #[test]
    fn test_set_tmp_rounding() {
        let options_round = SetOptions {
            round_output: true,
            ..Default::default()
        };
        let set_rounded = set_tmp(inputs(25.0, 25.0, 0.1, 50.0, 1.2, 0.5), options_round);

        let options_no_round = SetOptions {
            round_output: false,
            ..Default::default()
        };
        let set_exact = set_tmp(inputs(25.0, 25.0, 0.1, 50.0, 1.2, 0.5), options_no_round);

        // Rounded value should be close to exact value but rounded to 1 decimal
        assert!((set_rounded.as_celsius() - set_exact.as_celsius()).abs() < 0.1);
    }
}
