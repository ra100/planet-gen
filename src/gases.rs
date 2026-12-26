//! What the air consists of, and what that does to a planet.
//!
//! Shares are by volume, so a gas's share of the pressure is the same number.
//! Four things follow from them: how high the air reaches (mean molar mass),
//! how strongly it scatters light, how much heat it keeps in, and which hazes
//! form. The greenhouse is a grey model with one optical depth per gas, fitted
//! to Earth, Venus, Mars and Titan; it tells worlds apart, it is no climate
//! simulation.

use serde::{Deserialize, Serialize};

use crate::ui::number_box::format_number;

/// Mean molar mass of Earth's air, in g/mol.
const EARTH_MOLAR_MASS: f32 = 28.97;
/// Earth's partial pressure of oxygen, in bar.
const EARTH_OXYGEN_BAR: f32 = 0.21;
/// Carbon dioxide below this share is written in ppm.
const PPM: f32 = 1.0e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gas {
    Nitrogen,
    Oxygen,
    Argon,
    CarbonDioxide,
    Methane,
    Hydrogen,
    Helium,
    SulfurDioxide,
}

impl Gas {
    pub const ALL: [Self; 8] = [
        Self::Nitrogen,
        Self::Oxygen,
        Self::Argon,
        Self::CarbonDioxide,
        Self::Methane,
        Self::Hydrogen,
        Self::Helium,
        Self::SulfurDioxide,
    ];

    pub fn formula(self) -> &'static str {
        match self {
            Self::Nitrogen => "N₂",
            Self::Oxygen => "O₂",
            Self::Argon => "Ar",
            Self::CarbonDioxide => "CO₂",
            Self::Methane => "CH₄",
            Self::Hydrogen => "H₂",
            Self::Helium => "He",
            Self::SulfurDioxide => "SO₂",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Nitrogen => "Nitrogen",
            Self::Oxygen => "Oxygen",
            Self::Argon => "Argon",
            Self::CarbonDioxide => "Carbon dioxide",
            Self::Methane => "Methane",
            Self::Hydrogen => "Hydrogen",
            Self::Helium => "Helium",
            Self::SulfurDioxide => "Sulphur dioxide",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Nitrogen => {
                "The filler of most air. Hardly warms, except where it is dense and cold (Titan)"
            }
            Self::Oxygen => {
                "From photosynthesis. Makes the ozone layer that keeps twilight blue, and removes smog"
            }
            Self::Argon => "Heavy and inert",
            Self::CarbonDioxide => {
                "The main greenhouse gas of Venus, Mars and Earth. Scatters 2.6 times as much light as air"
            }
            Self::Methane => {
                "Strong greenhouse gas. Absorbs red light, which makes deep air blue (Neptune). Without oxygen it turns to orange smog"
            }
            Self::Hydrogen => {
                "The lightest gas: the air reaches 14 times as high as on Earth. Dense hydrogen keeps heat in. Small worlds lose it"
            }
            Self::Helium => "Light, inert and almost invisible",
            Self::SulfurDioxide => {
                "From volcanoes. Warms, and forms cream clouds of sulphuric acid (Venus)"
            }
        }
    }

    /// In g/mol.
    pub fn molar_mass(self) -> f32 {
        match self {
            Self::Nitrogen => 28.01,
            Self::Oxygen => 32.00,
            Self::Argon => 39.95,
            Self::CarbonDioxide => 44.01,
            Self::Methane => 16.04,
            Self::Hydrogen => 2.016,
            Self::Helium => 4.003,
            Self::SulfurDioxide => 64.07,
        }
    }

    /// Share that a gas gets when it is added to a mix: enough to see what it
    /// does.
    pub fn first_share(self) -> f32 {
        match self {
            Self::Oxygen => 0.2,
            Self::Nitrogen | Self::Hydrogen | Self::Helium => 0.5,
            Self::Argon | Self::CarbonDioxide | Self::Methane => 0.01,
            Self::SulfurDioxide => 1.0e-4,
        }
    }

    /// Light that a molecule scatters relative to air: the square of the
    /// refractivity, with the King correction for its shape.
    fn scattering(self) -> f32 {
        match self {
            Self::Nitrogen => 1.02,
            Self::Oxygen => 0.89,
            Self::Argon => 0.88,
            Self::CarbonDioxide => 2.57,
            Self::Methane => 2.19,
            Self::Hydrogen => 0.22,
            Self::Helium => 0.014,
            Self::SulfurDioxide => 5.6,
        }
    }
}

/// Volume shares of the gases, which add up to one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Composition {
    pub n2: f32,
    pub o2: f32,
    pub ar: f32,
    pub co2: f32,
    pub ch4: f32,
    pub h2: f32,
    pub he: f32,
    pub so2: f32,
}

impl Composition {
    pub const EARTH: Self = Self {
        n2: 0.7808,
        o2: 0.2095,
        ar: 0.0093,
        co2: 0.00042,
        ch4: 1.9 * PPM,
        h2: 0.0,
        he: 0.0,
        so2: 0.0,
    };
    pub const MARS: Self = Self {
        n2: 0.028,
        o2: 0.002,
        ar: 0.020,
        co2: 0.95,
        ..Self::NOTHING
    };
    pub const VENUS: Self = Self {
        n2: 0.035,
        co2: 0.96485,
        so2: 150.0 * PPM,
        ..Self::NOTHING
    };
    pub const TITAN: Self = Self {
        n2: 0.949,
        ch4: 0.05,
        h2: 0.001,
        ..Self::NOTHING
    };
    /// Jupiter and Saturn, and the hydrogen air of smaller worlds.
    pub const GIANT: Self = Self {
        h2: 0.86,
        he: 0.137,
        ch4: 0.003,
        ..Self::NOTHING
    };
    /// Mixes to start from.
    pub const EXAMPLES: [(&'static str, Self); 5] = [
        ("EARTH", Self::EARTH),
        ("MARS", Self::MARS),
        ("VENUS", Self::VENUS),
        ("TITAN", Self::TITAN),
        ("JOVIAN", Self::GIANT),
    ];
    const NOTHING: Self = Self {
        n2: 0.0,
        o2: 0.0,
        ar: 0.0,
        co2: 0.0,
        ch4: 0.0,
        h2: 0.0,
        he: 0.0,
        so2: 0.0,
    };

    pub fn share(&self, gas: Gas) -> f32 {
        match gas {
            Gas::Nitrogen => self.n2,
            Gas::Oxygen => self.o2,
            Gas::Argon => self.ar,
            Gas::CarbonDioxide => self.co2,
            Gas::Methane => self.ch4,
            Gas::Hydrogen => self.h2,
            Gas::Helium => self.he,
            Gas::SulfurDioxide => self.so2,
        }
    }

    fn share_mut(&mut self, gas: Gas) -> &mut f32 {
        match gas {
            Gas::Nitrogen => &mut self.n2,
            Gas::Oxygen => &mut self.o2,
            Gas::Argon => &mut self.ar,
            Gas::CarbonDioxide => &mut self.co2,
            Gas::Methane => &mut self.ch4,
            Gas::Hydrogen => &mut self.h2,
            Gas::Helium => &mut self.he,
            Gas::SulfurDioxide => &mut self.so2,
        }
    }

    fn sum(&self, value: impl Fn(Gas) -> f32) -> f32 {
        Gas::ALL.iter().map(|&gas| value(gas)).sum()
    }

    /// Gives `gas` a share and takes it from, or hands it to, the others in
    /// proportion. A gas that is alone keeps all of the air.
    pub fn set_share(&mut self, gas: Gas, share: f32) {
        let others = self.sum(|other| if other == gas { 0.0 } else { self.share(other) });
        if others <= 0.0 {
            *self.share_mut(gas) = 1.0;
            return;
        }
        let share = share.clamp(0.0, 1.0);
        for other in Gas::ALL {
            *self.share_mut(other) *= (1.0 - share) / others;
        }
        *self.share_mut(gas) = share;
    }

    /// The same mix with shares that add up to one; `None` when there is
    /// nothing in it or a share is not a positive number.
    pub fn normalized(&self) -> Option<Self> {
        let valid = Gas::ALL
            .iter()
            .all(|&gas| self.share(gas).is_finite() && self.share(gas) >= 0.0);
        let total = self.sum(|gas| self.share(gas));
        if !valid || !total.is_finite() || total <= 0.0 {
            return None;
        }
        let mut mix = *self;
        // Shares that already add up stay as they are, to the last digit.
        if (total - 1.0).abs() > 1.0e-4 {
            for gas in Gas::ALL {
                *mix.share_mut(gas) /= total;
            }
        }
        Some(mix)
    }

    /// In g/mol.
    pub fn molar_mass(&self) -> f32 {
        self.sum(|gas| self.share(gas) * gas.molar_mass())
    }

    /// Scale height of this air relative to Earth's at the same temperature
    /// and gravity.
    pub fn relative_scale_height(&self) -> f32 {
        EARTH_MOLAR_MASS / self.molar_mass()
    }

    /// Light scattered per bar relative to Earth's air.
    pub fn relative_scattering(&self) -> f32 {
        self.sum(|gas| self.share(gas) * gas.scattering())
    }

    /// Ozone column relative to Earth's. It falls far more slowly than the
    /// oxygen it is made of.
    pub fn ozone(&self, pressure_bar: f32) -> f32 {
        let oxygen = self.o2 * pressure_bar;
        if oxygen < 1.0e-5 {
            return 0.0;
        }
        (oxygen / EARTH_OXYGEN_BAR).powf(0.3).min(1.5)
    }

    /// Haze that sunlight makes from these gases, and its tint: organic smog
    /// where methane rivals carbon dioxide without oxygen to burn it
    /// (Trainer et al. 2006), sulphuric acid from volcanic gas.
    pub fn haze(&self, pressure_bar: f32) -> (f32, f32) {
        let air = ramp(0.001, 0.1, pressure_bar);
        let reduced = 1.0 - ramp(1.0e-5, 1.0e-3, self.o2);
        let smog = 0.30
            * ramp(0.1, 0.6, self.ch4 / self.co2.max(1.0e-9))
            * ramp(1.0e-4, 1.0e-2, self.ch4)
            // Hydrogen turns the fragments of methane back into methane.
            * (1.0 - ramp(0.1, 0.5, self.h2))
            * reduced;
        let acid = 0.85 * ramp(5.0e-6, 5.0e-3, self.so2 * pressure_bar);
        let (haze, tint) = if smog > acid {
            (smog, 1.0)
        } else {
            (acid, 0.0)
        };
        (haze * air, tint)
    }

    /// Infrared optical depth of the dry gases at a mean surface temperature.
    fn greenhouse_depth(&self, pressure_bar: f32, temperature_k: f32) -> f32 {
        let partial = |share: f32| share * pressure_bar;
        // A trace gas in dense air absorbs over wider lines.
        let co2 = if self.co2 > 0.0 {
            2.97 * partial(self.co2).powf(0.614) * self.co2.powf(-0.3)
        } else {
            0.0
        };
        // The bands of trace gases fill up: twice the gas is far from twice
        // the warming.
        let trace = |strength: f32, bar: f32| {
            let root = bar.max(0.0).sqrt();
            strength * root / (1.0 + root / 0.032)
        };
        let methane = trace(11.0, partial(self.ch4));
        let sulfur = trace(30.0, partial(self.so2));
        // Colliding molecules absorb, mostly where air is dense and cold.
        let nitrogen = 0.27 * partial(self.n2).powi(2) * (94.0 / temperature_k).powi(3);
        let hydrogen = 0.2 * partial(self.h2).powf(0.8);
        co2 + methane + sulfur + nitrogen + hydrogen
    }

    /// Mean surface temperature in K under this air. `humidity` is the supply
    /// of water vapour, 1 with an ocean, which doubles most changes.
    pub fn surface_temperature_k(
        &self,
        equilibrium_k: f32,
        pressure_bar: f32,
        humidity: f32,
    ) -> f32 {
        const ROUNDS: usize = 60;
        /// Vapour holds up to `MOST_VAPOUR`; at 288 K it makes up what the
        /// other gases of Earth leave.
        const VAPOUR: f32 = 0.807;
        const MOST_VAPOUR: f32 = 1.8;
        let mut temperature = equilibrium_k;
        for _ in 0..ROUNDS {
            let vapour = VAPOUR * ((temperature - 288.0) / 50.0).exp();
            // Its bands fill up too, which keeps hot oceans from running away.
            let vapour = humidity * vapour / (1.0 + vapour / MOST_VAPOUR);
            let depth = self.greenhouse_depth(pressure_bar, temperature) + vapour;
            let warmed = equilibrium_k * (1.0 + 0.75 * depth).powf(0.25);
            temperature += 0.5 * (warmed - temperature);
        }
        temperature
    }

    /// This air with the share of carbon dioxide that keeps the surface at a
    /// temperature, as weathering of rock does on worlds with oceans. The
    /// nearest possible share where none gets there.
    pub fn balanced_for(
        &self,
        surface_k: f32,
        equilibrium_k: f32,
        pressure_bar: f32,
        humidity: f32,
    ) -> Self {
        const ROUNDS: usize = 24;
        let with = |log_share: f32| {
            let mut air = *self;
            air.set_share(Gas::CarbonDioxide, log_share.exp());
            air
        };
        let (mut low, mut high) = (PPM.ln(), 0.9f32.ln());
        for _ in 0..ROUNDS {
            let middle = 0.5 * (low + high);
            let reached = with(middle).surface_temperature_k(equilibrium_k, pressure_bar, humidity);
            if reached < surface_k {
                low = middle;
            } else {
                high = middle;
            }
        }
        with(0.5 * (low + high))
    }

    /// The main gases with their shares, such as "N₂ 78% O₂ 21%".
    pub fn summary(&self) -> String {
        let mut gases = Gas::ALL;
        gases.sort_by(|&a, &b| self.share(b).total_cmp(&self.share(a)));
        let shown: Vec<String> = gases
            .into_iter()
            .take(2)
            .filter(|&gas| self.share(gas) >= 0.005)
            .map(|gas| format!("{} {:.0}%", gas.formula(), self.share(gas) * 100.0))
            .collect();
        shown.join("  ")
    }

    /// What keeps this air from lasting, if anything.
    pub fn instability(&self, escape_velocity_kms: f32, equilibrium_k: f32) -> Option<String> {
        // A gas survives billions of years below a sixth of the escape
        // velocity, in upper air some three times as hot as the planet.
        let upper_air_k = 3.0 * equilibrium_k;
        let lost = [Gas::Hydrogen, Gas::Helium, Gas::Methane, Gas::Nitrogen]
            .into_iter()
            .filter(|&gas| self.share(gas) > 0.01)
            .find(|gas| {
                let thermal = (3.0 * 8.314 * upper_air_k / (gas.molar_mass() * 1.0e-3)).sqrt();
                thermal * 1.0e-3 > escape_velocity_kms / 6.0
            });
        if let Some(gas) = lost {
            return Some(format!("{} escapes to space from here", gas.name()));
        }
        if self.o2 > 0.01 && self.ch4 + self.h2 > 0.02 {
            return Some("Oxygen burns with methane and hydrogen".to_owned());
        }
        if self.o2 > 0.01 && self.ch4 > 1.0e-3 {
            return Some("Only life keeps oxygen and methane together".to_owned());
        }
        None
    }
}

/// Share as text: percent, or ppm for traces.
pub fn format_share(share: f64) -> String {
    match share {
        share if share <= 0.0 => "0%".to_owned(),
        share if share < 0.001 => format!("{:.0} ppm", (share * 1.0e6).max(1.0)),
        share if share < 0.1 => format!("{}%", format_number(share * 100.0, 2)),
        share => format!("{}%", format_number(share * 100.0, 1)),
    }
}

/// Reads "5", "5%" and "400 ppm"; a bare number means percent.
pub fn parse_share(text: &str) -> Option<f64> {
    let text = text.trim();
    let (number, unit) = match text.strip_suffix("ppm") {
        Some(number) => (number, 1.0e-6),
        None => (text.strip_suffix('%').unwrap_or(text), 0.01),
    };
    number.trim().parse().ok().map(|number: f64| number * unit)
}

/// Smooth step between two values on a logarithmic scale.
fn ramp(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value.max(1.0e-12) / low).ln() / (high / low).ln()).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greenhouse_tells_the_solar_system_apart() {
        for (name, air, equilibrium, pressure, humidity, measured, tolerance) in [
            ("Earth", Composition::EARTH, 255.0, 1.0, 1.0, 288.0, 2.0),
            ("Venus", Composition::VENUS, 232.0, 92.0, 0.0, 737.0, 200.0),
            ("Mars", Composition::MARS, 210.0, 0.006, 0.0, 214.0, 4.0),
            ("Titan", Composition::TITAN, 83.0, 1.47, 0.0, 94.0, 4.0),
        ] {
            let surface = air.surface_temperature_k(equilibrium, pressure, humidity);
            assert!(
                (surface - measured).abs() < tolerance,
                "{name}: {surface} K, measured {measured} K"
            );
        }
    }

    #[test]
    fn twice_the_carbon_dioxide_warms_earth_by_about_three_degrees() {
        let mut doubled = Composition::EARTH;
        doubled.set_share(Gas::CarbonDioxide, 2.0 * Composition::EARTH.co2);
        let warming = doubled.surface_temperature_k(255.0, 1.0, 1.0)
            - Composition::EARTH.surface_temperature_k(255.0, 1.0, 1.0);
        assert!((2.0..5.0).contains(&warming), "{warming} K");
    }

    #[test]
    fn shares_always_add_up() {
        let mut air = Composition::EARTH;
        for (gas, share) in [
            (Gas::Methane, 0.4),
            (Gas::Nitrogen, 0.0),
            (Gas::Hydrogen, 0.999),
            (Gas::Oxygen, 0.0),
            (Gas::SulfurDioxide, 1.0),
        ] {
            air.set_share(gas, share);
            let total = air.sum(|gas| air.share(gas));
            assert!((total - 1.0).abs() < 1.0e-5, "{gas:?}: {total}");
            assert_eq!(air.share(gas), share);
        }
        air.set_share(Gas::SulfurDioxide, 0.2);
        assert_eq!(air.so2, 1.0, "the last gas is all the air there is");
        assert_eq!(Composition::NOTHING.normalized(), None);
        assert_eq!(
            Composition::EARTH.normalized(),
            Some(Composition::EARTH),
            "a complete mix stays as it is"
        );
    }

    #[test]
    fn light_gases_reach_high_and_scatter_little() {
        let hydrogen = Composition {
            h2: 1.0,
            ..Composition::NOTHING
        };
        assert!((hydrogen.relative_scale_height() - 14.4).abs() < 0.1);
        assert!(hydrogen.relative_scattering() < 0.3);
        assert!((Composition::EARTH.relative_scale_height() - 1.0).abs() < 0.01);
        assert!((Composition::EARTH.relative_scattering() - 1.0).abs() < 0.02);
        assert!(Composition::VENUS.relative_scattering() > 2.0);
    }

    #[test]
    fn methane_smog_needs_air_without_oxygen() {
        let (smog, tint) = Composition::TITAN.haze(1.47);
        assert!(smog > 0.2 && tint == 1.0, "{smog} {tint}");
        let mut burning = Composition::TITAN;
        burning.set_share(Gas::Oxygen, 0.2);
        assert_eq!(burning.haze(1.47).0, 0.0);
        assert_eq!(Composition::EARTH.haze(1.0).0, 0.0);
        assert_eq!(Composition::MARS.haze(0.006).0, 0.0);
        let (acid, tint) = Composition::VENUS.haze(92.0);
        assert!(acid > 0.7 && tint == 0.0, "{acid} {tint}");
        assert!(Composition::EARTH.ozone(1.0) > 0.95);
        assert_eq!(Composition::VENUS.ozone(92.0), 0.0);
    }

    #[test]
    fn shares_read_back_as_written() {
        for (text, share) in [("400 ppm", 0.0004), ("5", 0.05), ("2.00%", 0.02)] {
            let read = parse_share(text).expect("a share");
            assert!((read - share).abs() < 1.0e-9, "{text}: {read}");
        }
        assert_eq!(parse_share("much"), None);
        assert_eq!(format_share(0.0004), "400 ppm");
        assert_eq!(format_share(0.78), "78.0%");
        assert_eq!(format_share(0.7808), "78.08%");
    }

    #[test]
    fn small_warm_worlds_lose_hydrogen() {
        let air = Composition::GIANT;
        assert!(air.instability(11.2, 255.0).is_some(), "Earth");
        assert_eq!(air.instability(59.5, 110.0), None, "Jupiter");
        assert_eq!(Composition::EARTH.instability(11.2, 255.0), None);
    }
}
