use crate::gases::Composition;
use crate::star::{self, Star};

/// User-facing planet parameters that drive the entire generation pipeline.
#[derive(Debug, Clone)]
pub struct PlanetParams {
    /// Distance from the star in AU (0.1 - 50.0)
    pub star_distance_au: f32,
    /// What kind of star it is; the default is the Sun.
    pub star: Star,
    /// Planet mass in Earth masses (0.01 - 4000, giants above a few)
    pub mass_earth: f32,
    /// Stellar metallicity [Fe/H] in dex (-1.0 to 1.0)
    pub metallicity: f32,
    /// Axial tilt in degrees (0 - 90)
    pub axial_tilt_deg: f32,
    /// Rotation period in hours (1.0 - 1000.0)
    pub rotation_period_h: f32,
    /// Random seed for procedural generation
    pub seed: u32,
}

impl Default for PlanetParams {
    /// Earth-like defaults
    fn default() -> Self {
        Self {
            star_distance_au: 1.0,
            star: Star::default(),
            mass_earth: 1.0,
            metallicity: 0.0,
            axial_tilt_deg: 23.4,
            rotation_period_h: 24.0,
            seed: 42,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValidationError {
    pub field: &'static str,
    pub message: String,
}

impl PlanetParams {
    /// Distance from a star like the Sun that gives the same light. Climate,
    /// air and planet type follow from it.
    pub fn sunlike_distance_au(&self) -> f32 {
        self.star.sunlike_distance_au(self.star_distance_au)
    }

    pub fn validate(&self) -> Result<(), Vec<ValidationError>> {
        let mut errors = Vec::new();

        if self.star_distance_au <= 0.0 || self.star_distance_au > 100.0 {
            errors.push(ValidationError {
                field: "star_distance_au",
                message: format!("must be in (0, 100] AU, got {}", self.star_distance_au),
            });
        }

        let hottest = 2.0 * star::HOTTEST_K;
        if !(1000.0..=hottest).contains(&self.star.temperature_k) {
            errors.push(ValidationError {
                field: "star_temperature_k",
                message: format!(
                    "must be in [1000, {hottest}] K, got {}",
                    self.star.temperature_k
                ),
            });
        }

        if !(0.001..=2000.0).contains(&self.star.radius()) {
            errors.push(ValidationError {
                field: "star_radius",
                message: format!(
                    "must be in [0.001, 2000] solar radii, got {}",
                    self.star.radius()
                ),
            });
        }

        if self.mass_earth <= 0.0 || self.mass_earth > MAX_MASS_EARTH {
            errors.push(ValidationError {
                field: "mass_earth",
                message: format!(
                    "must be in (0, {MAX_MASS_EARTH}] Earth masses, got {}",
                    self.mass_earth
                ),
            });
        }

        if self.metallicity < -2.0 || self.metallicity > 2.0 {
            errors.push(ValidationError {
                field: "metallicity",
                message: format!("must be in [-2, 2] dex, got {}", self.metallicity),
            });
        }

        if self.axial_tilt_deg < 0.0 || self.axial_tilt_deg > 180.0 {
            errors.push(ValidationError {
                field: "axial_tilt_deg",
                message: format!("must be in [0, 180] degrees, got {}", self.axial_tilt_deg),
            });
        }

        if self.rotation_period_h <= 0.0 || self.rotation_period_h > 10000.0 {
            errors.push(ValidationError {
                field: "rotation_period_h",
                message: format!(
                    "must be in (0, 10000] hours, got {}",
                    self.rotation_period_h
                ),
            });
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// User overrides for the rocky-surface model. `None` derives the value
/// from physics; `dichotomy` has no physical derivation and defaults to 0.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurfaceOverrides {
    /// Surface pressure in bar.
    pub pressure_bar: Option<f32>,
    /// Tectonics factor [0, 1] (0 = stagnant lid, 1 = vigorous plates).
    pub tectonics: Option<f32>,
    /// Model age of the surface recorded by impact craters, in Gyr.
    pub crater_age_gyr: Option<f32>,
    /// Volcanic plains flooding the lowest basins [0, 1] (lunar maria).
    pub mare_flooding: Option<f32>,
    /// Shield volcanoes and volcanic rises [0, 1] (Tharsis).
    pub shield_volcanism: Option<f32>,
    /// Hemispheric crustal dichotomy [0, 1] (Mars' northern lowlands).
    pub dichotomy: f32,
    /// Wind-blown oxidized dust on the surface and in the air [0, 1].
    pub dust: Option<f32>,
    /// Hydrogen-helium envelope over the core [0, 1]: 1 is a giant whose
    /// cloud deck hides any surface.
    pub envelope: Option<f32>,
    /// Water-ice crust [0, 1] over the rock of a dry world (icy moons).
    pub ice_crust: Option<f32>,
    /// What the air consists of; `None` follows from distance and pressure.
    pub gases: Option<Composition>,
}

/// Derived planet type from distance and mass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanetType {
    HotRocky,
    Terrestrial,
    IcyRocky,
    /// Hydrogen-helium envelope dominates (Jupiter, Saturn).
    GasGiant,
    /// Envelope over a large water-ammonia-methane mantle (Uranus, Neptune).
    IceGiant,
}

/// Tectonic regime based on Rayleigh number and water content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TectonicRegime {
    PlateTectonics,
    StagnantLid,
}

/// Atmosphere type derived from planet properties.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AtmosphereType {
    None,
    ThinCO2,
    ThickCO2,
    Nitrogen,
}

/// Properties derived from PlanetParams using planetary science rules.
#[derive(Debug, Clone)]
pub struct DerivedProperties {
    pub planet_type: PlanetType,
    pub tectonic_regime: TectonicRegime,
    /// Continuous tectonics factor [0, 1]: 0 = stagnant lid, 1 = vigorous plate tectonics
    pub tectonics_factor: f32,
    pub atmosphere_type: AtmosphereType,
    /// Continuous atmosphere strength [0, 1]
    pub atmosphere_strength: f32,
    /// Surface gravity in m/s² (assuming rocky composition)
    pub surface_gravity: f32,
    /// Rocky-planet radius in kilometers, using R ∝ M^0.27.
    pub radius_km: f32,
    /// Sidereal rotation rate in radians per second.
    pub rotation_rate_rad_s: f32,
    /// Heuristic surface pressure in bar (1.0 = Earth-like). Unlike
    /// `atmosphere_strength`, this is not a normalized score and may exceed 1 bar.
    pub surface_pressure_bar: f32,
    /// Global-reference surface temperature in °C
    pub base_temperature_c: f32,
    /// Water inventory/sea-level control (0.0 - 1.0), not measured surface coverage.
    pub ocean_fraction: f32,
    /// Surface age factor (0.0 = young/active, 1.0 = old/inactive)
    pub surface_age: f32,
    /// Frost line distance in AU for the star
    pub frost_line_au: f32,
    /// MMSN isolation mass at this distance
    pub isolation_mass: f32,
    /// Escape velocity in km/s (rocky composition, R ∝ M^0.27).
    pub escape_velocity_kms: f32,
    /// log10 of insolation over the cosmic-shoreline insolation for this
    /// escape velocity (Zahnle & Catling 2017): below about -0.5 an
    /// atmosphere is retained in full, Mars sits near 0, the Moon near +1.8.
    pub shoreline: f32,
    /// Liquid surface water possible [0, 1]: needs pressure above water's
    /// triple point (6.1 mbar). `ocean_fraction` already includes it.
    pub liquid_water: f32,
    /// Water inventory held as ice because it cannot stay liquid (polar caps).
    pub water_ice: f32,
    /// 1 = stagnant lid (no plates), 0 = active plate tectonics.
    pub stagnant_lid: f32,
    /// Model age of the surface as recorded by impact craters, in Gyr.
    pub crater_age_gyr: f32,
    /// Crater degradation by an atmosphere and water [0, 1].
    pub crater_erosion: f32,
    /// Volcanic plains flooding basins [0, 1].
    pub mare_flooding: f32,
    /// Shield volcanoes and volcanic rises [0, 1].
    pub shield_volcanism: f32,
    /// Hemispheric crustal dichotomy [0, 1].
    pub dichotomy: f32,
    /// Oxidized dust on the surface and in the air [0, 1].
    pub dust: f32,
    /// Airless surface [0, 1]: space-weathered regolith and its photometry.
    pub airless: f32,
    /// Gas envelope [0, 1]; 0 for every rocky world, 1 for a giant.
    pub envelope: f32,
    /// Ice giant [0, 1] (Uranus, Neptune) as opposed to a gas giant
    /// (Jupiter, Saturn): shallow jets, a retrograde equator, methane colour.
    pub ice_giant: f32,
    /// Giant effective temperature in K, absorbed starlight plus internal
    /// heat; picks the visible cloud deck (Sudarsky et al. 2000).
    pub giant_temperature_k: f32,
    /// Water-ice crust [0, 1]: a dry world formed beyond the frost line
    /// shows ice instead of silicate regolith (Europa, Ganymede, Callisto).
    pub ice_crust: f32,
    /// What the air consists of. A world on AUTO shows the mix that fits its
    /// climate; only a mix the user chose changes the planet.
    pub gases: Composition,
    pub gases_chosen: bool,
}

impl DerivedProperties {
    /// Angle in radians by which the air bends a ray that enters it, grazes
    /// the ground and leaves again: 1.2° on Earth, twice the lift of a setting
    /// sun. Capped for dense air, whose lower part no ray gets through.
    pub fn refraction(&self) -> f32 {
        /// Refractive index of Earth's air at the ground, less 1.
        const EARTH_REFRACTIVITY: f32 = 2.9e-4;
        let heights = self.radius_km / self.rayleigh_scale_height_km();
        let refractivity = EARTH_REFRACTIVITY * self.rayleigh_density().clamp(0.0, 3.0);
        refractivity * (std::f32::consts::TAU * heights).sqrt()
    }

    /// Isothermal molecular scale height, calibrated to terrestrial air.
    /// A chosen gas mix stretches or shrinks it by its molar mass.
    pub fn rayleigh_scale_height_km(&self) -> f32 {
        let rocky = (8.0
            * ((self.base_temperature_c + 273.15).max(80.0) / 288.15)
            * (9.81 / self.surface_gravity.max(0.1)))
        .clamp(1.0, 80.0);
        let rocky = if self.gases_chosen {
            (rocky * self.gases.relative_scale_height()).clamp(1.0, 400.0)
        } else {
            rocky
        };
        if self.envelope <= 0.0 {
            return rocky;
        }
        // H = RT / (mu g) for hydrogen-helium (mu 2.3) or methane-richer
        // ice-giant air (mu 2.6) at the 1 bar level.
        let molar_mass = 2.3 + 0.3 * self.ice_giant;
        let giant = (8.314 * (self.base_temperature_c + 273.15).max(30.0)
            / (molar_mass * self.surface_gravity.max(0.1)))
        .clamp(1.0, 400.0);
        rocky + (giant - rocky) * self.envelope
    }

    /// Rayleigh density for the preview's Earth-calibrated sky, in bar of
    /// Earth air. Rocky worlds use their surface pressure. A giant's deck
    /// colours are calibrated to measured disk albedos, which already hold
    /// the gas above the deck, so its sky only adds a thin limb haze:
    /// vertical optical depth ~0.05 in blue over its scale height.
    pub fn rayleigh_density(&self) -> f32 {
        if self.envelope <= 0.0 {
            return self.surface_pressure_bar;
        }
        let giant = GIANT_LIMB_TAU / (RAYLEIGH_BLUE_PER_KM * self.rayleigh_scale_height_km());
        self.surface_pressure_bar + (giant - self.surface_pressure_bar) * self.envelope
    }

    /// Shell cutoff after twelve e-foldings (not the density scale height).
    pub fn atmosphere_shell_height(&self) -> f32 {
        12.0 * self.rayleigh_scale_height_km() / self.radius_km.max(1.0)
    }

    /// Derive planet properties from user parameters using planetary science rules.
    pub fn from_params(params: &PlanetParams) -> Self {
        Self::from_params_with(params, &SurfaceOverrides::default())
    }

    /// As `from_params`, with the rocky-surface overrides applied.
    pub fn from_params_with(params: &PlanetParams, overrides: &SurfaceOverrides) -> Self {
        let mass = params.mass_earth;
        let distance = params.sunlike_distance_au();
        let frost_line_au = compute_frost_line(params.metallicity);
        let planet_type = classify_planet(distance, frost_line_au);
        let envelope = overrides
            .envelope
            .map(|e| e.clamp(0.0, 1.0))
            .unwrap_or_else(|| smoothstep(GIANT_ONSET_MASS, GIANT_FULL_MASS, mass));
        let mut surface_gravity = compute_surface_gravity(mass);
        let mut radius_km = 6371.0 * mass.powf(0.27);
        if envelope > 0.0 {
            // Log-blend toward the giant mass-radius relation, gravity at 1 bar.
            radius_km *= (giant_radius_earth(mass) / mass.powf(0.27)).powf(envelope);
            let radius_earth = radius_km / 6371.0;
            surface_gravity = 9.81 * mass / (radius_earth * radius_earth);
        }
        let rotation_rate_rad_s = std::f32::consts::TAU / (params.rotation_period_h * 3600.0);
        let tectonics_factor = overrides
            .tectonics
            .map(|t| t.clamp(0.0, 1.0))
            .unwrap_or_else(|| compute_tectonics_factor(mass, distance, surface_gravity));
        let tectonic_regime = if tectonics_factor > 0.5 {
            TectonicRegime::PlateTectonics
        } else {
            TectonicRegime::StagnantLid
        };
        let atmosphere_strength = compute_atmosphere_strength(mass, distance);

        // The retention heuristic sets an inventory; escape below the cosmic
        // shoreline strips it. The greenhouse follows the retained pressure.
        let escape_velocity_kms = 11.186 * mass.powf(0.365);
        let shoreline = cosmic_shoreline(escape_velocity_kms, distance);
        let retained_pressure = compute_surface_pressure_bar(atmosphere_strength, mass, distance);
        let surface_pressure_bar = overrides
            .pressure_bar
            .map(|p| p.clamp(0.0, MAX_PRESSURE_BAR))
            .unwrap_or_else(|| retained_pressure * escape_retention(shoreline));
        let greenhouse_scale = if retained_pressure > 0.0 {
            (surface_pressure_bar / retained_pressure).sqrt().min(10.0)
        } else {
            surface_pressure_bar.sqrt().min(10.0)
        };
        let atmosphere_type = if surface_pressure_bar < AIRLESS_PRESSURE_BAR {
            AtmosphereType::None
        } else if overrides.pressure_bar.is_some() {
            classify_pressure(surface_pressure_bar, planet_type)
        } else {
            classify_atmosphere(atmosphere_strength, planet_type)
        };
        let chosen_gases = overrides.gases.and_then(|gases| gases.normalized());
        let atmosphere_type = match chosen_gases {
            Some(gases) if atmosphere_type != AtmosphereType::None => {
                classify_gases(&gases, surface_pressure_bar)
            }
            _ => atmosphere_type,
        };
        let ice_giant = 1.0 - smoothstep(ICE_GIANT_MASS, GAS_GIANT_MASS, mass);
        let giant_temperature_k = giant_effective_temperature(distance, mass);
        let mut base_temperature_c =
            compute_base_temperature(distance, atmosphere_strength, greenhouse_scale);
        let liquid_water = smoothstep(
            TRIPLE_POINT_PRESSURE_BAR,
            5.0 * TRIPLE_POINT_PRESSURE_BAR,
            surface_pressure_bar,
        );
        let gases_chosen = chosen_gases.is_some();
        let auto_type = classify_pressure(surface_pressure_bar, planet_type);
        let auto_gases = |temperature_c: f32| {
            typical_gases(
                auto_type,
                distance,
                surface_pressure_bar,
                liquid_water,
                temperature_c,
            )
        };
        let gases = if let Some(gases) = chosen_gases {
            // The change of the greenhouse from the air this world would have.
            let equilibrium_k = equilibrium_temperature_k(distance);
            let warmth = |air: &Composition| {
                air.surface_temperature_k(equilibrium_k, surface_pressure_bar, liquid_water)
            };
            base_temperature_c += warmth(&gases) - warmth(&auto_gases(base_temperature_c));
            gases
        } else if envelope >= 0.5 {
            Composition::GIANT
        } else {
            auto_gases(base_temperature_c)
        };
        if envelope > 0.0 {
            // The 1 bar level sits ~1.3 T_eff below the radiating layer
            // (165 K on Jupiter, 134 K Saturn, 76 K Uranus).
            let giant = 1.3 * giant_temperature_k - 273.15;
            base_temperature_c += (giant - base_temperature_c) * envelope;
        }
        let water_inventory =
            compute_ocean_fraction(distance, mass, base_temperature_c, frost_line_au);
        let ocean_fraction = water_inventory * liquid_water;
        let water_ice = water_inventory * (1.0 - liquid_water);
        let surface_age = compute_surface_age(tectonics_factor, mass);
        let isolation_mass = compute_isolation_mass(distance);

        // Rocky-surface history. Stagnant-lid crusts keep their impact
        // record for billions of years; resurfacing grows with mass.
        let stagnant_lid = 1.0 - smoothstep(0.2, 0.6, tectonics_factor);
        let crater_age_gyr = overrides
            .crater_age_gyr
            .map(|age| age.clamp(0.0, MAX_CRATER_AGE_GYR))
            .unwrap_or(
                MAX_CRATER_AGE_GYR * stagnant_lid * (1.1 - 0.35 * mass.sqrt()).clamp(0.3, 1.0),
            );
        let crater_erosion = (((surface_pressure_bar / AIRLESS_PRESSURE_BAR).max(1.0)).log10()
            / 3.0)
            .clamp(0.0, 1.0);
        // Larger bodies stay hot long enough to build shields from a few
        // long-lived vents (Tharsis) instead of flooding basins (lunar maria).
        let shield_growth = smoothstep(0.02, 0.15, mass);
        let mare_flooding = overrides
            .mare_flooding
            .map(|m| m.clamp(0.0, 1.0))
            .unwrap_or(
                stagnant_lid * (0.12 + 0.6 * mass.sqrt()).min(0.6) * (1.0 - 0.7 * shield_growth),
            );
        let shield_volcanism = overrides
            .shield_volcanism
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(stagnant_lid * shield_growth);
        // Thin air lifts dust planet-wide without rain to wash it out.
        let dust = overrides.dust.map(|d| d.clamp(0.0, 1.0)).unwrap_or(
            smoothstep(
                AIRLESS_PRESSURE_BAR,
                4.0 * AIRLESS_PRESSURE_BAR,
                surface_pressure_bar,
            ) * (1.0 - smoothstep(0.05, 0.5, surface_pressure_bar)),
        );
        let airless = 1.0
            - smoothstep(
                0.1 * AIRLESS_PRESSURE_BAR,
                AIRLESS_PRESSURE_BAR,
                surface_pressure_bar,
            );

        // Bodies that formed well beyond the frost line are ice-rich; where
        // no liquid water or air hides it, the crust is ice.
        let ice_crust = overrides
            .ice_crust
            .map(|i| i.clamp(0.0, 1.0))
            .unwrap_or_else(|| smoothstep(1.2, 1.8, distance / frost_line_au) * (1.0 - envelope));
        // Oxidized silicate dust needs a silicate surface.
        let dust = if ice_crust > 0.0 && overrides.dust.is_none() {
            dust * (1.0 - ice_crust)
        } else {
            dust
        };
        let mut derived = Self {
            planet_type,
            tectonic_regime,
            tectonics_factor,
            atmosphere_type,
            atmosphere_strength,
            surface_gravity,
            radius_km,
            rotation_rate_rad_s,
            surface_pressure_bar,
            base_temperature_c,
            ocean_fraction,
            surface_age,
            frost_line_au,
            isolation_mass,
            escape_velocity_kms,
            shoreline,
            liquid_water,
            water_ice,
            stagnant_lid,
            crater_age_gyr,
            crater_erosion,
            mare_flooding,
            shield_volcanism,
            dichotomy: overrides.dichotomy.clamp(0.0, 1.0),
            dust,
            airless,
            envelope,
            ice_giant,
            giant_temperature_k,
            ice_crust,
            gases,
            gases_chosen,
        };
        if envelope > 0.0 {
            derived.cover_with_envelope(overrides);
        }
        if envelope >= 0.5 {
            derived.planet_type = if ice_giant >= 0.5 {
                PlanetType::IceGiant
            } else {
                PlanetType::GasGiant
            };
        }
        derived
    }

    /// A giant's envelope hides the solid surface: no oceans, ice, craters
    /// or regolith show through it, and the pressure becomes the 1 bar
    /// reference level unless overridden. Partial envelopes fade them.
    fn cover_with_envelope(&mut self, overrides: &SurfaceOverrides) {
        let keep = 1.0 - self.envelope;
        if overrides.pressure_bar.is_none() {
            self.surface_pressure_bar += (1.0 - self.surface_pressure_bar) * self.envelope;
        }
        self.ocean_fraction *= keep;
        self.liquid_water *= keep;
        self.water_ice *= keep;
        self.stagnant_lid *= keep;
        self.crater_age_gyr *= keep;
        self.mare_flooding *= keep;
        self.shield_volcanism *= keep;
        self.dichotomy *= keep;
        self.dust *= keep;
        self.airless *= keep;
    }
}

/// Water's triple point: below it liquid water boils or freezes away.
pub const TRIPLE_POINT_PRESSURE_BAR: f32 = 0.0061;
/// Below this an atmosphere neither weathers nor shields the surface.
pub const AIRLESS_PRESSURE_BAR: f32 = 0.001;
pub const MAX_PRESSURE_BAR: f32 = 100.0;
/// Oldest crater record: the end of the heavy bombardment, as on lunar highlands.
pub const MAX_CRATER_AGE_GYR: f32 = 4.4;
/// Heaviest planet: about 12.6 Jupiter masses, where deuterium burning
/// makes a brown dwarf.
pub const MAX_MASS_EARTH: f32 = 4000.0;
/// Envelope onset and completion: most planets above ~1.6 R⊕ (4-6 M⊕)
/// are not rocky (Rogers 2015); Chen & Kipping (2017) place the
/// Terran-Neptunian break at 2 M⊕.
pub const GIANT_ONSET_MASS: f32 = 3.0;
pub const GIANT_FULL_MASS: f32 = 5.0;
/// Ice giants (Uranus 14.5, Neptune 17 M⊕) give way to gas giants (Saturn
/// 95 M⊕) as the hydrogen-helium share of the mass grows.
pub const ICE_GIANT_MASS: f32 = 30.0;
pub const GAS_GIANT_MASS: f32 = 90.0;
/// Blue Rayleigh extinction of Earth air at 1 bar per km, as the preview
/// sky uses it, and the giants' limb-haze optical depth.
const RAYLEIGH_BLUE_PER_KM: f32 = 0.0331;
const GIANT_LIMB_TAU: f32 = 0.05;

/// Giant radius in Earth radii: Chen & Kipping's (2017) Neptunian branch
/// R ∝ M^0.59 and Jovian branch R ∝ M^-0.04, joined by a smooth minimum.
/// Uranus 3.9 (4.0), Neptune 4.3 (3.9), Saturn 9.9 (9.45), Jupiter 11.1 (11.2).
fn giant_radius_earth(mass_earth: f32) -> f32 {
    let neptunian = 1.21 * (mass_earth / 2.0).powf(0.589);
    let jovian = 11.2 * (mass_earth / 318.0).powf(-0.04);
    (neptunian.powi(-4) + jovian.powi(-4)).powf(-0.25)
}

/// Effective temperature of a giant: T_eff⁴ = T_eq⁴ + T_int⁴ with a Bond
/// albedo of 0.34 and internal heat T_int ≈ 100 K (M / M_J)^0.3, which
/// gives Jupiter 125 K (124), Saturn 88 K (95), Uranus 60 K (59) and
/// Neptune 52 K (59) (Guillot 2005).
fn giant_effective_temperature(distance_au: f32, mass_earth: f32) -> f32 {
    let equilibrium = 251.0 / distance_au.sqrt();
    let internal = 100.0 * (mass_earth / 318.0).powf(0.3);
    (equilibrium.powi(4) + internal.powi(4)).powf(0.25)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// log10(insolation / shoreline insolation). The empirical cosmic shoreline
/// runs as I ∝ v_esc^4 (Zahnle & Catling 2017); it is placed through Mars,
/// whose 6 mbar atmosphere marks the edge of retention.
fn cosmic_shoreline(escape_velocity_kms: f32, distance_au: f32) -> f32 {
    let insolation = 1.0 / (distance_au * distance_au);
    let shoreline_insolation = 0.43 * (escape_velocity_kms / 5.0).powi(4);
    (insolation / shoreline_insolation).log10()
}

/// Fraction of the retained atmosphere left after escape. Exactly 1 well
/// inside the shoreline (Earth, Venus, Titan), 6 mbar out of ~160 at Mars,
/// and vanishing for the Moon and Mercury. A quadratic knee keeps it smooth.
fn escape_retention(shoreline: f32) -> f32 {
    const ONSET: f32 = -0.5;
    const KNEE: f32 = 0.3;
    const DEX_PER_DEX: f32 = 3.87;
    let u = shoreline - ONSET;
    if u <= 0.0 {
        return 1.0;
    }
    let hinge = if u < KNEE {
        u * u / (2.0 * KNEE)
    } else {
        u - 0.5 * KNEE
    };
    10.0_f32.powf(-DEX_PER_DEX * hinge)
}

/// Frost line: water ice condenses beyond this distance.
/// Metallicity shifts it slightly (more metals → closer frost line).
fn compute_frost_line(metallicity: f32) -> f32 {
    // Base frost line ~2.7 AU for solar-type star
    // Metallicity shifts: higher metallicity → slightly closer
    2.7 * (1.0 - 0.1 * metallicity)
}

fn classify_planet(distance_au: f32, frost_line_au: f32) -> PlanetType {
    if distance_au < 0.5 {
        PlanetType::HotRocky
    } else if distance_au < frost_line_au {
        PlanetType::Terrestrial
    } else {
        PlanetType::IcyRocky
    }
}

/// Continuous tectonics factor based on simplified Rayleigh number.
/// Ra ∝ g · ΔT · D³ / (ν · κ). Returns [0, 1].
fn compute_tectonics_factor(mass_earth: f32, distance_au: f32, gravity: f32) -> f32 {
    // Water availability: peaks in habitable zone (centered ~1.0 AU), drops outside
    let water_factor = (-((distance_au - 1.0).powi(2)) / 1.5).exp();

    // Rayleigh proxy: gravity × mass (mantle thickness ∝ mass^0.3)
    let ra_proxy = gravity * mass_earth.powf(0.3) * water_factor;

    // Normalize: Earth (g=9.81, M=1) gives ra_proxy ≈ 9.81 * 1.0 * 0.89 ≈ 8.7
    // Threshold for plate tectonics onset ~5 (corresponds to Ra ~ 10⁶)
    let normalized = (ra_proxy / 5.0).min(2.0);

    // Smooth sigmoid transition
    let x = (normalized - 1.0) * 4.0;
    1.0 / (1.0 + (-x).exp())
}

/// Continuous atmosphere strength based on escape velocity vs thermal velocity.
/// Returns [0, 1]: 0 = no atmosphere, 1 = thick atmosphere.
fn compute_atmosphere_strength(mass_earth: f32, distance_au: f32) -> f32 {
    // v_esc ∝ sqrt(M/R) ∝ M^0.365 (using R ∝ M^0.27)
    let v_esc_factor = mass_earth.powf(0.365);

    // Thermal velocity ∝ sqrt(T) ∝ distance^(-0.25)
    let thermal_factor = distance_au.powf(-0.25);

    // Retention: high v_esc / v_thermal → strong atmosphere
    // Calibrated so Earth (M=1, d=1) gives ~0.7
    let retention = v_esc_factor / thermal_factor * 0.7;
    retention.clamp(0.0, 1.0)
}

/// Estimate atmospheric inventory independently from the bounded retention score.
/// This is intentionally a heuristic, not a composition or climate simulation.
/// Retention is calibrated so the Earth score of 0.7 maps to 1 bar; greater mass
/// can support inventories above one bar instead of hitting the score's ceiling.
fn compute_surface_pressure_bar(
    atmosphere_strength: f32,
    mass_earth: f32,
    distance_au: f32,
) -> f32 {
    let retained_inventory = (atmosphere_strength / 0.7).powf(1.5);
    let volatile_inventory = mass_earth.powf(0.35) * distance_au.powf(0.1);
    (retained_inventory * volatile_inventory).clamp(0.0, 20.0)
}

fn classify_atmosphere(strength: f32, planet_type: PlanetType) -> AtmosphereType {
    if strength < 0.15 {
        AtmosphereType::None
    } else if strength < 0.35 {
        AtmosphereType::ThinCO2
    } else if (planet_type == PlanetType::HotRocky && strength > 0.6) || strength > 0.95 {
        AtmosphereType::ThickCO2
    } else {
        AtmosphereType::Nitrogen
    }
}

/// Atmosphere type for a user-set surface pressure (at least airless):
/// Mars-like thin CO₂ below ~50 mbar, Venus-like thick CO₂ for crushing
/// air, nitrogen-dominated in between.
fn classify_pressure(pressure_bar: f32, planet_type: PlanetType) -> AtmosphereType {
    if pressure_bar < 0.05 {
        AtmosphereType::ThinCO2
    } else if (planet_type == PlanetType::HotRocky && pressure_bar > 5.0) || pressure_bar > 20.0 {
        AtmosphereType::ThickCO2
    } else {
        AtmosphereType::Nitrogen
    }
}

fn classify_gases(gases: &Composition, pressure_bar: f32) -> AtmosphereType {
    if gases.co2 < 0.5 {
        AtmosphereType::Nitrogen
    } else if pressure_bar < 0.05 {
        AtmosphereType::ThinCO2
    } else {
        AtmosphereType::ThickCO2
    }
}

/// The air a world like this has in the solar system. Between Venus and Mars
/// it is Earth's, with the carbon dioxide that explains the temperature.
fn typical_gases(
    atmosphere_type: AtmosphereType,
    distance_au: f32,
    pressure_bar: f32,
    humidity: f32,
    temperature_c: f32,
) -> Composition {
    let equilibrium_k = equilibrium_temperature_k(distance_au);
    match atmosphere_type {
        AtmosphereType::ThinCO2 | AtmosphereType::None => Composition::MARS,
        AtmosphereType::ThickCO2 => Composition::VENUS,
        // Carbon dioxide and water freeze out of air this cold.
        AtmosphereType::Nitrogen if equilibrium_k < 120.0 => Composition::TITAN,
        AtmosphereType::Nitrogen => Composition::EARTH.balanced_for(
            temperature_c + 273.15,
            equilibrium_k,
            pressure_bar,
            humidity,
        ),
    }
}

/// Of a planet that reflects as much light as Earth.
fn equilibrium_temperature_k(distance_au: f32) -> f32 {
    255.0 / distance_au.sqrt()
}

/// Surface gravity: g = GM/R², R ∝ M^0.27, so g ∝ M^0.46
fn compute_surface_gravity(mass_earth: f32) -> f32 {
    9.81 * mass_earth.powf(0.46)
}

/// Temperature with greenhouse feedback (carbonate-silicate cycle approximation).
/// Colder planets accumulate more CO₂ → stronger greenhouse, extending habitable zone.
fn compute_base_temperature(
    distance_au: f32,
    atmosphere_strength: f32,
    greenhouse_scale: f32,
) -> f32 {
    let t_eq_k = equilibrium_temperature_k(distance_au);

    // Greenhouse warming: scales non-linearly with atmosphere strength
    // Calibrated so Earth (strength ~0.7) gets ~33K
    let base_greenhouse = 33.0 * (atmosphere_strength / 0.7).min(1.5).powf(0.7);

    // Carbonate-silicate feedback: colder → more CO₂ accumulates → stronger greenhouse
    // This is the main mechanism that extends the habitable zone outer edge to ~1.7 AU
    let feedback_factor = if t_eq_k < 255.0 {
        // Colder than Earth → greenhouse strengthens significantly (up to 2.5x)
        1.0 + 1.5 * ((255.0 - t_eq_k) / 80.0).min(1.0)
    } else if t_eq_k > 300.0 {
        // Hotter → CO₂ weathered out faster → weaker greenhouse
        1.0 - 0.5 * ((t_eq_k - 300.0) / 100.0).min(1.0)
    } else {
        1.0
    };

    // CO₂ and water freeze out of air this cold (beyond ~3 AU), which leaves
    // the weak greenhouse of nitrogen and methane: 12 K on Titan.
    let vapour = 0.07 + 0.93 * smoothstep(90.0, 150.0, t_eq_k);
    let greenhouse_k = base_greenhouse * feedback_factor * vapour;
    t_eq_k + greenhouse_k * greenhouse_scale - 273.15
}

/// Ocean fraction from water budget model.
/// Water delivery ∝ mass × distance factor (more beyond frost line).
fn compute_ocean_fraction(
    distance_au: f32,
    mass_earth: f32,
    base_temp_c: f32,
    frost_line_au: f32,
) -> f32 {
    // Water delivery: more mass captures more water, proximity to frost line helps
    let frost_proximity = (1.0 - (distance_au / frost_line_au - 0.5).abs()).max(0.0);
    let water_budget = mass_earth.powf(0.5) * (0.3 + 0.7 * frost_proximity);

    // Temperature affects surface water state
    // Cold planets can still have water (frozen or subsurface — Mars had water)
    let temp_factor = if base_temp_c < -80.0 {
        0.15 // Very cold, but some subsurface ice possible
    } else if base_temp_c < -40.0 {
        0.15 + 0.25 * ((base_temp_c + 80.0) / 40.0) // Frozen but present
    } else if base_temp_c < 0.0 {
        0.40 + 0.30 * ((base_temp_c + 40.0) / 40.0) // Partially frozen
    } else if base_temp_c > 200.0 {
        0.0 // Boiled off
    } else if base_temp_c > 80.0 {
        1.0 - 0.8 * ((base_temp_c - 80.0) / 120.0) // Starting to evaporate
    } else {
        1.0 // Liquid water stable
    };

    (water_budget * temp_factor * 0.7).clamp(0.0, 0.85)
}

fn compute_surface_age(tectonics_factor: f32, mass_earth: f32) -> f32 {
    // More tectonically active → younger surface
    let activity = tectonics_factor * mass_earth.powf(0.2);
    1.0 - activity.clamp(0.0, 0.8)
}

/// MMSN isolation mass: maximum planet mass that can form in-situ at given distance.
/// Σ(r) = 1700(r/AU)^(-3/2) g/cm², M_iso ≈ 0.11 (r/AU)^(3/4) M⊕
fn compute_isolation_mass(distance_au: f32) -> f32 {
    // Beyond frost line, surface density jumps 4× → higher isolation mass
    let ice_factor = if distance_au > 2.7 {
        4.0_f32.powf(0.75)
    } else {
        1.0
    };
    0.11 * distance_au.powf(0.75) * ice_factor
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gases::Gas;

    #[test]
    fn default_is_earth_like() {
        let params = PlanetParams::default();
        assert!((params.star_distance_au - 1.0).abs() < 0.01);
        assert!((params.mass_earth - 1.0).abs() < 0.01);
        assert!(params.validate().is_ok());
    }

    #[test]
    fn validation_rejects_negative_mass() {
        let params = PlanetParams {
            mass_earth: -1.0,
            ..Default::default()
        };
        let err = params.validate().unwrap_err();
        assert!(err.iter().any(|e| e.field == "mass_earth"));
    }

    #[test]
    fn validation_rejects_zero_distance() {
        let params = PlanetParams {
            star_distance_au: 0.0,
            ..Default::default()
        };
        assert!(params.validate().is_err());
    }

    #[test]
    fn earth_params_derive_terrestrial() {
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        assert_eq!(derived.planet_type, PlanetType::Terrestrial);
        assert_eq!(derived.tectonic_regime, TectonicRegime::PlateTectonics);
        assert_eq!(derived.atmosphere_type, AtmosphereType::Nitrogen);
        assert!((derived.radius_km - 6371.0).abs() < 0.1);
        assert!((derived.rotation_rate_rad_s - std::f32::consts::TAU / 86400.0).abs() < 1e-9);
        assert!((derived.surface_pressure_bar - 1.0).abs() < 1e-6);
    }

    #[test]
    fn pressure_is_not_capped_by_retention_score() {
        // A rocky super-Earth: without the envelope a 10 M⊕ world would be
        // a sub-Neptune.
        let derived = DerivedProperties::from_params_with(
            &PlanetParams {
                mass_earth: 10.0,
                ..Default::default()
            },
            &SurfaceOverrides {
                envelope: Some(0.0),
                ..Default::default()
            },
        );
        assert_eq!(derived.atmosphere_strength, 1.0);
        assert!(derived.surface_pressure_bar > 1.0);
    }

    #[test]
    fn earth_gravity_is_reasonable() {
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        assert!(
            (derived.surface_gravity - 9.81).abs() < 0.1,
            "Earth gravity should be ~9.81, got {}",
            derived.surface_gravity
        );
    }

    #[test]
    fn earth_temperature_is_reasonable() {
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        // Earth average ~15°C
        assert!(
            derived.base_temperature_c > 10.0 && derived.base_temperature_c < 25.0,
            "Earth temp should be ~15°C, got {}",
            derived.base_temperature_c
        );
    }

    #[test]
    fn earth_ocean_fraction_is_reasonable() {
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        assert!(
            derived.ocean_fraction > 0.3 && derived.ocean_fraction < 0.9,
            "Earth ocean fraction should be ~0.5-0.7, got {}",
            derived.ocean_fraction
        );
    }

    #[test]
    fn earth_tectonics_factor_is_high() {
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        assert!(
            derived.tectonics_factor > 0.7 && derived.tectonics_factor < 0.98,
            "Earth tectonics factor should be ~0.8-0.95, got {}",
            derived.tectonics_factor
        );
    }

    #[test]
    fn earth_does_not_trigger_mmsn_warning() {
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        assert!(
            params.mass_earth <= derived.isolation_mass * 15.0,
            "Earth (1.0 M⊕) should not trigger MMSN warning at isolation mass {:.3}",
            derived.isolation_mass
        );
    }

    #[test]
    fn mars_has_some_water() {
        let params = PlanetParams {
            star_distance_au: 1.5,
            mass_earth: 0.1,
            ..Default::default()
        };
        let derived = DerivedProperties::from_params(&params);
        // Mars' water is ice: its 6 mbar sits at the triple point.
        assert!(
            derived.water_ice > 0.05,
            "Mars-like planet should keep water as ice, got {}",
            derived.water_ice
        );
        assert!(
            derived.ocean_fraction < 0.01,
            "Mars-like planet cannot hold liquid oceans, got {}",
            derived.ocean_fraction
        );
    }

    fn body(distance: f32, mass: f32) -> DerivedProperties {
        DerivedProperties::from_params(&PlanetParams {
            star_distance_au: distance,
            mass_earth: mass,
            ..Default::default()
        })
    }

    #[test]
    fn earth_is_unchanged_by_the_rocky_surface_model() {
        // Values pinned from the model before escape, liquid water and
        // surface history were added: Earth must stay bit-identical.
        let earth = body(1.0, 1.0);
        assert_eq!(earth.surface_pressure_bar, 1.0);
        assert_eq!(earth.base_temperature_c, 14.850_006);
        assert_eq!(earth.ocean_fraction, 0.636_481_46);
        assert_eq!(earth.tectonics_factor, 0.979_122_76);
        assert_eq!(earth.liquid_water, 1.0);
        assert_eq!(earth.water_ice, 0.0);
        assert_eq!(earth.stagnant_lid, 0.0);
        assert_eq!(earth.crater_age_gyr, 0.0);
        assert_eq!(earth.mare_flooding, 0.0);
        assert_eq!(earth.shield_volcanism, 0.0);
        assert_eq!(earth.dust, 0.0);
        assert_eq!(earth.airless, 0.0);
    }

    #[test]
    fn moon_is_airless_dry_and_old() {
        let moon = body(1.0, 0.0123);
        assert!(
            moon.surface_pressure_bar < 1e-5,
            "{}",
            moon.surface_pressure_bar
        );
        assert_eq!(moon.atmosphere_type, AtmosphereType::None);
        assert_eq!(moon.ocean_fraction, 0.0);
        assert_eq!(moon.airless, 1.0);
        assert_eq!(moon.dust, 0.0);
        assert!(moon.crater_age_gyr > 4.3, "{}", moon.crater_age_gyr);
        assert!(moon.shoreline > 1.5, "{}", moon.shoreline);
        // Maria cover about 17% of the Moon; no large shields.
        assert!(
            (0.12..0.25).contains(&moon.mare_flooding),
            "{}",
            moon.mare_flooding
        );
        assert_eq!(moon.shield_volcanism, 0.0);
    }

    #[test]
    fn mars_keeps_a_thin_dusty_atmosphere_near_the_shoreline() {
        let mars = body(1.52, 0.107);
        assert!(
            (0.003..0.012).contains(&mars.surface_pressure_bar),
            "Mars surface pressure is ~6 mbar, got {}",
            mars.surface_pressure_bar
        );
        assert!(mars.shoreline.abs() < 0.1, "{}", mars.shoreline);
        assert!(
            (-70.0..-48.0).contains(&mars.base_temperature_c),
            "Mars mean surface temperature is about -60 C, got {}",
            mars.base_temperature_c
        );
        assert!(mars.liquid_water < 0.01);
        assert!(mars.dust > 0.9, "{}", mars.dust);
        assert_eq!(mars.airless, 0.0);
        assert!(mars.shield_volcanism > 0.5, "{}", mars.shield_volcanism);
        assert!(mars.crater_age_gyr > 4.0);
        assert!(mars.crater_erosion > 0.1 && mars.crater_erosion < 0.5);
    }

    #[test]
    fn mercury_is_airless_and_hot() {
        let mercury = body(0.387, 0.055);
        assert!(mercury.surface_pressure_bar < 1e-5);
        assert_eq!(mercury.airless, 1.0);
        assert_eq!(mercury.ocean_fraction, 0.0);
        assert!(mercury.base_temperature_c > 100.0);
    }

    #[test]
    fn pressure_override_restores_liquid_water_and_greenhouse() {
        let params = PlanetParams {
            star_distance_au: 1.52,
            mass_earth: 0.107,
            ..Default::default()
        };
        let dry = DerivedProperties::from_params(&params);
        let wet = DerivedProperties::from_params_with(
            &params,
            &SurfaceOverrides {
                pressure_bar: Some(1.0),
                ..Default::default()
            },
        );
        assert_eq!(wet.surface_pressure_bar, 1.0);
        assert_eq!(wet.liquid_water, 1.0);
        assert!(wet.ocean_fraction > 0.05);
        assert!(wet.base_temperature_c > dry.base_temperature_c + 15.0);
        assert_eq!(wet.dust, 0.0);
        let airless = DerivedProperties::from_params_with(
            &params,
            &SurfaceOverrides {
                pressure_bar: Some(0.0),
                ..Default::default()
            },
        );
        assert_eq!(airless.atmosphere_type, AtmosphereType::None);
        assert_eq!(airless.airless, 1.0);
        // The type follows the pressure the user set, even on a body too
        // small to hold air by itself.
        assert_eq!(wet.atmosphere_type, AtmosphereType::Nitrogen);
        let moon = PlanetParams {
            mass_earth: 0.0123,
            ..Default::default()
        };
        let aired_moon = DerivedProperties::from_params_with(
            &moon,
            &SurfaceOverrides {
                pressure_bar: Some(1.0),
                ..Default::default()
            },
        );
        assert_eq!(aired_moon.atmosphere_type, AtmosphereType::Nitrogen);
    }

    #[test]
    fn surface_history_overrides_apply_and_clamp() {
        let overrides = SurfaceOverrides {
            tectonics: Some(0.0),
            crater_age_gyr: Some(9.0),
            mare_flooding: Some(0.4),
            shield_volcanism: Some(-1.0),
            dichotomy: 0.8,
            dust: Some(0.5),
            ..Default::default()
        };
        let earth = DerivedProperties::from_params_with(&PlanetParams::default(), &overrides);
        assert_eq!(earth.tectonics_factor, 0.0);
        assert_eq!(earth.tectonic_regime, TectonicRegime::StagnantLid);
        assert_eq!(earth.stagnant_lid, 1.0);
        assert_eq!(earth.crater_age_gyr, MAX_CRATER_AGE_GYR);
        assert_eq!(earth.mare_flooding, 0.4);
        assert_eq!(earth.shield_volcanism, 0.0);
        assert_eq!(earth.dichotomy, 0.8);
        assert_eq!(earth.dust, 0.5);
        // A thick atmosphere degrades craters fully.
        assert_eq!(earth.crater_erosion, 1.0);
    }

    #[test]
    fn retention_falls_off_beyond_the_shoreline() {
        let titan_like = body(9.5, 0.0225);
        let ganymede_like = body(5.2, 0.025);
        assert!(titan_like.shoreline < ganymede_like.shoreline);
        assert_eq!(escape_retention(-1.0), 1.0);
        assert!(escape_retention(0.0) < 0.1);
        assert!(escape_retention(1.5) < 1e-5);
        let mut last = 1.0;
        for step in 0..40 {
            let r = escape_retention(-0.6 + step as f32 * 0.05);
            assert!(r <= last);
            last = r;
        }
    }

    #[test]
    fn mars_like_is_stagnant_lid() {
        let params = PlanetParams {
            star_distance_au: 1.5,
            mass_earth: 0.1,
            ..Default::default()
        };
        let derived = DerivedProperties::from_params(&params);
        assert_eq!(derived.tectonic_regime, TectonicRegime::StagnantLid);
        assert!(
            derived.tectonics_factor < 0.5,
            "Mars tectonics should be low, got {}",
            derived.tectonics_factor
        );
    }

    #[test]
    fn habitable_zone_extends_to_1_5_au() {
        // With greenhouse feedback, 1.5 AU should not be a frozen wasteland
        let params = PlanetParams {
            star_distance_au: 1.5,
            mass_earth: 1.0,
            ..Default::default()
        };
        let derived = DerivedProperties::from_params(&params);
        assert!(
            derived.base_temperature_c > -10.0,
            "1.5 AU with greenhouse feedback should be > -10°C, got {}",
            derived.base_temperature_c
        );
    }

    #[test]
    fn isolation_mass_at_1_au() {
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        assert!(
            derived.isolation_mass > 0.05 && derived.isolation_mass < 0.2,
            "Isolation mass at 1 AU should be ~0.11 M⊕, got {}",
            derived.isolation_mass
        );
    }

    #[test]
    fn hot_rocky_at_close_distance() {
        let params = PlanetParams {
            star_distance_au: 0.2,
            mass_earth: 0.5,
            ..Default::default()
        };
        let derived = DerivedProperties::from_params(&params);
        assert_eq!(derived.planet_type, PlanetType::HotRocky);
    }

    #[test]
    fn icy_beyond_frost_line() {
        let params = PlanetParams {
            star_distance_au: 5.0,
            mass_earth: 1.0,
            ..Default::default()
        };
        let derived = DerivedProperties::from_params(&params);
        assert_eq!(derived.planet_type, PlanetType::IcyRocky);
    }

    #[test]
    fn realism_atmosphere_has_independent_scale_height_and_cutoff() {
        let mut earth = DerivedProperties::from_params(&PlanetParams::default());
        let reference = earth.rayleigh_scale_height_km();
        assert!((reference - 8.0).abs() < 0.1);
        assert!(
            (earth.atmosphere_shell_height() * earth.radius_km - reference * 12.0).abs() < 0.001
        );
        earth.surface_gravity *= 2.0;
        assert!((earth.rayleigh_scale_height_km() - reference * 0.5).abs() < 0.001);
        earth.base_temperature_c += 50.0;
        assert!(earth.rayleigh_scale_height_km() > reference * 0.5);
    }

    fn giant(distance: f32, mass: f32, rotation_h: f32) -> DerivedProperties {
        DerivedProperties::from_params(&PlanetParams {
            star_distance_au: distance,
            mass_earth: mass,
            rotation_period_h: rotation_h,
            ..Default::default()
        })
    }

    #[test]
    fn venus_is_hot_and_titan_keeps_a_cold_nitrogen_sky() {
        let with_pressure = |distance, mass, bar| {
            DerivedProperties::from_params_with(
                &PlanetParams {
                    star_distance_au: distance,
                    mass_earth: mass,
                    ..Default::default()
                },
                &SurfaceOverrides {
                    pressure_bar: Some(bar),
                    ..Default::default()
                },
            )
            .base_temperature_c
        };
        let venus = with_pressure(0.723, 0.815, 92.0);
        assert!((300.0..500.0).contains(&venus), "{venus}");
        // Surface -179 °C: the vapours of a strong greenhouse are frozen out.
        let titan = with_pressure(9.54, 0.0225, 1.47);
        assert!((-190.0..-165.0).contains(&titan), "{titan}");
    }

    #[test]
    fn rocky_worlds_have_no_envelope() {
        for mass in [0.0123, 0.107, 1.0, 1.6, 2.9] {
            let derived = body(1.0, mass);
            assert_eq!(derived.envelope, 0.0, "{mass}");
            assert_eq!(derived.rayleigh_density(), derived.surface_pressure_bar);
        }
        assert_eq!(body(1.0, 1.0).ice_crust, 0.0);
        assert_eq!(
            body(2.7, 0.9).ice_crust,
            0.0,
            "SNOWBALL stays a climate world"
        );
    }

    #[test]
    fn solar_system_giants_match_their_sizes_and_temperatures() {
        // (distance AU, mass M⊕, day h, radius km, 1 bar gravity, T_eff K)
        let giants = [
            ("Jupiter", 5.2, 317.8, 9.925, 69_911.0, 24.8, 124.0),
            ("Saturn", 9.54, 95.2, 10.66, 58_232.0, 10.4, 95.0),
            ("Uranus", 19.2, 14.5, 17.24, 25_362.0, 8.7, 59.0),
            ("Neptune", 30.1, 17.1, 16.11, 24_622.0, 11.2, 59.0),
        ];
        for (name, distance, mass, day, radius, gravity, t_eff) in giants {
            let derived = giant(distance, mass, day);
            assert_eq!(derived.envelope, 1.0, "{name}");
            let expected = if mass < 30.0 {
                PlanetType::IceGiant
            } else {
                PlanetType::GasGiant
            };
            assert_eq!(derived.planet_type, expected, "{name}");
            assert!(
                (derived.radius_km / radius - 1.0).abs() < 0.12,
                "{name} radius {}",
                derived.radius_km
            );
            assert!(
                (derived.surface_gravity / gravity - 1.0).abs() < 0.2,
                "{name} gravity {}",
                derived.surface_gravity
            );
            assert!(
                (derived.giant_temperature_k - t_eff).abs() < 10.0,
                "{name} T_eff {}",
                derived.giant_temperature_k
            );
            // No surface shows through: no oceans, ice or regolith.
            assert_eq!(derived.ocean_fraction, 0.0, "{name}");
            assert_eq!(derived.water_ice, 0.0, "{name}");
            assert_eq!(derived.airless, 0.0, "{name}");
            assert_eq!(derived.crater_age_gyr, 0.0, "{name}");
            assert_eq!(derived.ice_crust, 0.0, "{name}");
        }
        assert!(giant(19.2, 14.5, 17.24).ice_giant > 0.99);
        assert!(giant(5.2, 317.8, 9.925).ice_giant < 0.01);
    }

    #[test]
    fn giant_scale_heights_follow_hydrogen() {
        // Jupiter ~24 km, Saturn ~45 km at 1 bar (H = RT / mu g).
        let jupiter = giant(5.2, 317.8, 9.925).rayleigh_scale_height_km();
        let saturn = giant(9.54, 95.2, 10.66).rayleigh_scale_height_km();
        assert!((20.0..28.0).contains(&jupiter), "{jupiter}");
        assert!((35.0..55.0).contains(&saturn), "{saturn}");
    }

    #[test]
    fn envelope_override_makes_a_rocky_super_earth() {
        let derived = DerivedProperties::from_params_with(
            &PlanetParams {
                mass_earth: 8.0,
                ..Default::default()
            },
            &SurfaceOverrides {
                envelope: Some(0.0),
                ..Default::default()
            },
        );
        assert_eq!(derived.envelope, 0.0);
        assert!((derived.radius_km - 6371.0 * 8.0_f32.powf(0.27)).abs() < 1.0);
        assert!(derived.ocean_fraction > 0.0);
    }

    #[test]
    fn icy_moons_get_an_ice_crust() {
        // Europa-mass body at Jupiter's distance.
        let europa = body(5.2, 0.008);
        assert_eq!(europa.ice_crust, 1.0);
        assert_eq!(europa.airless, 1.0);
        assert_eq!(europa.envelope, 0.0);
    }

    #[test]
    fn the_typical_air_changes_nothing_when_chosen() {
        // Earth, Mars, Venus, Titan and a world further out than Earth.
        for (star_distance_au, mass_earth, pressure_bar) in [
            (1.0, 1.0, None),
            (1.52, 0.107, None),
            (0.723, 0.815, Some(92.0)),
            (9.54, 0.0225, Some(1.47)),
            (1.3, 1.0, None),
        ] {
            let params = PlanetParams {
                star_distance_au,
                mass_earth,
                ..Default::default()
            };
            let mut overrides = SurfaceOverrides {
                pressure_bar,
                ..Default::default()
            };
            let auto = DerivedProperties::from_params_with(&params, &overrides);
            overrides.gases = Some(auto.gases);
            let chosen = DerivedProperties::from_params_with(&params, &overrides);
            let change = chosen.base_temperature_c - auto.base_temperature_c;
            assert!(change.abs() < 0.1, "{star_distance_au} AU: {change} K");
            assert!((chosen.ocean_fraction - auto.ocean_fraction).abs() < 1.0e-3);
        }
    }

    #[test]
    fn gases_set_the_climate_and_the_height_of_the_air() {
        let with = |gases| {
            DerivedProperties::from_params_with(
                &PlanetParams::default(),
                &SurfaceOverrides {
                    gases: Some(gases),
                    ..Default::default()
                },
            )
        };
        let earth = with(Composition::EARTH);
        assert!((earth.base_temperature_c - 15.0).abs() < 2.0);
        assert!((earth.gases.co2 - 0.00042).abs() < 1.0e-6);
        let mut without = Composition::EARTH;
        without.set_share(Gas::CarbonDioxide, 0.0);
        without.set_share(Gas::Methane, 0.0);
        assert!(with(without).base_temperature_c < 5.0);
        let mut greenhouse = Composition::EARTH;
        greenhouse.set_share(Gas::CarbonDioxide, 0.05);
        assert!(with(greenhouse).base_temperature_c > 30.0);
        let hydrogen = with(Composition::GIANT);
        assert!(hydrogen.rayleigh_scale_height_km() > 8.0 * earth.rayleigh_scale_height_km());
        assert_eq!(
            with(Composition::VENUS).atmosphere_type,
            AtmosphereType::ThickCO2
        );
    }
}
