---
title: Clouds drawn once per view, then lit in three dimensions
type: feat
status: active
date: 2026-12-26
origin: R's request of 2026-12-26 (faster, finer and more realistic clouds)
---

# Clouds drawn once per view, then lit in three dimensions

## Why

On an RTX 4090 clouds took 80 to 90 % of a preview frame of EARTH: 6.0 to 8.5 ms at 1024 px against 0.5 to 1.3 ms without them. Cloud synthesis ran twice for every pixel, for the cloud and for its shadow on the ground, in every frame. Its result depends on the direction and the size of a pixel only, not on the light.

## Step 1: columns in a pass of their own (this plan's first pull request)

- `fs_cloud_columns` writes each pixel's synthesized column (mass and layer heights) into two `Rgba16Float` textures. The clouds read their pixel's column, so the picture stays the same; the shadows read the column between the ground and the sun with linear filtering.
- The textures reach beyond the view by at least the length of a shadow (`CloudColumns::margin`).
- The CLOUD DENSITY map reads them too. The interactive preview keeps the columns until the view, a setting other than the light and the colours, the terrain or the weather changes. Saved images and turntables always draw them anew.
- Result on the RTX 4090 at 1024 px, EARTH at zoom 1 to 10: 3.2 to 3.8 ms while turning, 2.2 to 2.6 ms while only the light moves (`planet_capture --time 60`).
- Without synthesis (Structure 0) nothing changes.
- Exports are untouched: they already synthesize each column once.

## Step 2: light through the clouds' real shape (second pull request)

- The rays toward the viewer and the sun read the column they pass, so that puffs shade themselves and each other and cast shadows on the ground.
- Light scattered many times as octaves of weaker extinction (Wrenninge 2013, a = b = 1/2) in place of a fixed share.
- Vertical density per layer as a Kumaraswamy distribution with two numbers: dense at the top (stratocumulus), in the middle or at the base (thick ice cloud). Its integral is closed-form; in the prototype it cut the frame from 17 to 3.4 ms.
- Open: thick decks look pebbly close up and need smoother tops; columns for long shadows from outside the view.

## Later

- The density profile in the exported cloud maps.
- A 4K export takes 39 s with clouds and 21 s without, of which weather and clouds on the GPU are 4 s. Building and writing the maps is the rest.
