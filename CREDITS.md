# Credits

Planet Gen stands on published research. This page lists the papers, books and open projects
whose methods, formulas or measurements are in the code, and what each one is used for. The
code is a simplification made for speed and looks, so mistakes in it are ours, not the authors'.

Papers that were read but not used are in [docs/research](docs/research), next to the notes on
them.

## Sky, air and light

- Hillaire (2020). [A Scalable and Production Ready Sky and Atmosphere Rendering Technique](https://doi.org/10.1111/cgf.14050). *Computer Graphics Forum*. The scattering tables behind the sky, twilight and skylight.
- Bruneton (2017). [A Qualitative and Quantitative Evaluation of 8 Clear Sky Models](https://doi.org/10.1109/TVCG.2016.2622272). *IEEE Transactions on Visualization and Computer Graphics*. Ozone absorption.
- Henyey & Greenstein (1941). [Diffuse radiation in the Galaxy](https://doi.org/10.1086/144246). *Astrophysical Journal*. How haze, dust, cloud and powder grains scatter light.
- Karkoschka (1994). [Spectrophotometry of the Jovian planets and Titan at 300- to 1000-nm wavelength: the methane spectrum](https://doi.org/10.1006/icar.1994.1139). *Icarus*. The color that methane gives the air.
- Wolff et al. (2009). [Wavelength dependence of dust aerosol single scattering albedo as observed by the Compact Reconnaissance Imaging Spectrometer](https://doi.org/10.1029/2009JE003350). *Journal of Geophysical Research*. The color of dust in Martian air.
- Trainer et al. (2006). [Organic haze on Titan and the early Earth](https://doi.org/10.1073/pnas.0608561103). *PNAS*. When methane turns into smog.
- Seidelmann, ed. (1992). *Explanatory Supplement to the Astronomical Almanac*. University Science Books. Measured brightness of twilight, to check the sky against.

### High layers

- Sefton-Nash et al. (2013). [Climatology and first-order composition estimates of mesospheric clouds from Mars Climate Sounder limb spectra](https://doi.org/10.1016/j.icarus.2012.11.012). *Icarus*. High ice and dust on Mars.
- Megner et al. (2009). [Large mesospheric ice particles at exceptionally high altitudes](https://doi.org/10.5194/angeo-27-943-2009). *Annales Geophysicae*. Night-shining clouds.
- Tanga et al. (2012). [Sunlight refraction in the mesosphere of Venus during the transit on June 8th, 2004](https://doi.org/10.1016/j.icarus.2011.12.004). *Icarus*. The upper haze of Venus.
- West et al. (2018). [The seasonal cycle of Titan's detached haze](https://doi.org/10.1038/s41550-018-0434-z). *Nature Astronomy*. The haze layer above Titan's smog.

### Auroras

- Starkov (1994). Mathematical model of the auroral boundaries. *Geomagnetism and Aeronomy* 34. Shape and growth of the ovals.
- Sigernes et al. (2011). [Two methods to forecast auroral displays](https://doi.org/10.1051/swsc/2011003). *Journal of Space Weather and Space Climate*. The numbers of Starkov's model.
- Nimmo & Stevenson (2000). [Influence of early plate tectonics on the thermal evolution and magnetic field of Mars](https://doi.org/10.1029/1999JE001216). *Journal of Geophysical Research*. Why plates keep a magnetic field alive.
- Olson & Christensen (2006). [Dipole moment scaling for convection-driven planetary dynamos](https://doi.org/10.1016/j.epsl.2006.08.008). *Earth and Planetary Science Letters*. Why slow rotators have no dipole.

### The star

- Pecaut & Mamajek (2013). [Intrinsic Colors, Temperatures, and Bolometric Corrections of Pre-main-sequence Stars](https://doi.org/10.1088/0067-0049/208/1/9). *Astrophysical Journal Supplement Series*. Sizes of stars by temperature.
- Wyman, Sloan & Shirley (2013). [Simple Analytic Approximations to the CIE XYZ Color Matching Functions](https://jcgt.org/published/0002/02/01/). *Journal of Computer Graphics Techniques*. Colors of stars.

## Clouds, wind and climate

- Kaspi & Showman (2015). [Atmospheric dynamics of terrestrial exoplanets over a wide range of orbital and atmospheric parameters](https://doi.org/10.1088/0004-637X/804/1/60). *Astrophysical Journal*. How rotation sets the wind belts.
- Chemke & Kaspi (2017). [Dynamics of Massive Atmospheres](https://doi.org/10.3847/1538-4357/aa7742). *Astrophysical Journal*. How winds, storms and temperatures follow the air pressure.
- Holton & Hakim (2013). [An Introduction to Dynamic Meteorology](https://doi.org/10.1016/C2009-0-63394-8). Academic Press. The balance of wind and air pressure, which gives the pressure of the wind belts.
- Lindzen & Nigam (1987). [On the Role of Sea Surface Temperature Gradients in Forcing Low-Level Winds and Convergence in the Tropics](https://doi.org/10.1175/1520-0469(1987)044%3C2418:OTROSS%3E2.0.CO;2). *Journal of the Atmospheric Sciences*. Low pressure over warm continents, high pressure over cold ones.
- Eady (1949). [Long Waves and Cyclone Waves](https://doi.org/10.1111/j.2153-3490.1949.tb01265.x). *Tellus*. Size and number of storms at middle latitudes.
- Schubert et al. (1999). [Polygonal Eyewalls, Asymmetric Eye Contraction, and Potential Vorticity Mixing in Hurricanes](https://doi.org/10.1175/1520-0469(1999)056%3C1197:PEAECA%3E2.0.CO;2). *Journal of the Atmospheric Sciences*. The eyes of tropical cyclones.
- Stevens et al. (2020). [Sugar, gravel, fish and flowers: Mesoscale cloud patterns in the trade winds](https://doi.org/10.1002/qj.3662). *Quarterly Journal of the Royal Meteorological Society*. Patterns of trade-wind cumulus.
- Lovejoy (1982). [Area-Perimeter Relation for Rain and Cloud Areas](https://doi.org/10.1126/science.216.4542.185). *Science*. How ragged cloud edges are.
- Peralta et al. (2015). [Venus's major cloud feature as an equatorially trapped wave distorted by the wind](https://doi.org/10.1002/2014GL062280). *Geophysical Research Letters*. The dark Y of Venus.
- Neyret (2003). [Advected Textures](https://doi.org/10.2312/SCA03/147-153). *Symposium on Computer Animation*. Carrying cloud detail along with the wind.
- Wrenninge, Kulla & Lundqvist (2013). [Oz: The Great and Volumetric](https://doi.org/10.1145/2504459.2504518). *SIGGRAPH Talks*. Light scattered many times inside clouds.
- Kumaraswamy (1980). [A generalized probability density function for double-bounded random processes](https://doi.org/10.1016/0022-1694(80)90036-0). *Journal of Hydrology*. Density of clouds from base to top.
- Whittaker (1975). *Communities and Ecosystems*. Macmillan. Biomes by temperature and moisture.

## Mantle, rivers and terrain

- Swift & Hohenberg (1977). [Hydrodynamic fluctuations at the convective instability](https://doi.org/10.1103/PhysRevA.15.319). *Physical Review A*. The pattern of mantle flow.
- Barnes, Lehman & Mulla (2014). [Priority-flood: An optimal depression-filling and watershed-labeling algorithm for digital elevation models](https://doi.org/10.1016/j.cageo.2013.04.024). *Computers & Geosciences*. Filling lakes up to their outlet.
- Braun & Willett (2013). [A very efficient O(n), implicit and parallel method to solve the stream power equation governing fluvial incision and landscape evolution](https://doi.org/10.1016/j.geomorph.2012.10.008). *Geomorphology*. Rivers that cut valleys.
- Pike (1964). [The estimation of annual run-off from meteorological data in a tropical climate](https://doi.org/10.1016/0022-1694(64)90022-8). *Journal of Hydrology*. With Turc (1954), how much rain evaporates before it reaches a river.
- Lloyd (1982). [Least squares quantization in PCM](https://doi.org/10.1109/TIT.1982.1056489). *IEEE Transactions on Information Theory*. Evenly scattered points for rivers.

## Rocky and icy surfaces

- Zahnle & Catling (2017). [The Cosmic Shoreline: The Evidence that Escape Determines which Planets Have Atmospheres, and what this May Mean for Proxima Centauri B](https://doi.org/10.3847/1538-4357/aa7846). *Astrophysical Journal*. Which planets keep their air.
- Hayashi (1981). [Structure of the Solar Nebula, Growth and Decay of Magnetic Fields and Effects of Magnetic and Turbulent Viscosities on the Nebula](https://doi.org/10.1143/PTPS.70.35). *Progress of Theoretical Physics Supplement*. How heavy a planet can grow where it formed.
- Pike (1977). Size-dependence in the shape of fresh impact craters on the Moon. In *Impact and Explosion Cratering*. Depth and rims of craters.
- Pike (1980). Control of crater morphology by gravity and target type: Mars, Earth, Moon. *Proceedings of the Lunar and Planetary Science Conference* 11. Where craters get central peaks.
- McGetchin, Settle & Head (1973). [Radial thickness variation in impact crater ejecta: implications for lunar basin deposits](https://doi.org/10.1016/0012-821X(73)90162-3). *Earth and Planetary Science Letters*. Ejecta around craters.
- Neukum, Ivanov & Hartmann (2001). [Cratering Records in the Inner Solar System in Relation to the Lunar Reference System](https://doi.org/10.1023/A:1011989004263). *Space Science Reviews*. Number of craters by age.
- Gault (1970). [Saturation and Equilibrium Conditions for Impact Cratering on the Lunar Surface: Criteria and Implications](https://doi.org/10.1029/RS005i002p00273). *Radio Science*. Where old ground can hold no more craters.
- Smith & Holt (2010). [Onset and migration of spiral troughs on Mars revealed by orbital radar](https://doi.org/10.1038/nature09049). *Nature*. How far apart the troughs in Mars's ice caps lie.
- O'Reilly & Davies (1981). [Magma transport of heat on Io: A mechanism allowing a thick lithosphere](https://doi.org/10.1029/GL008i004p00313). *Geophysical Research Letters*. Why Io's volcanoes are flat.
- McEwen et al. (1998). [Active Volcanism on Io as Seen by Galileo SSI](https://doi.org/10.1006/icar.1998.5972). *Icarus*. Io's lava lakes and plume rings.
- Geissler et al. (1999). [Global Color Variations on Io](https://doi.org/10.1006/icar.1999.6128). *Icarus*. Io's colors.
- Zahnle et al. (2003). [Cratering rates in the outer Solar System](https://doi.org/10.1016/S0019-1035(03)00048-4). *Icarus*. Ages of icy moons.
- Schenk (2002). [Thickness constraints on the icy shells of the galilean satellites from a comparison of crater shapes](https://doi.org/10.1038/417419a). *Nature*. Craters in ice.
- Schmidt et al. (2011). [Active formation of 'chaos terrain' over shallow subsurface water on Europa](https://doi.org/10.1038/nature10608). *Nature*. Europa's broken ice.

### Light on airless ground

- Hapke (1981). [Bidirectional reflectance spectroscopy: 1. Theory](https://doi.org/10.1029/JB086iB04p03039). *Journal of Geophysical Research*.
- Hapke (1984). [Bidirectional reflectance spectroscopy: 3. Correction for macroscopic roughness](https://doi.org/10.1016/0019-1035(84)90054-X). *Icarus*.
- Hapke (1986). [Bidirectional reflectance spectroscopy: 4. The extinction coefficient and the opposition effect](https://doi.org/10.1016/0019-1035(86)90108-9). *Icarus*.
- Hapke (2002). [Bidirectional Reflectance Spectroscopy: 5. The Coherent Backscatter Opposition Effect and Anisotropic Scattering](https://doi.org/10.1006/icar.2002.6853). *Icarus*.
- Hapke (2012). [Theory of Reflectance and Emittance Spectroscopy](https://doi.org/10.1017/CBO9781139025683). Cambridge University Press. This and the four papers above are the model of light on powdery ground.
- Sato et al. (2014). [Resolved Hapke parameter maps of the Moon](https://doi.org/10.1002/2013JE004580). *Journal of Geophysical Research: Planets*. Its values for lunar maria and highlands.
- Domingue, Sprague & Hunten (1997). [Dependence of Mercurian Atmospheric Column Abundance Estimations on Surface-Reflectance Modeling](https://doi.org/10.1006/icar.1997.5725). *Icarus*. Its values for Mercury, to compare.
- Belgacem, Schmidt & Jonniaux (2020). [Regional study of Europa's photometry](https://doi.org/10.1016/j.icarus.2019.113525). *Icarus*. Its values for ice.
- Krisciunas & Schaefer (1991). [A model of the brightness of moonlight](https://doi.org/10.1086/132921). *Publications of the Astronomical Society of the Pacific*. The Moon's brightness by phase, to check against.

## Giant planets and rings

- Rogers (2015). [Most 1.6 Earth-radius Planets are not Rocky](https://doi.org/10.1088/0004-637X/801/1/41). *Astrophysical Journal*. Where planets begin to keep a deep gas envelope.
- Chen & Kipping (2017). [Probabilistic Forecasting of the Masses and Radii of Other Worlds](https://doi.org/10.3847/1538-4357/834/1/17). *Astrophysical Journal*. Sizes of giants by mass.
- Guillot (2005). [The Interiors of Giant Planets: Models and Outstanding Questions](https://doi.org/10.1146/annurev.earth.32.101802.120325). *Annual Review of Earth and Planetary Sciences*. Their inner heat.
- Sudarsky, Burrows & Pinto (2000). [Albedo and Reflection Spectra of Extrasolar Giant Planets](https://doi.org/10.1086/309160). *Astrophysical Journal*. Which clouds a giant shows at each temperature.
- Evans et al. (2013). [The Deep Blue Color of HD 189733b: Albedo Measurements with Hubble Space Telescope/Space Telescope Imaging Spectrograph at Visible Wavelengths](https://doi.org/10.1088/2041-8205/772/2/L16). *Astrophysical Journal Letters*. The color of hot, clear giants.
- Mallama, Krobusek & Pavlov (2017). [Comprehensive wide-band magnitudes and albedos for the planets, with applications to exo-planets and Planet Nine](https://doi.org/10.1016/j.icarus.2016.09.023). *Icarus*. Measured colors that ours are matched to.
- Irwin et al. (2024). [Modelling the seasonal cycle of Uranus's colour and magnitude, and comparison with Neptune](https://doi.org/10.1093/mnras/stad3761). *Monthly Notices of the Royal Astronomical Society*. True colors of Uranus and Neptune.
- Rhines (1975). [Waves and turbulence on a beta-plane](https://doi.org/10.1017/S0022112075001504). *Journal of Fluid Mechanics*. Number of cloud bands.
- Zeng et al. (2025). [Influence of Penetration Depth on Jets on Giant Planets](https://arxiv.org/abs/2503.17828). arXiv, now in *The Planetary Science Journal*. Direction of the wind at the equator.
- Adriani et al. (2018). [Clusters of cyclones encircling Jupiter's poles](https://doi.org/10.1038/nature25491). *Nature*. Storms at Jupiter's poles.
- Tomasko, West & Castillo (1978). [Photometry and polarimetry of Jupiter at large phase angles: I. Analysis of imaging data of a prominent belt and a zone from Pioneer 10](https://doi.org/10.1016/0019-1035(78)90191-4). *Icarus*. How Jupiter's clouds scatter light.
- Dones, Cuzzi & Showalter (1993). [Voyager Photometry of Saturn's A Ring](https://doi.org/10.1006/icar.1993.1118). *Icarus*. How Saturn's clouds scatter light.
- Dyudina et al. (2005). [Phase Light Curves for Extrasolar Jupiters and Saturns](https://doi.org/10.1086/426050). *Astrophysical Journal*. Both of these in a form ready to use.
- Minnaert (1941). [The reciprocity principle in lunar photometry](https://doi.org/10.1086/144279). *Astrophysical Journal*. Darkening toward the edge of thick cloud decks.
- Miller et al. (2024). [The Composition of Saturn's Rings](https://arxiv.org/abs/2311.17344). *Space Science Reviews*. Layout and color of the rings.
- Cuzzi et al. (1984). Saturn's rings: Properties and processes. In *Planetary Rings*, University of Arizona Press. With Chandrasekhar (1960), *Radiative Transfer*, light in thin rings.

## Computer graphics

- Perlin (1985). [An image synthesizer](https://doi.org/10.1145/325165.325247). *SIGGRAPH*. Noise, the base of all terrain and cloud detail.
- McEwan, Sheets, Gustavson & Richardson (2012). [Efficient Computational Noise in GLSL](https://doi.org/10.1080/2151237X.2012.649621). *Journal of Graphics Tools*. The simplex noise in `noise.wgsl`, see [Code](#code).
- Musgrave, Kolb & Mace (1989). [The synthesis and rendering of eroded fractal terrains](https://doi.org/10.1145/74333.74337). *SIGGRAPH*. Fractal mountains.
- Worley (1996). [A cellular texture basis function](https://doi.org/10.1145/237170.237267). *SIGGRAPH*. Cloud cells and billows.
- Catmull & Rom (1974). [A class of local interpolating splines](https://doi.org/10.1016/B978-0-12-079050-0.50020-5). In *Computer Aided Geometric Design*, Academic Press. Valleys of the coarse terrain on the fine terrain tiles.
- Sigg & Hadwiger (2005). Fast third-order texture filtering. In *GPU Gems 2*, chapter 20, Addison-Wesley. Cubic B-spline from four texture reads: smooth coasts, shores and rivers from coarse maps.
- Rong & Tan (2006). [Jump flooding in GPU with applications to Voronoi diagram and distance transform](https://doi.org/10.1145/1111411.1111431). *Symposium on Interactive 3D Graphics and Games*. Distances to plate boundaries.
- Smith (1967). [Geometrical shadowing of a random rough surface](https://doi.org/10.1109/TAP.1967.1138991). *IEEE Transactions on Antennas and Propagation*. Sunlight on water and wet ground, with the two below.
- Schlick (1994). [An Inexpensive BRDF Model for Physically-based Rendering](https://doi.org/10.1111/1467-8659.1330233). *Computer Graphics Forum*.
- Walter et al. (2007). [Microfacet Models for Refraction through Rough Surfaces](https://diglib.eg.org/handle/10.2312/EGWR.EGSR07.195-206). *Eurographics Symposium on Rendering*.

## Other sources

- [Worldbuilding Pasta](https://worldbuildingpasta.blogspot.com/), for its climate guides and its [climate runs at different air pressures](https://worldbuildingpasta.blogspot.com/2025/11/climate-explorations-pressure.html), which set how wind and rain follow the pressure. The runs use ExoPlaSim: Paradise et al. (2022), [ExoPlaSim: Extending the Planet Simulator for exoplanets](https://doi.org/10.1093/mnras/stac172), *Monthly Notices of the Royal Astronomical Society*.
- [World Orogen](https://github.com/raguilar011095/planet_heightmap_generation) by Robert Aguilar. Its way of raising mountains along plates gave us ideas; none of its code is in Planet Gen.
- [Inigo Quilez](https://iquilezles.org/articles/warp/), for domain warping.

## Code

`src/shaders/noise.wgsl` is a WGSL version of [webgl-noise](https://github.com/ashima/webgl-noise),
used under the MIT License:

> Copyright (C) 2011 by Ashima Arts (Simplex noise)
> Copyright (C) 2011-2016 by Stefan Gustavson (Classic noise and others)
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in
> all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
> THE SOFTWARE.
