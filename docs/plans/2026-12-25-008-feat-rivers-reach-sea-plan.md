---
title: Rivers reach the sea
type: feat
status: completed
date: 2026-12-25
origin: R, "is there a way to fix the weird thing, when a big river just ends up inlands"
---

# Rivers reach the sea

## Problem

Everything below sea level counted as sea. EARTH has 415 separate hollows like that
besides its ocean, most of them one to three cells, and PANGEA's largest river ended in
one. Glaciers near them opened "fjords" into them, which speckled lowlands with water.

## What happens now (`src/rivers/inland.rs`)

- Water bodies under 0.5% of the planet (the Mediterranean) are not sea. Rivers have
  filled the hollow with silt to 50 m above the sea.
- Water rises to the rim of the hollow, spills over, and the river cuts down the outlet
  on its way to the sea. Hollows of eight cells or more hold a lake; smaller ones are land.
- Lakes lose water to the air. Where more would evaporate than arrives, the lake has no
  outlet and only the size that its water can feed, like the Caspian. If such a lake
  would draw in a river that passes by, it gets its outlet back.
- The river map has a fourth channel for lakes, which get the colour, gloss and winter
  ice of water in the preview, in albedo and roughness maps and in the water mask.
- Glacier lakes also need rain that keeps up with evaporation, and at least 300 to 500 mm
  a year.
- Fine close-up relief cannot open pools of sea in the middle of the land.

## Numbers

Visible rivers that end inland: none on EARTH, one on PANGEA, in a lake that fits it.
EARTH has about 125 lakes, the largest 2.9 million km².

Time for the river network on a 4-core CPU, in the background: EARTH 3.9 s and DESERT
5.8 s, after 7.7 s and 16.5 s at first. Every round of cutting now traces the rivers
once and settles the lakes with the same result, instead of up to eight times. Steps
that treat every cell alone run on all cores (`task::for_all`), and in the browser they
pause every 30 ms.

## Limits

- Worlds without river valleys keep their hollows as they were.
- Weather and winds still see the hollows as water.
- The bed of the outlet above the lake is not lowered as far as the lake.
