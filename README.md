# Planet Gen

<p align="center">
  <img src="assets/planet-gen-icon.png" width="96" alt="Planet Gen app icon">
</p>

GPU-accelerated procedural planet generator for VFX. Produces physically plausible planets, from cratered moons and Earth-like worlds to ringed gas giants, with plate tectonics, terrain, biomes, climate, weather-driven clouds, and oceans from a handful of input parameters, and exports them as equirectangular textures up to 16K.

Built with Rust, wgpu (WebGPU), and egui.

<p align="center">
  <img src="docs/images/earth.png" width="900" alt="Planet Gen: Earth-like terrestrial planet with plate tectonics, biomes, clouds, and atmosphere in the real-time preview">
</p>

## Try it in your browser

**<https://ra100.github.io/planet-gen/>** runs the app without installing anything. It needs a browser with WebGPU: current Chrome or Edge, Safari 26 or newer, or Firefox on Windows and Apple Silicon Macs. Exports go up to 2K there; use the desktop app for 4K to 16K. Details: [docs/WEB.md](docs/WEB.md).

## Download

Grab the latest build from the [Releases page](https://github.com/ra100/planet-gen/releases/latest). Nothing else needs to be installed. The macOS files can arrive later than the others, and a release may lack one of them.

| Platform | File | How to run |
| --- | --- | --- |
| Windows 10/11 (x64) | `planet-gen-*-windows-x86_64.zip` | Unzip anywhere and run `planet-gen.exe` |
| macOS 11+ | `planet-gen-*-macos-arm64.dmg` (Apple Silicon) or `planet-gen-*-macos-x86_64.dmg` (Intel) | Drag **Planet Gen** to Applications. The app is not notarized yet, so the first time right-click it and choose **Open** |
| Linux (glibc 2.35+, e.g. Ubuntu 22.04+) | `planet-gen-*-linux-x86_64.tar.gz` or `planet-gen-*-linux-arm64.tar.gz` | Extract and run `./planet-gen`, or `./install.sh` to add it to your application menu |
| Blender 4.2+ | `planet-gen-blender-*.zip` | See [Blender add-on](#blender-add-on) |

You need a GPU with Vulkan, Metal, or DX12 support (most GPUs from 2018 onward). 8K and 16K exports need a lot of memory; see [Export](#export).

## Your first planet

1. Open the app. It starts on an Earth-like planet.
2. In the **Planet** tab, pick a preset (MARS, OCEAN, SNOWBALL, …) or move **Distance** and **Mass**: the physics model works out the planet type, atmosphere, and climate.
3. Press `N` for a new seed until you like the continents, then fine-tune in **Terrain** and **Climate**.
4. **SAVE AS…** keeps every parameter in a small JSON file you can reload or share.
5. In the right panel, choose a folder and resolution and press **EXPORT TEXTURES**. Load the folder in Blender with the add-on, or use the maps in any renderer.

Press `F1` or `?` in the app for the full list of controls.

## Build from source

```
cargo run --release
```

Requires a recent stable Rust toolchain and OpenEXR for the native EXR writer:

- **Linux:** `apt install libopenexr-dev pkg-config`
- **macOS:** `brew install openexr`
- **Windows:** `vcpkg install openexr:x64-windows`, then point `OPENEXR_INCLUDE_DIR` / `OPENEXR_LIB_DIR` at the install (see `.github/workflows/ci.yml`)

For the browser version, run `trunk serve --release` ([docs/WEB.md](docs/WEB.md)).

Tests: `cargo test --lib`. Releases are built by `.github/workflows/release.yml`; see [docs/RELEASING.md](docs/RELEASING.md).

## Features

**Terrain and tectonics**
- **Plate-driven continents** — continents are blocks of light crust that ride on moving plates, with ocean around them; plate boundaries raise mountain ranges, open rifts and shape the ocean floor
- **Plate motion history** — the Geologic time slider runs plates about Euler poles for up to billions of years: continents drift, collide into supercontinents and rift apart again, leaving sutures, volcanic arcs, and eroded mountain belts
- **Plates view** — plate tint, boundary types, and per-plate velocity arrows, mirroring the terrain shader's plate assignment
- **Continent controls** — number of separate continents (1-10), how much their sizes differ (all equal to one large and many small), and how much of the planet they cover
- **Rivers** — a drainage network across the whole planet cuts branching valleys (stream power law with isostatic rebound); large rivers show with green banks in the preview and the exported albedo
- **Glaciers** — ice of past ice ages gathers above the snow line, flows down the valleys and cuts troughs, lakes and fjords; valley glaciers that are left today show between mountains

**Climate and surface**
- **Hadley cell climate** — latitude-driven temperature, pressure-gradient wind with Coriolis and terrain deflection, rain shadows, continentality; wind belts, storms, rain and cloud follow rotation and air pressure from thin to Venus-like air, and so do snow, sea ice and plants
- **Whittaker biome system** — temperature × moisture lookup with altitude zonation (forest, alpine, rock, snow) and polar ice
- **Atmosphere** — physically based sky with multiple scattering, skylight on ground and clouds, ozone-blue twilight on living worlds
- **Star** — temperature and size from red dwarfs to blue giants set the light, its color and the size of the sun's disk, which the air reddens and flattens at dawn and dusk
- **Auroras** — curtains along the magnetic ovals, in the colors of the air: green for oxygen, violet for nitrogen, rose for hydrogen; scattered patches where the planet has no magnetic field
- **High layers** — green and red airglow at night, night-shining clouds over the summer pole, ice and dust high over MARS, and the upper haze of VENUS and TITAN
- **Night lights** — procedural city lights with cloud occlusion and scattered glow
- **Lava glow, ocean sun glint, rings** — volcanic emission along plate boundaries, PBR specular on water, Saturn-like rings in the equatorial plane with gaps and shadows
- **Rocky and icy worlds** — craters, basins, maria, volcanoes, dust, and frost on airless and thin-air planets; lineae, grooves, and dark lag on ice crusts
- **Giant planets** — above ~3 M⊕ a gas envelope with banded clouds, jets, and storms, coloured by temperature from Neptune to hot Jupiters

**Clouds**
- **Weather solver** — persistent GPU weather fields drive bounded ray-marched stratus, convection, and cirrus with lighting and surface shadows
- **Cloud synthesis** — Clouds > Structure rebuilds each column with weather systems on top of the solver: storm-track cyclones with comma heads, fronts, and dry slots, ridges, tropical cyclones, ITCZ convective clusters, west-coast stratocumulus decks, open cells, cumulus fields, and jet cirrus; dense air calms the storms and closes the cloud into streaked decks; detail is resolution-independent, so 2K and 16K agree
- **Cloud detail** — physical optical depth with two-stream shading and billow erosion turns thin veils into bright decks and broken cumulus in the preview; Clouds > Thin lift (an advanced control) raises faint cloud in both preview and export

**Workflow**
- **Instrument-panel UI** — tabbed control rail (Planet, Terrain, Climate, Look, Render) with simple or advanced controls, live derived properties, curated presets, and a help overlay (F1 or `?`)
- **Save and load planets** — every parameter and the viewport state go to a JSON planet file
- **Undo and redo** — every planet setting, up to 200 steps
- **Save image** — the current view as a PNG, 2048 px or larger
- **Turntable** — one full turn of the planet as numbered PNG frames that loop
- **Selective texture export** — albedo, AO, roughness, cloud density and height, height, emission, water mask, and normals at 2K, 4K, 8K, or 16K, into a folder you choose (remembered between sessions)
- **Smooth AO** — `ao.png` is a broad, hill-scale occlusion field without pixel speckle; it can optionally be baked into the albedo
- **Live link to Blender** — the planet in your Blender scene follows every change you make in the app
- **Blender add-on** — one-click import of exported textures with an auto-wired Principled BSDF, plus a cloud bridge that adds billow detail to the exported clouds at render time

## Planet Types

The app ships with curated presets (Planet tab → PRESETS). Each preset is a full parameter bundle; the physics model derives type, tectonics, atmosphere, and climate from distance, mass, and metallicity. All screenshots use seed 42.

| Preset | Type | Screenshot |
| --- | --- | --- |
| **EARTH** — 1.0 AU, 1.0 M⊕ | Terrestrial · PlateTectonics · 14.9 °C | <img src="docs/images/earth.png" width="360"> |
| **MARS** — 1.52 AU, 0.11 M⊕, dry & cold | Terrestrial · StagnantLid · ThinCO₂ · 6 mbar | <img src="docs/images/mars.png" width="360"> |
| **MOON** — 0.012 M⊕, airless | Terrestrial · StagnantLid · craters and maria | <img src="docs/images/moon.png" width="360"> |
| **VENUS** — 0.72 AU, 92 bar | Terrestrial · cloud deck hides the ground | <img src="docs/images/venus.png" width="360"> |
| **TITAN** — 9.5 AU, 0.02 M⊕, 1.5 bar | IcyRocky · −178 °C · organic smog | <img src="docs/images/titan.png" width="360"> |
| **OCEAN** — no water loss, few landmasses | Terrestrial · mostly ocean | <img src="docs/images/ocean.png" width="360"> |
| **ARCHEAN** — early Earth, 14 h day | Terrestrial · bare continents, methane haze | <img src="docs/images/archean.png" width="360"> |
| **PANGEA** — one supercontinent | Terrestrial · dry interior, one ocean | <img src="docs/images/pangea.png" width="360"> |
| **DESERT** — 0.88 AU, no water to spare | Terrestrial · sand seas · 31 °C | <img src="docs/images/desert.png" width="360"> |
| **SNOWBALL** — 2.7 AU, frozen over with a blue ice belt | IcyRocky · PlateTectonics | <img src="docs/images/snowball.png" width="360"> |
| **HOTHOUSE** — 0.72 AU, 1.6 M⊕, 8 bar | Terrestrial · thick air under streaked cloud decks | <img src="docs/images/hothouse.png" width="360"> |
| **VOLCANIC** — 26 plates, lava emission | Terrestrial · lava at rifts and above sinking plates, seen on the night side | <img src="docs/images/volcanic.png" width="360"> |
| **RINGED** — 1.05 AU, 1.6 M⊕ with ring system | Terrestrial · Saturn-like rings | <img src="docs/images/ringed.png" width="360"> |
| **EARLY MARS** — Mars with 0.5 bar of air and water | Terrestrial · northern ocean, crater lakes, rivers | <img src="docs/images/early-mars.png" width="360"> |
| **EYEBALL** — one side always toward a red star | Terrestrial · open sea under the star, ice elsewhere | <img src="docs/images/eyeball.png" width="360"> |
| **LAVA WORLD** — 0.017 AU, 3.3 M⊕, like Kepler-10 b | HotRocky · magma ocean on the day side, glowing cracks at night | <img src="docs/images/lava-world.png" width="360"> |
| **SUB-NEPTUNE** — 0.3 AU, 8 M⊕ | IceGiant · hydrogen envelope under haze | <img src="docs/images/sub-neptune.png" width="360"> |
| **JUPITER** — 5.2 AU, 318 M⊕ | GasGiant · belts, zones, great spot | <img src="docs/images/jupiter.png" width="360"> |
| **SATURN** — 9.5 AU, 95 M⊕ | GasGiant · muted bands, main rings | <img src="docs/images/saturn.png" width="360"> |
| **NEPTUNE** — 30 AU, 17 M⊕ | IceGiant · methane blue | <img src="docs/images/neptune.png" width="360"> |
| **IO** — 5.2 AU, 0.015 M⊕ | IcyRocky · sulphur plains, lava lakes, red plume rings | <img src="docs/images/io.png" width="360"> |
| **EUROPA** — 5.2 AU, 0.008 M⊕ | IcyRocky · young ice with lineae | <img src="docs/images/europa.png" width="360"> |
| **HOT ROCKY** — Earth preset at 0.10 AU (Distance slider) | HotRocky · airless · 533 °C | <img src="docs/images/hotrocky.png" width="360"> |

MERCURY, URANUS, WARM JUPITER, HOT JUPITER, GANYMEDE, and CALLISTO come as presets too.

### Rivers

On worlds with liquid water and rain, every river finds its way to the sea and cuts a valley. The simulated winds bring the rain: windward coasts and slopes get many rivers, the land behind mountains and far from the sea few. The Terrain tab's River valleys slider sets how deep. Part of the exported EARTH albedo:

<p align="center">
  <img src="docs/images/rivers.png" width="640" alt="Part of the exported EARTH albedo: branching rivers with green banks cross dry land on their way to the sea">
  <img src="docs/images/rivers-panel.png" width="250" alt="Terrain tab with the River valleys and Glaciers sliders">
</p>

### Glaciers and fjords

Where an ice age is cold enough, ice follows the valleys to the sea. It leaves lakes behind, and fjords on cold coasts. The Terrain tab's Glaciers slider sets how deep it cuts. The same part of the exported EARTH albedo with Glaciers at 0 and at 1:

<p align="center">
  <img src="docs/images/glaciers.png" width="900" alt="Left: a smooth cold coast. Right: the same coast with fjords, branching inlets, and white valley glaciers between the mountains">
</p>

### Choosing the air

The Climate tab's advanced controls pick the gases and how much of each. Carbon dioxide and methane warm the planet, light gases make the air reach higher, and the mix colours the sky. AUTO shows the air that fits the planet. EARTH with six different airs:

<p align="center">
  <img src="docs/images/gases.png" width="640" alt="Six Earths. Top: Earth's air, five bar of carbon dioxide with a pale sky, hydrogen with a tall blue rim. Bottom: orange methane smog, eight bar with much methane in deep blue, a cream veil of sulphuric acid">
  <img src="docs/images/gases-panel.png" width="250" alt="Climate tab with chips for eight gases and a slider for each one in the air">
</p>

Top: Earth's own, carbon dioxide at 5 bar, hydrogen. Bottom: methane smog, methane with oxygen at 8 bar, a trace of sulphur dioxide.

### Plate history

The Terrain tab's Geologic time slider (an advanced control) replays plate motion before the present day. The PLATES view shows plate tint, plate boundaries, and each plate's velocity. Earth preset after 1,500 Myr of plate motion:

<p align="center">
  <img src="docs/images/plates.png" width="900" alt="Plates debug view after 1,500 Myr of plate motion, with plate boundaries and velocity arrows">
</p>

### Dawns and dusks

DAWN and DUSK in the Look tab put the camera in a low orbit with the sun at the planet's edge. Drag to choose the land below, and move the sun, the camera height and the exposure from there. The star itself is in the Planet tab:

<p align="center">
  <img src="docs/images/dawn.png" width="640" alt="The sun rising over EARTH's edge in a thin blue and orange line of air, with the DAY, DAWN and DUSK buttons in the Look tab">
  <img src="docs/images/dawns.png" width="640" alt="Morning over EARTH with the sun mirrored in the sea, the sunrise of a red dwarf, a flattened yellow sun setting behind clouds, and dawn in the dusty air of MARS">
</p>

### Auroras

Raise Aurora in the Look tab and turn the planet's night side toward you. The ovals grow with the slider, and the air sets the colors:

<p align="center">
  <img src="docs/images/aurora.png" width="640" alt="EARTH's night side with a green auroral oval around the pole and city lights along the coasts, with the Aurora slider in the Look tab">
  <img src="docs/images/auroras.png" width="640" alt="Green curtains with red tops at EARTH's edge, a rose oval on JUPITER, and scattered green patches on MARS">
</p>

### High layers

Raise High layers in the Climate tab and look along the planet's edge at night or at dusk. The air and the season decide which layers a planet has:

<p align="center">
  <img src="docs/images/high-layers.png" width="900" alt="Left, from the top: EARTH's edge with green and red airglow over blue night-shining clouds, MARS with a thin bright layer above its dust, VENUS with a pale upper haze under green airglow. Right: TITAN from behind with a blue ring around its orange haze">
</p>

### Storms

Storm count, Storm size and Intensity in the Climate tab set the tropical storms of a planet with warm seas, from loose bands to hurricanes with an eye. On giants they set the ovals and spots:

<p align="center">
  <img src="docs/images/storms.png" width="900" alt="Top: one storm at Intensity 0, 0.35, 0.67 and 1, from a curved band to a hurricane with an eye. Bottom: JUPITER with no storms, its natural ones, more of them, and larger ones">
</p>

### Mantle flow

Turn on Mantle flow in the Terrain tab's advanced controls and convection shapes the plates. They part over rising hot rock (orange), sink over cold rock (blue), and continents gather over the cold. Plumes leave chains of volcanoes (yellow dots) that trail along the motion of their plate:

<p align="center">
  <img src="docs/images/mantle.png" width="900" alt="Plates debug view with mantle flow: ridges in cyan over hot rock, trenches in red over cold rock, and a chain of volcanoes">
  <img src="docs/images/mantle-panel.png" width="250" alt="Terrain tab with the Mantle flow switch">
</p>

## Usage

The app opens with a tabbed control rail on the left, the 3D preview in the middle, and derived properties plus export settings on the right. The switch at the top left picks how many controls show. **SIMPLE**, the first choice, has what shapes a planet most. **ADVANCED** adds the rest, including the debug views. The choice is remembered, and it never changes the planet: when a tab leaves out settings that differ from their default, a line below says how many.

Drag a number left or right to change it in small steps, with Ctrl held in ten times finer ones, or click it to type a value. Sliders marked with a dot differ from their default; double-click a slider to reset it.

The full list, advanced controls included:

**Planet:** Distance (AU), Mass (M⊕), stellar metallicity [Fe/H], Axial tilt, Day length, Seed, and Presets.

**Terrain:**
- **Continents** — Continent scale (share of the planet they cover, 1 = like Earth), number of separate continents (1-10), size variety (0 = equal sizes, 1 = one large and the others small)
- **Water & ice** — Water loss (0 = ocean world, 1 = no surface water), river valleys and glaciers (depth, 0 = none)
- **Mountains and plates** — plate count (0 = auto from mass), Geologic time (Myr of plate motion), mountain height, range width, shape warp, detail, optional surface age override
- Continents and mountains need moving plates. On planets without them, such as MARS and MOON, and on giants, these controls are grey. For continents, raise Plate activity to 0.6 or more.

**Climate:**
- **Atmosphere** — pressure, gases, dust, haze, high layers, moisture and season
- **Clouds** — Coverage, Opacity, Detail (0 = raw weather field, 1 = billowed margins and bright cores), Structure (0 = the solver's raw field, 1 = weather systems and cloud regimes, preview and export), Thin lift, wind strength and transport
- **Storms** — count, size and intensity of tropical storms, or of a giant's ovals and spots; SHOW NEXT turns the planet to the next storm

**Look:** day, dawn and dusk views, sun azimuth and elevation, exposure, lens glare, camera height, relief, auroras, night-side development and light color, ring radii and density, lava glow, and per-layer surface and sky toggles.

**Render:** what the preview shows, and Preview quality (LOW, MEDIUM or HIGH, an advanced control): how finely terrain and winds are worked out. LOW is quicker on a slow graphics card and looks nearly the same. Exports do not depend on it.

**Preview:** Drag to rotate, scroll to zoom, middle-click to pan, double-click to reset. SAVE IMAGE writes the current view, map views included, as a PNG. The view bar switches between the lit planet (ALL), texture maps (height, roughness, clouds, cloud density, cloud height, emission, normals, AO), and debug views (plates, temperature, moisture, biome, ocean/ice, boundaries, snow, wind, currents, continentality, pressure).

**Close-ups:** Zooming in refines the terrain to the pixels of the screen, only for the part in view.

<p align="center">
  <img src="docs/images/closeup.png" width="900" alt="Part of the Moon at zoom 8. Left: smooth, blurry craters. Right: the same craters with sharp rims, terraces and many small craters between them">
</p>

**Undo:** UNDO and REDO in the top bar step through planet settings. A slider drag is one step, and turning or zooming the planet is none. Opening a file starts a new history.

**Opening:** use LOAD, drop a planet file onto the window (on Linux this needs X11; Wayland windows do not receive drops yet), or start the app with one: `planet-gen my_planet.json`.

**Sharing:** COPY LINK puts a link on the clipboard that opens the planet, as you see it, in the browser version. The settings are in the link itself; nothing is uploaded.

**Saving:** the top bar has SAVE (overwrite the current file), SAVE AS… (choose a new file), SAVE +1 and LOAD. The current file's name sits beside them, with `•` while there are unsaved changes; the window title shows the same. SAVE +1 writes the next version beside the current file and continues on it: `abc.json` → `abc.001.json` → `abc.002.json`. Versions already ending in a number separated by `.`, `_` or `-` keep their style and padding (`abc_01` → `abc_02`, `abc-v3` → `abc-v4`), and the number goes past the highest existing version, so saving from an older one never overwrites a newer one. Trailing numbers longer than four digits (such as a seed in `planet_3185410`) are treated as part of the name. Saves go through a temporary file, so an interrupted save never leaves a truncated file.

**Turntable:** SAVE TURNTABLE, below the texture export, turns the current view once around the planet's own axis and writes 60 to 480 PNG frames into `<planet>-turntable/` in the export folder. The light and the camera stay put, and the last frame leads back into the first. Turn the frames into a video with, for example, `ffmpeg -framerate 24 -i frame_%04d.png -pix_fmt yuv420p turntable.mp4`.

![Earth turning once](docs/images/turntable.webp) ![Turntable controls](docs/images/turntable-panel.png)

**Shortcuts:** `N` new seed, `R` reset view, arrow keys rotate, `+`/`-` zoom, `S` save as…, `Ctrl+S` save (overwrite the current file), `Ctrl+Shift+S` save the next version, `L` load, `P` save image, `C` copy link, `Ctrl+Z` undo, `Ctrl+Shift+Z` or `Ctrl+Y` redo, `F1` or `?` help.

### Export

Pick a folder (Choose…), a resolution, and layers, then press EXPORT TEXTURES. The folder is remembered between sessions.

| Layer | Files |
| --- | --- |
| Albedo | `albedo.png` (optionally with AO baked in) |
| Ambient occlusion | `ao.png` |
| Roughness | `roughness.png` |
| Clouds | `cloud_density.exr`, `cloud_height.exr`, `wind_drivers.exr`; opt-in `clouds.exr` (reconstruction) and `cloud_drivers.exr` / `climate_drivers.exr` |
| Height | `height.exr` |
| Emission: city lights (grey), magma and lava (in colour, may exceed 1) | `emission.exr` |
| Water mask | `water_mask.png` |
| Normals | `normal.exr` |

<p align="center">
  <img src="docs/images/emission.png" width="640" alt="Exported emission map of LAVA WORLD: a glowing magma ocean on the day side and thin glowing cracks on the dark night side">
</p>

The magma ocean lies below the star, where the star stands in the current view.

Export resolution denotes image height: **16K** writes 32,768 × 16,384 pixels. GPU tiles and row workers stay bounded, and 16K PNG layers stream directly to scanlines; 16K allows up to 12 GiB of owned working memory, including the 6 GiB terrain. Weather fields stay capped at 384px per face; at full Structure the air moves on a 128px grid.

### Blender add-on

Download `planet-gen-blender-*.zip` from the [Releases page](https://github.com/ra100/planet-gen/releases/latest):

1. **Blender 4.2 or newer:** Edit > Preferences > Get Extensions > ⌄ menu > Install from Disk, and pick the zip. **Blender 4.1:** use `planet-gen-blender-*-legacy.zip` under Edit > Preferences > Add-ons > Install.
2. Enable "Planet Gen Importer" if it is not enabled already.
3. **Live planet:** with the app running on the same computer, open the 3D Viewport sidebar (N panel) > Planet Gen tab and press **Connect**. The planet and its clouds appear and follow every change in the app. Not in the browser version.
4. **Exported folder:** in the same tab, "Import Planet" then "Create Planet".
5. For clouds of an exported folder, select a shell sphere and press "Drive Clouds"; "Aligned Surface" puts the albedo on the planet in the same frame.

<p align="center">
  <img src="docs/images/blender-live.png" width="960" alt="The app on the left and Blender on the right, both showing the same planet; the app's Blender section says that Blender has this planet">
</p>

From a source checkout, zip the folder yourself: `cd blender_addon && zip -r ../planet_gen_blender.zip .`

See [blender_addon/README.md](blender_addon/README.md) for the live link, the cloud bridge's controls and headless use.

## Cloud Textures

Export regenerates the weather inputs at bounded resolution from an immutable snapshot, builds the same weather-system catalogue as the preview, and writes the synthesized cloud (Clouds > Structure; `cloud_drivers.exr` keeps the solver's raw fields):

- `cloud_density.exr` — radial optical depth in `Y`
- `cloud_height.exr` — cloud top in `Y` (0–1 represents 0–20 km), plus the layer midpoint, base and top in kilometres in `height_km`, `base_km` and `top_km`; tops above 20 km saturate `Y` while the km channels keep the full value. Most clouds are 2–5 km thick slabs at any altitude, so a renderer that fills its layer from the ground up to `Y` should spread the optical depth over a slab below the top (`top_km - base_km`), not over the whole column: otherwise high, thin cirrus comes out several times more opaque than low decks. A layer that always starts at the ground (Blender PCO) cannot place a base: drive its height from `cloud_density.exr` `Y` instead, so the column grows with optical depth, and keep `cloud_height.exr` for renderers that take a base and top
- `wind_drivers.exr` — tangent wind and speed at weather resolution, used by the Blender cloud bridge

Clear texels are zero in density and height. Use the density texture for cloud opacity, not height as a mask. In Blender, use Non-Color data and multiply the normalized top by 20 to recover kilometres; Blender reads only `Y`, the km channels are for scripts. The CLOUD DENSITY and CLOUD HEIGHT views show exactly these maps and work regardless of cloud visibility and opacity.

Cloud altitude blends neighbouring weather cells by optical mass, so almost-empty cirrus cells next to dense low banks do not produce altitude spikes when the map drives displacement.

## Architecture

```
User Parameters
     |
     v
PlanetParams --> DerivedProperties (physics model)
     |                    |
     v                    v
generate_plates()    WeatherSnapshot --> weather cubemaps
tectonic_history          |                (weather_field.wgsl)
     |                    v
     v               PreviewUniforms + cloud synthesis catalogue
TerrainComputePipeline    |
  (plates.wgsl)           v
     |               preview_cubemap.wgsl
     v                (lit sphere: biomes, clouds,
 TectonicTerrain       atmosphere, cities, rings)
  (6-face cubemap)
     |
     v
 RiverNetwork (rivers.rs), gullies.wgsl --> terrain_ao
     |
     v
 Tiled EXR/PNG export (cloud_export.wgsl, map shaders)
```

**Terrain pipeline:** Plate centers (Fibonacci sphere) and, with Geologic time, their motion history are uploaded to the GPU. `plates.wgsl` assigns each pixel to the nearest plate and builds the heightmap from plate elevation, noise detail, mountain ridges, sutures, arcs, rifts, and ocean-floor variation.

**Weather and preview pipeline:** `weather.rs` publishes bounded, revisioned mass and geometry cubemaps from an immutable snapshot. The fragment shader samples them with the height cubemap, computes temperature, moisture, and biomes, and ray marches the bounded cloud volume, with cloud synthesis rebuilding each column from the solver's fields plus synoptic systems and climatological regimes.

## Project Structure

```
src/
  main.rs               -- App entry point
  app.rs                -- egui UI, parameter controls, pipeline orchestration
  ui/                   -- Instrument-panel theme and widgets
  gpu.rs                -- wgpu device singleton
  planet.rs             -- Planet physics model and derived properties
  planet_file.rs        -- Save/load planet files
  history.rs            -- Undo and redo
  share.rs              -- Links that open a planet in the browser version
  plates.rs             -- CPU plate generation (Fibonacci sphere, Voronoi, clustering)
  tectonic_history.rs   -- Plate motion history (Euler poles, collisions, rifting)
  rivers.rs             -- Planet-wide drainage, valley carving, and river map
  rivers/mesh.rs        -- Evenly scattered points that rivers run between
  rivers/glaciers.rs    -- Ice-age glaciers: troughs, fjords, lakes, and today's valley glaciers
  terrain_compute.rs    -- GPU terrain and wind field pipelines
  terrain_ao.rs         -- Smooth hill-scale ambient occlusion
  weather.rs            -- Revisioned cloud mass and geometry cubemaps
  cloud_synthesis.rs    -- Weather-system catalogue for cloud synthesis
  preview.rs            -- Preview renderer, uniforms, GPU field bindings
  bridge.rs             -- Live link to Blender: sends new maps after every change
  export.rs             -- Tiled equirectangular export with selective layers
  export_staging.rs     -- Memory-mapped staging for large exports
  openexr_writer.rs     -- Native OpenEXR writer (C++ bridge)
  web.rs                -- Browser build: WebGPU setup, loading screen, downloads
  task.rs               -- Background jobs on desktop threads or browser tasks
  storage.rs            -- Export files on disk, or in memory in the browser
  exr_memory.rs, zip_store.rs -- EXR and ZIP writers for the browser
  shaders/
    plates.wgsl              -- Terrain compute: plate assignment + terrain generation
    preview_cubemap.wgsl     -- Preview fragment: biomes, climate, clouds, atmosphere
    weather_field.wgsl       -- Cloud mass and geometry field generation
    cloud_density.wgsl       -- Shared preview/export cloud density
    cloud_synthesis.wgsl     -- Weather systems, cloud regimes, resolution-free detail
    cloud_export.wgsl        -- Optical depth and reconstruction export
    albedo_map.wgsl, normal_map.wgsl, roughness_map.wgsl, emission_map.wgsl
                             -- Export map shaders
blender_addon/          -- Blender importer, live link and cloud bridge
```

## Roadmap

See [Plans.md](Plans.md) for the full implementation plan.

- [x] Phase 1-4: Scaffold, cube-sphere, planet physics, biomes, climate, atmosphere, craters
- [x] Phase 5: Export, clouds, cities, GPU plate terrain, wind, shallow volumetric clouds, save/load
- [x] Phase 7: Blender importer add-on
- [x] Phase 8: Lava, rings, ocean glint, lens flare, smooth AO
- [x] Phase 9a-9b: Boundary physics and plate motion history
- [ ] Phase 9c: Mantle convection
- [x] Phase 10: Polish & distribution (GPU error handling, CI, README)
- [x] Phase 11: Instrument-panel UI
- [x] Phase 12: 8K export stability
- [x] Phase 13: Blender cloud bridge
- [x] Phase 14: Preview cloud detail
- [x] Phase 15: Cloud synthesis
- [x] Phase 16: Rocky worlds
- [x] Phase 17: Blender cloud close-ups
- [x] Phase 18-19: Export progress, downloadable releases
- [x] Phase 20: Giant planets, icy worlds, and rings
- [ ] Phase 21: Browser version (check on real GPUs left)
- [ ] Phase 22: Quick improvements
- [ ] Phase 29: Live link to Blender (maps done; light, settings and camera to come)

## Troubleshooting

- **The app does not start or shows a GPU error.** Update your graphics driver. On Linux, install your distribution's Vulkan driver (`mesa-vulkan-drivers` on Debian/Ubuntu). Run from a terminal with `RUST_LOG=info` to see which GPU was picked.
- **macOS says the app "cannot be opened".** Right-click Planet Gen in Applications and choose Open, or run `xattr -dr com.apple.quarantine "/Applications/Planet Gen.app"`.
- **Windows SmartScreen warns about an unknown publisher.** The build is not code-signed yet; choose More info > Run anyway.
- **8K or 16K export runs out of memory.** 16K needs up to 12 GiB of working memory; try 8K or close other GPU-heavy apps.

Bug reports and ideas are welcome in [Issues](https://github.com/ra100/planet-gen/issues); see [CONTRIBUTING.md](CONTRIBUTING.md).

## Credits

Planet Gen is built on published research, from crater counts to cloud lighting.
[CREDITS.md](CREDITS.md) lists the papers and projects, and what each one is used for.

## License

[MIT](LICENSE)
