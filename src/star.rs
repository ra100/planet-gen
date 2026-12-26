//! The planet's star: from its temperature, size and distance follow its
//! colour, the light the planet receives and the size of its disk in the sky.

/// Effective temperature of the Sun in K.
pub const SUN_TEMPERATURE_K: f32 = 5772.0;
/// Temperatures of the coolest and the hottest star to choose from.
pub const COOLEST_K: f32 = 2400.0;
pub const HOTTEST_K: f32 = 30_000.0;
/// Radius of the Sun in AU.
const SUN_RADIUS_AU: f32 = 0.004_650_5;
/// Sunlight as the preview shows it: nearly white from space, not amber.
const SUNLIGHT: [f32; 3] = [1.0, 0.98, 0.96];

/// Radii in solar units of stars on the main sequence by temperature, after
/// the table of Pecaut & Mamajek (2013). The Sun stands for its own class.
const MAIN_SEQUENCE: [(f32, f32); 18] = [
    (2380.0, 0.102),
    (2570.0, 0.114),
    (2810.0, 0.137),
    (3060.0, 0.196),
    (3210.0, 0.274),
    (3430.0, 0.361),
    (3560.0, 0.446),
    (3850.0, 0.588),
    (4440.0, 0.701),
    (5270.0, 0.813),
    (SUN_TEMPERATURE_K, 1.0),
    (5930.0, 1.100),
    (6550.0, 1.473),
    (7220.0, 1.728),
    (9700.0, 2.193),
    (12_300.0, 2.86),
    (15_700.0, 3.36),
    (31_400.0, 7.16),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Star {
    pub temperature_k: f32,
    /// Radius in solar units; `None` is a main-sequence star's.
    pub radius: Option<f32>,
}

impl Default for Star {
    fn default() -> Self {
        Self {
            temperature_k: SUN_TEMPERATURE_K,
            radius: None,
        }
    }
}

impl Star {
    /// Radius in solar units.
    pub fn radius(&self) -> f32 {
        self.radius
            .unwrap_or_else(|| main_sequence_radius(self.temperature_k))
    }

    /// Total light in solar units.
    pub fn luminosity(&self) -> f32 {
        self.radius().powi(2) * (self.temperature_k / SUN_TEMPERATURE_K).powi(4)
    }

    /// Where the Sun would give as much light as this star gives at
    /// `distance_au`. The climate and the planet's type depend on it.
    pub fn sunlike_distance_au(&self, distance_au: f32) -> f32 {
        distance_au / self.luminosity().sqrt()
    }

    /// Where this star gives as much light as `other` does at `distance_au`.
    pub fn distance_with_light_of(&self, other: Self, distance_au: f32) -> f32 {
        other.sunlike_distance_au(distance_au) * self.luminosity().sqrt()
    }

    /// Half the apparent size of the disk in radians.
    pub fn angular_radius(&self, distance_au: f32) -> f32 {
        const LARGEST: f32 = 0.5;
        (self.radius() * SUN_RADIUS_AU / distance_au.max(1.0e-6))
            .min(LARGEST.sin())
            .asin()
    }

    /// Linear sRGB of the starlight, brightest channel 1, as a camera set to
    /// sunlight records it.
    pub fn color(&self) -> [f32; 3] {
        let star = black_body(self.temperature_k);
        let sun = black_body(SUN_TEMPERATURE_K);
        let seen: [f32; 3] = std::array::from_fn(|i| star[i].max(0.0) / sun[i] * SUNLIGHT[i]);
        let brightest = seen.into_iter().fold(f32::MIN_POSITIVE, f32::max);
        seen.map(|channel| channel / brightest)
    }

    /// Spectral type and a plain word for it, such as "G2 yellow".
    pub fn class(&self) -> String {
        const CLASSES: [(f32, char, &str); 6] = [
            (3900.0, 'M', "red"),
            (5300.0, 'K', "orange"),
            (5940.0, 'G', "sun-like"),
            (7300.0, 'F', "yellow-white"),
            (10_000.0, 'A', "white"),
            (31_500.0, 'B', "blue"),
        ];
        let mut coolest = 2300.0;
        for (hottest, letter, word) in CLASSES {
            if self.temperature_k < hottest {
                let share = (hottest - self.temperature_k) / (hottest - coolest);
                let subclass = (share * 10.0).clamp(0.0, 9.0) as u32;
                let kind = match self.radius() / main_sequence_radius(self.temperature_k) {
                    ratio if ratio > 4.0 => " giant",
                    _ if letter == 'M' => " dwarf",
                    _ => "",
                };
                return format!("{letter}{subclass} {word}{kind}");
            }
            coolest = hottest;
        }
        "O blue".to_owned()
    }
}

fn main_sequence_radius(temperature_k: f32) -> f32 {
    let last = MAIN_SEQUENCE.len() - 1;
    let temperature = temperature_k.clamp(MAIN_SEQUENCE[0].0, MAIN_SEQUENCE[last].0);
    let above = MAIN_SEQUENCE
        .partition_point(|&(entry, _)| entry <= temperature)
        .clamp(1, last);
    let ((cool, small), (hot, large)) = (MAIN_SEQUENCE[above - 1], MAIN_SEQUENCE[above]);
    let share = (temperature / cool).ln() / (hot / cool).ln();
    small * (large / small).powf(share)
}

/// Linear sRGB of a black body, in arbitrary units.
fn black_body(temperature_k: f32) -> [f32; 3] {
    let bell = |wavelength: f32, centre: f32, below: f32, above: f32| {
        let width = if wavelength < centre { below } else { above };
        (-0.5 * ((wavelength - centre) / width).powi(2)).exp()
    };
    let mut xyz = [0.0f32; 3];
    for step in 0..81 {
        let nm = 380.0 + 5.0 * step as f32;
        // Planck's law, scaled to stay near 1.
        let light = (560.0 / nm).powi(5) / ((1.438_777e7 / (nm * temperature_k)).exp() - 1.0);
        // The eye's response after Wyman, Sloan & Shirley (2013).
        xyz[0] += light
            * (1.056 * bell(nm, 599.8, 37.9, 31.0) + 0.362 * bell(nm, 442.0, 16.0, 26.7)
                - 0.065 * bell(nm, 501.1, 20.4, 26.2));
        xyz[1] +=
            light * (0.821 * bell(nm, 568.8, 46.9, 40.5) + 0.286 * bell(nm, 530.9, 16.3, 31.1));
        xyz[2] +=
            light * (1.217 * bell(nm, 437.0, 11.8, 36.0) + 0.681 * bell(nm, 459.0, 26.0, 13.8));
    }
    let [x, y, z] = xyz;
    [
        3.2406 * x - 1.5372 * y - 0.4986 * z,
        -0.9689 * x + 1.8758 * y + 0.0415 * z,
        0.0557 * x - 0.2040 * y + 1.0570 * z,
    ]
}

/// Temperature that the colour slider of planet files up to version 2 stood
/// for: 0 blue, 0.5 the Sun, 1 red.
pub fn temperature_of_old_color(slider: f32) -> f32 {
    const STOPS: [f32; 5] = [12_000.0, 7500.0, SUN_TEMPERATURE_K, 4300.0, 3200.0];
    let place = slider.clamp(0.0, 1.0) * 4.0;
    let below = (place as usize).min(3);
    STOPS[below] + (STOPS[below + 1] - STOPS[below]) * (place - below as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn star(temperature_k: f32) -> Star {
        Star {
            temperature_k,
            radius: None,
        }
    }

    #[test]
    fn the_sun_changes_nothing() {
        let sun = Star::default();
        assert_eq!(sun.luminosity(), 1.0);
        assert_eq!(sun.sunlike_distance_au(1.52), 1.52);
        assert_eq!(sun.color(), SUNLIGHT);
        assert_eq!(temperature_of_old_color(0.5), SUN_TEMPERATURE_K);
        // 32 arc minutes across from Earth.
        let minutes = 2.0 * sun.angular_radius(1.0).to_degrees() * 60.0;
        assert!((minutes - 32.0).abs() < 0.1, "{minutes}");
    }

    #[test]
    fn known_stars_have_their_light() {
        // Proxima Centauri: 0.0017 of the Sun's light; Vega's class: 40 times.
        let proxima = star(3042.0).luminosity();
        assert!((0.0010..0.0040).contains(&proxima), "{proxima}");
        let a0 = star(9700.0).luminosity();
        assert!((30.0..45.0).contains(&a0), "{a0}");
        assert!(star(3042.0).class().starts_with("M5"));
        assert!(
            Star::default().class().starts_with("G2"),
            "{}",
            Star::default().class()
        );
    }

    #[test]
    fn color_runs_from_red_to_blue() {
        let [red, green, blue] = star(3000.0).color();
        assert!(red == 1.0 && green < 0.7 && blue < green, "{green} {blue}");
        let [red, green, blue] = star(12_000.0).color();
        assert!(blue == 1.0 && green < 1.0 && red < green, "{red} {green}");
    }

    #[test]
    fn equal_light_from_a_cooler_star_comes_from_a_larger_disk() {
        let dwarf = star(3042.0);
        let distance = dwarf.distance_with_light_of(Star::default(), 1.0);
        assert!((dwarf.sunlike_distance_au(distance) - 1.0).abs() < 1.0e-5);
        let ratio = dwarf.angular_radius(distance) / Star::default().angular_radius(1.0);
        assert!((ratio - (SUN_TEMPERATURE_K / 3042.0f32).powi(2)).abs() < 0.01);
    }
}
