---
title: Clouds drawn once per view, then lit in three dimensions
type: feat
status: completed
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

- The columns hold the optical depth of the low, deep and ice cloud and the heights of the layers. The rays toward the viewer and the sun read each column they pass (`cloud_sun_depth`, `ray_march_cloud_columns`), so that clouds shade themselves, each other and the ground.
- Light scattered many times as octaves of weaker extinction, after Wrenninge et al. (2013). The later octaves keep more energy than in the paper: with halves, thick clouds looked pebbly, like stone.
- Vertical density per layer as a Kumaraswamy distribution with two numbers: dense at the top (stratocumulus), above the middle (cumulus, towers) or in the lower half (ice). Its integral is closed-form; in the prototype it cut the frame from 17 to 3.4 ms.
- Cloud tops approach their greatest height gradually. The old clamp left flat plateaus with a rim. This also changes the exported heights of thick clouds slightly.
- Ice cloud dims what lies below it by a third of its depth, because it scatters mostly forward. At full strength its fibres scratched the decks below.
- The columns' textures have five levels (`cloud_column_mips.wgsl`). Each step toward the sun reads columns averaged over its own length, so that far shadows are soft. With sharp columns and ten steps, a small cloud's long shadow broke into a row of copies; 72 steps still left fine lines at 4° and cost half again as much. Within clouds the finest level is left out, which softens the pebbly puffs.
- On an RTX 4090 at 1024 px the first version took as long as step 1: 3.2 to 3.8 ms while turning EARTH, 1.6 to 2.3 ms while only the light moves.
- Each planet compiles one of two pipelines (`WITH_CLOUD_COLUMNS`): synthesized clouds, or the solver's field at Structure 0, which looks as before.
- Open: clouds farther outside the view than the columns' margin repeat the column at the margin's edge in the longest shadows.

## Later

- The density profile in the exported cloud maps.
- A 4K export takes 39 s with clouds and 21 s without, of which weather and clouds on the GPU are 4 s. Building and writing the maps is the rest.
