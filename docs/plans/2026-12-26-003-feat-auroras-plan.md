---
title: Auroras
type: feat
status: completed
date: 2026-12-26
origin: R's idea of 2026-12-25, better rendering from published research (second of three steps, after the light on airless worlds)
---

# Auroras

An Aurora slider in the Look tab, off by default. It sets how active the night
is, from quiet (Kp 1) to a strong storm (Kp 7). The planet decides the rest
(`src/aurora.rs`):

| What | From |
|---|---|
| Ovals around the magnetic poles, wider at midnight than at noon, growing with activity | Feldstein-Starkov model (Starkov 1994; Sigernes et al. 2011) |
| Larger ovals close to the star | Magnetopause distance against the star's wind |
| Ovals or patches | A dipole needs a core that churns (plates or a giant's convection; Nimmo & Stevenson 2000) and turns fast enough (Olson & Christensen 2006). Otherwise the glow is scattered in patches, as on Mars |
| Lean of the magnetic pole | By seed, 4° to 14°; about 50° on ice giants |
| Height of the lower edge | The pressure where the electrons stop: 105 km on Earth |
| Colour | Oxygen green with red above (also from split carbon dioxide), nitrogen violet with a pink lower edge, hydrogen rose |

`aurora_glow` in `preview_cubemap.wgsl` marches the ray through the glowing
layer, in front of the planet and past its edge. Curtains are arcs along the
oval, bent and folded by noise; one thinner than a pixel, or than the step
across it, is drawn as wide as that and dimmer, so it does not flicker. Every
point near a curtain takes height, rays and brightness from where the ray passes
through it; with its own, the steps show as fine lines near the planet's edge.

Choices of ours, not from a paper: the look of the curtains, the rotation limits
(5 to 40 days), and the brightness. Real auroras are many thousand times fainter
than daylight, so like the city lights they are drawn as an eye used to the dark
sees them, and only on the night side.

Not done: their light on snow and clouds below, movement, and an export. They
float above the ground, so they do not belong in `emission.exr`.
