---
title: A real sun, and a camera that can stand near the planet
type: feat
status: completed
date: 2026-12-26
origin: R's request of 2026-12-26, dawns and dusks with a sun disk that follows distance, size and type of the star
---

# A real sun, and a camera that can stand near the planet

## The star (`src/star.rs`)

| Input | Gives |
|---|---|
| Temperature | Color of a black body, white-balanced to sunlight; spectral class |
| Size, AUTO from the temperature on the main sequence (Pecaut & Mamajek 2013) | With temperature and distance: light on the planet, size of the disk |
| Distance | The same |

Climate, air and planet type use the distance at which the Sun would give the same
light, so a star of the Sun's temperature and size changes nothing. Changing the
temperature moves the planet to where it keeps its light; size and distance count as
they are. Files up to version 2 stored a color from 0 to 1, which changed no climate:
they load with the star that color stood for, at the distance that gives the same light.

## The camera (`src/camera.rs`, `look` in `preview_cubemap.wgsl`)

The preview looked along parallel rays from infinitely far away. The sun can then never
stand at the planet's edge with the light to match. With a camera height, each pixel
turns the planet so that its own ray runs along z, and everything after that is drawn as
before. All the way up is the old view.

## The sun in the picture

- The disk has its real size and brightness, darker toward its rim. The air dims and
  reddens it, and bends its light: a setting sun is flattened and stands higher.
- Surfaces and air see the part of the disk above their horizon, so large disks give a
  softer day-night line.
- Clouds catch orange light until the sun is 3° below their horizon. Before, they
  faded to black well ahead of it.
- The disk is laid over the picture after the tone curve, by the share of the pixel it
  covers. Before the curve, even a hundredth of a pixel of sun comes out white, and the
  edge turns into steps.
- Glare is a property of the lens: it keeps its size in the picture, and takes the
  color of the light that gets past the planet. It is a switch, off at first.
- An exposure in stops scales all starlight, not lights of the night.

Choices of ours: the strength and shape of the glare, the brightness at which the disk
keeps its color, and the exposure of 3 stops for the DAWN and DUSK views. Under thick haze, as on
TITAN, these views look at the edge of the haze, from as far above it.

Not done: views from the ground or inside the air, the blue glow around the sun on dusty
Mars, clouds that cover the sun do not dim its glare, sky colors of the scattering
tables still take the sun as a point.
