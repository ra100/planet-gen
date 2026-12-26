---
title: A live link between the app and Blender
type: feat
status: active
date: 2026-12-26
origin: R's request of 2026-12-26, a "seamless" bridge without manual refresh
---

# A live link between the app and Blender

Five steps, one pull request each: live maps, light from the planet, settings in
Blender, linked camera, final render in layers. Renders are in Cycles. The rows of
Phase 29 in `Plans.md` say when each is done.

## Step 1: live maps

| Part | Choice | Why |
|---|---|---|
| Connection | The app listens on 127.0.0.1, any free port; port and key are in a file only the user can read | Nothing to set up, and no other user or web page can connect |
| Messages | Lines of JSON (`Request` and `Message` in `bridge.rs`) | Easy to extend with settings and camera |
| Maps | Files of a small export in a temporary folder | The same code as the export, and Blender loads files faster than Python can take pixels from a socket |
| Threads | The app makes maps on a thread and GPU device of its own; the add-on looks for messages from a timer | The preview goes on, a hidden window does not matter; Blender forbids threads |
| New maps in Blender | A new image takes the place of the old one everywhere (`user_remap`), and the old one is removed at the next swap | A Cycles viewport keeps the old pixels of a reloaded image, and mixes up images when a new one lands at the address of a removed one |
| When | Only when a setting changes that the maps show (`same_maps`). A newer change stops the maps being made; so does a render in Blender or an export in the app | |

Exports below 4K read their staged terrain in regions that were too large for a small
map, which cost 16 of 46 s at 1K on a software GPU. Region size now follows the map.

Side by side, the exported maps turned out to be the mirror image of the planet in the
app: the preview draws the y axis down the screen, the export put +y in the top row.
All exports now start at -y.

Planets whose air is too thin for weather clouds (`scene::has_clouds`) get no cloud
maps, as in the preview, and the cloud shell is hidden.
