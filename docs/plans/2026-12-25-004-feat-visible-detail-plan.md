---
title: Sharp detail only where the camera looks
type: feat
status: active
date: 2026-12-25
origin: Plans.md Phase 25
---

# Sharp detail only where the camera looks

25 December 2026. Based on the code at `56a8347` and a throwaway prototype; the measurements predate step 2.

## What happens today

| Step | Covers | Follows the view? |
|---|---|---|
| Drawing (colour, light, clouds, air) | Only the pixels in the viewport | Yes, already |
| Terrain height | All six cube faces, 768 texels each by default | No: same detail at every zoom |
| Rivers, erosion | Whole planet | No, and must stay so: water crosses the planet |
| Winds and weather | Whole planet, 384 texels per face | No, and must stay so: air circulates |
| Cloud detail with Structure on | Made per pixel from the weather | Yes, already |

So the hidden side costs little today. The loss is sharpness: a 1024 px viewport needs about
5,500 terrain texels per face at zoom 8, and gets 768.

## What the prototype measured

It makes 256-texel terrain tiles at the detail the screen needs, only where they are visible, and
adds the valleys already carved in the coarse planet. 1024 px viewport, software GPU with 4 CPU cores.

| View | Tiles needed | Share of the planet at that detail | Time for the tiles | Whole planet at that detail (extrapolated) |
|---|---|---|---|---|
| Earth, zoom 1 | 57 | 59% | 1.7 s | 2.9 s |
| Earth, zoom 3 | 83 | 5.4% | 2.7 s | 50 s |
| Earth, zoom 8 | 39 | 0.63% | 1.1 s | 175 s |
| Moon, zoom 4 | 50 | 3.3% | 7.1 s | 217 s |
| Moon, zoom 8 | 41 | 0.67% | 6.6 s | 994 s |
| Moon, zoom 20 (capped at 8K) | 11 | 0.18% | 1.8 s | 1,020 s |

Today's 768 terrain takes 1.6 s (Earth) and 6.3 s (Moon) on the same machine. A sharp close-up therefore
costs about as much as the coarse planet does now, or less, except at middle zooms (up to 1.7 times).

**On an RTX 4090 (estimate, not measured):** the repository records 11 ms for one 768 planet, in an
older version of the terrain. Scaled by texels, that is roughly 8 to 17 ms per new Earth view, a few times more for the Moon.
Panning only needs the tiles that come into view.

Drawing at half size took 3.4 to 5.5 times less time than at full size.

## What it does not improve

- The wait after changing a slider: that is rivers and weather, which stay global. The coarser
  weather work covers that.
- River lines, which come from a map of 1024 texels per face and stay soft up close.
- Earth's fine relief: it gets sharper, but it is general noise, and flat coasts turn ragged.
  Cratered worlds gain the most.

## Plan

1. **Sharp terrain on zoom** (`terrain_detail.rs`, done). The coarse planet stays the base. Tiles of
   256 points fill one 4096 × 8192 texture, 512 tiles in 64 MB, and the longest unused ones make room.
   A page table tells the shader which tile lies where. The view sharpens as a whole once all its
   tiles are there. Neighbouring tiles, also across cube faces, share their edge points, so there are
   no seams. Weather, rivers and exports do not change. Turntables stay coarse, because their frames
   look at every side of the planet.
2. **Lighter drawing while moving** (`draft_view.rs`, done first). When a full frame takes
   over 40 ms, the viewport draws at half size during a drag, zoom or slider move, and at full
   size 150 ms after the last change. Faster GPUs always draw at full size. On the software GPU
   the same scripted drag went from 8 drawn frames to 28.
3. **Animations.** The same tile cache, chosen from the camera's view and reused between frames.
   The preview has no perspective camera yet, so a Blender camera needs that added first.
