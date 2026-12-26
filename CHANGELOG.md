# Changelog

All notable changes to Planet Gen are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/) (pre-1.0: minor releases may change
behaviour).

## [Unreleased]

### Added

- Live link to Blender: press Connect in the add-on's Planet Gen panel and the planet
  with its clouds appears in the scene. It then follows every change made in the app,
  also in an open Cycles or EEVEE viewport. The maps are 1K at first, 2K or 4K on
  request, and stay in the .blend file. The BLENDER section in the app's right panel
  shows how far the maps are.

### Changed

- Exports at 1K and 2K write their files about ten times faster

### Fixed

- Exported maps match the planet in the app. They were its mirror image, with north and
  south swapped. Export again if you set up a scene from the app's view.
- Blender add-on: Import Planet left out albedo, roughness, ambient occlusion and water
  mask, because it looked for them under old file names
- Blender add-on: clouds no longer turn the planet black in EEVEE of Blender 4.1

## [0.7.0] - 2026-12-26

### Added

- Dawns and dusks: the sun stands in the sky with its real size, color and brightness.
  Near the planet's edge the air reddens and flattens it. DAY, DAWN and DUSK in the
  Look tab set up the view with one click.
- A star instead of a star color: temperature and size, in the Planet tab, set its
  color, its light on the planet and the size of its disk. Older planets keep their
  climate.
- Camera height, from low orbit to far away, and exposure, in the Look tab
- Lens glare: a switch in the Look tab adds the glow of a camera's lens around the sun.
  It is off at first.
- Clouds are lit in three dimensions: they shade themselves, each other and the ground,
  most visibly in low sun and close up. Low, deep and ice cloud each have a density
  profile of their own. The exported heights of thick clouds change slightly.
- Auroras: the Aurora slider in the Look tab lights curtains around the magnetic poles
  on the night side. The air sets their colors, green on EARTH and rose on JUPITER.
  Planets without a magnetic field, like MARS, glow in patches.
- High layers: a slider in the Climate tab adds airglow, night-shining clouds, high
  dust on MARS, and the upper haze of VENUS and TITAN
- Drag any number left or right to change it in small steps, as in Blender or DaVinci
  Resolve. Hold Ctrl for ten times finer steps, or click to type. A typed value counts
  once you press Enter or click elsewhere, and Escape drops it.
- Simple and advanced controls, with a switch at the top left. The app starts with the
  simple ones, which leave out fine tuning and debug views, and remembers your choice. If a
  setting you can't see differs from its default, the tab says so.
- SHOW NEXT under Storm count turns the planet to the next storm. If a planet can't have
  storms, the panel says why.
- Credits: [CREDITS.md](CREDITS.md) lists the research papers and open projects behind
  Planet Gen, and comes with every download.

### Changed

- Continents have their own shape instead of filling whole plates, and the controls do
  what they say. Continents sets the number of separate landmasses, Size variety how much
  they differ in size, and Continent scale how much of the planet they cover, now from 0.25
  to 1.5. Size variety also works with Mantle flow. **Planets with moving plates get
  different land, saved ones and presets included.**
- Preview quality (LOW, MEDIUM, HIGH) replaces the five viewport resolutions. It is an
  advanced control in the Render tab. The default looks as before, and the browser
  version also takes `?preview=low`.
- Storm controls shape the clouds more. A planet that can have tropical storms gets as
  many as Storm count asks for, in moderately thick or dry air too. The storms are larger,
  with clearer bands, and stay whole in dry air and at low Coverage. On giants, Storm
  count and Storm size now set the ovals and spots, and Intensity how strongly they
  swirl and stand out.
- Sliders, numbers and names line up in columns.
- Controls that need moving plates, such as Continents and Mountain height, are grey on
  planets without them, like MARS and EARLY MARS, and on giants. They never had an effect
  there. A note says why and how to get continents.
- The map of air pressure follows from the balance of the winds and from how land warms
  and cools with the seasons. Clouds look the same, apart from tiny differences.
- Clouds along the day-night line catch the orange light of a low sun
- Clouds draw about twice as fast while the planet turns, and faster still while only
  the light moves.
- Airless worlds are lit by Hapke's model with values measured on the Moon and
  Europa: brightness across the disk and from full to crescent follows the real
  Moon.
- Rivers appear in about half the time after a planet opens or changes, with shorter
  pauses in the browser.
- The notice over the planet says what is being added, such as rivers and glaciers, and
  a bar shows how much of it is done. It also appears while the mouse rests.
- Changes that keep the seed bring the rivers back sooner, by a quarter on a desktop
  processor and more in the browser. A change stops river work that it outdates.

### Removed

- Hydraulic erosion, an advanced switch in the Terrain tab that was off at first. Rivers,
  glaciers and gullies shape the land now; it only added short scratches to height maps.
  Planets saved with it still open, and look as they do with the switch off.

### Fixed

- Double-clicking a slider or its name resets it, as the help says; only the number
  did before. The number stays readable while you drag it.
- Dry plains, as on DESERT, no longer have short dashes of glacier lakes.
- The ice on lakes has a smooth edge when you zoom in close.
- Rivers and lakes have crisp edges at every zoom that follow the fine terrain. Up close,
  lakes had stair-stepped shores, rivers were blurry bands, and ragged patches of sea
  showed on low land. Exports draw the same rivers and lakes without the steps.
- Small turquoise patches of sea, some with straight edges, no longer show inland.
- The line between ground and air at the planet's edge is smooth up close.
- Stars in the background no longer look cut in half when you zoom in.
- The ice caps of MARS and other cold, dry worlds have many thin, broken troughs and a
  ragged edge, in exports too, instead of three smooth arms like a pinwheel.

## [0.6.0] - 2026-12-26

### Added

- Rivers run from the mountains to the sea and cut branching valleys. There are many
  on wet windward coasts and slopes, and few behind mountains and far from the sea.
  Dry basins keep a lake without an outlet. Rivers wind and follow no grid, and
  exports have exactly the rivers of the preview. River valleys sets the depth;
  saved planets keep their terrain until you raise it. Planets that already have
  river valleys, from the browser version, get new river courses.
- Glaciers of past ice ages cut troughs, lakes and fjords, and valley glaciers show
  between cold mountains. The Glaciers slider sets the depth. Saved planets load
  without them.
- The Climate tab chooses the gases of the air and their shares. They set the
  temperature, the height and colour of the sky, ozone and smog. AUTO shows the air
  that fits the planet.
- Mantle flow: convection shapes the plates, gathers continents over sinking rock
  and leaves chains of volcanoes over plumes. The PLATES view shows its heat. Off
  by default.
- New presets: VENUS, TITAN, ARCHEAN (hazy early Earth), PANGEA, DESERT, EARLY MARS,
  EYEBALL, LAVA WORLD, SUB-NEPTUNE and IO.
- Rock close to its star melts: a glowing magma ocean on the day side, rafts of
  crust at its edge and cracks that glow at night.
- Young volcanic crusts without air, far from the star, are covered in sulphur,
  in the preview and in the exported albedo.
- Haze and Haze color: a global veil, or an opaque deck that hides the ground. The
  haze of VENUS shows the dark Y of its upper clouds and wind-drawn streaks.
- Dust on a dry world with air piles up as sand seas in the lowlands.
- `emission.exr` and the EMISSION view hold the glow of magma and of lava along
  plate boundaries, next to city lights.
- Undo and redo for every planet setting (Ctrl+Z, Ctrl+Shift+Z).
- SAVE IMAGE (P) writes the current view as a PNG of at least 2048 px.
- COPY LINK (C) copies a link that opens the planet in the browser version.
- SAVE TURNTABLE writes one full turn of the planet as PNG frames that loop.
- Planet files open by dropping them onto the window or with
  `planet-gen FILE.json`.
- Release bundles for Intel Macs and Linux on Arm.

### Changed

- Atmospheres are physically based: light scatters more than once, the sky
  lights the ground and clouds, and ozone colours twilight on living worlds.
  Earth gets a blue-white limb instead of a yellow one, and a blue dusk.
- Zooming in sharpens the terrain to the pixels of the screen, up to 16,320 points
  along a cube face, only for the part in view. Turntables keep the coarse terrain.
- Mountains and valleys show from orbit: sunlight picks out relief that the height
  map is too coarse to hold, strongest on high ground. The Relief slider now works
  up to 10. The Moon, Mars and other cratered worlds look as before.
- Close up, land with rivers shows ridges and gullies that run down its slopes
  instead of even grain, and flat land is calmer. Exports of 2K faces and more
  have the same ones, in height and normals too.
- The first start no longer freezes while the planet's shader compiles, in the
  browser and on the desktop: the window works at once, the planet appears without
  clouds first, and the clouds follow. Maps opened for the first time compile in
  the background too.
- On a slow GPU the viewport draws at half size while you drag, zoom or move a
  slider, and at full size as soon as the view settles. The GPU's own clock decides
  what is slow, so a fast GPU stays sharp.
- Clouds appear sooner: at full Structure the weather moves on a coarser grid,
  about 18 times less work with a software GPU, and the clouds look the same.
  Below full Structure, and for `cloud_drivers.exr`, it keeps the fine grid.
- Winds and weather follow the air pressure. Thick air blows slower, in more and
  narrower belts, with less contrast between equator and poles, smaller storms,
  less rain and longer-lived cloud. Thin air has fewer, wider belts, stronger
  seasons and clearer skies. Earth's weather at 1 bar stays the same.
- Snow, sea ice, plants and erosion follow the air pressure too, in the preview and
  in exported maps. Thick air warms the poles and rains less, thin air lets the ice
  spread. Existing planets away from 1 bar change; Earth does not.
- Clouds follow the air pressure: above about 1.5 bar storms weaken and broken
  cloud closes into thick decks streaked by the wind. HOTHOUSE has 8 bar of air.
- Thick cloud shows thinner and denser parts, in the preview and in exported clouds.
- Gas giants: folded, turbulent belts, blue-grey festoons, striped zones and a
  churned wake beside the great spot; methane clouds on ice giants gather in
  groups. Preview and exported albedo.
- Mars has a clearer sky, so its dark regions stay visible under the dust.
- Rocky worlds beyond about 3 AU are colder: the vapours of a strong
  greenhouse freeze out there.
- A new planet starts with most of its visible side in sunlight. Saved planets
  keep their own light.

### Fixed

- Sea ice has a ragged edge of lobes, filaments and loose floes, different on every
  seed, in the preview and in exported maps. Before, every planet had the same smooth,
  almost square pack around each pole.
- Weather fronts and streaks meander and fray along their edges instead of ending in
  straight white bars, in the preview and in exported clouds.
- Lava glow follows the volcanoes of the plates: rifts, chains above sinking
  plates and plumes. Before, every steep slope on land glowed.
- SNOWBALL shows an ice-covered planet with a blue ice belt around the equator
  instead of brown rock. Other frozen planets with water ice over as well.
- Shield volcanoes no longer rise from a crust with a crater age near zero.
- Showing a slider no longer changes a planet whose value lies outside the
  slider's range: URANUS keeps its 97.8° tilt and MERCURY its 1408 h day.
- The view bar takes two rows instead of six, which leaves more room for the
  planet, and the ⊕ and ● symbols show instead of empty boxes.
- Ctrl shortcuts work when a slow frame delays them.
- Saved and loaded messages disappear without waiting for a mouse move.

## [0.5.0] - 2026-12-23

### Added

- Browser version: the whole app runs in a WebGPU browser at
  https://ra100.github.io/planet-gen/, including save, load and texture export
  at 1K and 2K as a ZIP download. See `docs/WEB.md`.
- WARM JUPITER preset: a Jupiter at 1 AU with bright water clouds.

### Changed

- Distance now reaches down to 0.01 AU, close enough for the hottest giants.

### Fixed

- Straight seams in giant cloud decks around storms.
- Browser version: Chrome no longer loses the GPU half a minute after loading
  or when a map view opens. Three shaders took too long to compile there. A
  note now says when the first start is compiling shaders.

## [0.4.0] - 2026-10-29

### Added

- Giant planets: above ~3 M⊕ (Mass now reaches 4000 M⊕) a gas envelope
  replaces the terrain with a banded cloud deck. Band count follows the
  rotation, size and temperature (Rhines scale); Jupiter-like giants get
  belts, zones, a great red spot, white ovals, hot spots and polar cyclones,
  Saturn-like ones muted hazy bands and a polar hexagon, ice giants a
  greenish-blue methane deck with bright clouds and a dark spot. Hotter
  giants follow the Sudarsky classes from white water clouds to dark blue
  and near-black roasters with a thermal glow. Colours are calibrated to
  measured planet albedos. **Envelope** (AUTO) overrides the mass rule.
- Icy worlds: dry, airless bodies beyond the frost line get an ice crust
  whose look follows the crater age: Europa's lineae and chaos, Ganymede's
  grooved bright terrain, Callisto's dark cratered lag. **Ice crust** (AUTO)
  under surface history.
- Presets JUPITER, SATURN, URANUS, NEPTUNE, HOT JUPITER, EUROPA, GANYMEDE
  and CALLISTO.

### Fixed

- Rings: they now lie in the planet's equatorial plane, cross in front of
  the planet and hide behind it, with a Saturn-like structure (translucent
  C ring and Cassini Division, dense B ring, A ring with gaps), thin-layer
  lighting, the planet's shadow on the rings and the rings' shadow on the
  planet. **Ring opacity** became **Ring density** (optical depth relative
  to Saturn's); the separate ring tilt is gone.

### Changed

- Contributor tooling: the Beautiful Rust skills are vendored for Claude Code,
  and clippy now rejects `unwrap()` outside tests, `#[allow]` in place of a
  reasoned `#[expect]`, and undocumented `unsafe` blocks. Capture tools now
  name what failed when they stop.

## [0.3.0] - 2026-10-27

### Added

- Downloadable builds: tagged releases now ship a Windows zip, a macOS app
  (Apple Silicon `.dmg`), a Linux tarball with an `install.sh` for the
  application menu, and the Blender add-on as a 4.2+ extension zip (plus a
  4.1 legacy zip). No Rust or OpenEXR install is needed to run them.
- `planet-gen --version` and `--help`.
- README sections for downloading, a first planet, and troubleshooting;
  CONTRIBUTING.md, issue templates, and the MIT `LICENSE` file.

### Changed

- On Windows, release builds no longer open a console window beside the app.
- `cargo run --release` starts the app without `--bin planet-gen`.

### Fixed

- Exported cloud heights no longer float thin low cloud at 2-5 km under a
  trace of cirrus. Base and thickness mixed the low, deep and cirrus layers by
  optical weight, so a little cirrus lifted a low sheet to a slab between the
  layers where neither had cloud. Low and deep still mix; the cirrus layer's
  heights take over only where cirrus dominates the optical weight (share
  0.2-0.8). On a 16K band, columns with a 3-7 km base fell from 2.5 % to
  0.6 % of the cloud.
- Exported clouds at 8K and 16K no longer fill broken cumulus with one- and
  two-pixel holes and specks, which Blender close-ups magnified into a carpet
  of equal soft blobs. The export cuts individual clouds and holes only from
  structure at least two pixels across; the cloud cover is unchanged and the
  app preview is identical.
- `cloud_height.exr` heights no longer jump between neighbouring pixels. At
  16K, a hole in a low cloud deck took the height of the cirrus above it, up
  to 12 km higher than the pixel next to it. The layer mix now comes from the
  cloud system, about 25 km across. Clear texels carry the heights of the
  cloud around them instead of zero. The Cloud top view matches.

## [0.2.0] - 2026-10-20

### Added

- SAVE +1 button for incremental saves, next to SAVE, SAVE AS… and LOAD.
- Current-file name in the top bar and window title, with `•` while there are
  unsaved changes; the window title also shows the app version.

### Changed

- SAVE now overwrites the current file (Ctrl+S) and SAVE AS… opens the dialog
  (S); before, the SAVE button always opened the dialog.
- Incremental save continues on the version it writes, so Ctrl+S afterwards
  overwrites the new version rather than the original file.
- Saves are written to a temporary file and renamed into place.

### Fixed

- Incremental save bumps an existing version instead of appending another:
  `abc.001.json` now gives `abc.002.json`, not `abc.001.001.json`. Trailing
  numbers after `.`, `_` or `-` (optionally `v`-prefixed) are recognised and
  keep their padding, and the next number is past the highest existing
  version of the same file.

## [0.1.0]

First version: GPU procedural planet generation, preview, planet files and
tiled export.
