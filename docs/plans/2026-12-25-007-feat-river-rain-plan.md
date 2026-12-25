---
title: Rivers follow the rain that the winds bring
type: feat
status: completed
date: 2026-12-25
origin: R's request of 2026-12-25, Plans.md 23.6
---

# Rivers follow the rain that the winds bring

## Problem

Rivers took their rain from latitude alone. The coast that the wind blows on, the
land behind a mountain range and the middle of a continent all got the same.

## Approach

The weather simulation's wind field runs over the untouched relief before the
rivers are traced (`WindFieldPipeline::prevailing_winds`), once for each solstice.
On a grid with cells of about 100 km, `src/rivers/rain.rs` then lets vapor drift
from the sea with those winds:

- The sea fills the air with vapor. Over land the air loses 3% in every step, and
  plants and soil give a little back.
- High ground holds less vapor, falling to a third over 2.5 km. What a climb
  wrings out falls as extra rain on the slope, and is missing behind it.
- The mean of both seasons multiplies the rain of the climate zone. Runoff,
  valleys, the river map and glacier snow all use the result.

The rain belts now also move with the planet's rotation and mean temperature, as
in the preview.

The order matters: weather reads the terrain that rivers carve. So the rivers use
the wind field over the uncarved relief, not the finished weather. They also ignore
the cloud settings, so moving a cloud slider does not redraw the rivers. Preview and
export trace the same relief and get the same rivers.

## Glacier lakes

R asked why dry land had so many water patches. They were lakes in every hollow that
ice-age glaciers dug: 1437 on EARTH, half of them one or two cells, 71% of their area
on ground below -5 °C. Now a hollow keeps its lake only near the old edge of the ice or
between mountains, where the ground thaws and enough rain falls, and only from four
cells up. Outlets have cut down since, so side valleys run dry. EARTH has 130 lakes
left, PANGEA 8 instead of 2139. Rubble fills the other hollows.

## Limits

- The loss per step, the recycled share and the extra rain on slopes were set by
  eye on EARTH, so that its total runoff stays about the same.
- Glaciers take at most 1.2 times the snow of their zone. With all of it, every
  short slope on a wet coast got a fjord, and the shore looked like a comb.
- The erosion shader's fine gullies and the colours of plants keep their own rain
  maps. The plants already have rain shadows.
- A river does not lose water while it crosses a desert.
