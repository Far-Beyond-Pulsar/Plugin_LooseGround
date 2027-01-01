# Loose ground: mud, snow, sand and what moves them

Design note, 29 December 2026. Steps 1 to 6 are built, but for what steps 3 and 4 say is open. It answers plan rows 7 (first version: footprints, ruts, trails), 9 (weather on the ground) and 10 (storms and dunes). Read `helio-architecture` before building any of it.

## What it is

One layer of loose stuff that lies on whatever is solid: snow on a roof, mud on a field, sand on rock. Three things act on it: weight presses it, gravity slides it, and wind and water carry it. Mud, snow and sand differ only in numbers.

It is a plugin of its own, `pulsar.loose_ground` (repository `Plugin_LooseGround`). It names no ground kind: voxel terrain, mesh terrain and floors all give their tops through `pulsar_solids`.

## How others do it

| Who | How | Cost, and where it breaks |
|---|---|---|
| Rise of the Tomb Raider (GPU Pro 7, "Deferred Snow Deformation") | A height window that slides with the player, written by a compute pass, filled again over time | Cheap and good up close. Trails outside the window are gone, and the game cannot ask the window anything |
| SnowRunner and Spintires | Mud with a state of its own that wheels cut into and that drags on them | The model that makes mud a game. Only on their own terrain |
| Werner's slab model (1995), used by most dune work since | Slabs of sand hop downwind, drop more easily on sand and in shelter, and slide when too steep | Makes true dune shapes on a coarse grid. Slow to form, so it runs ahead of time or fast forward |

These are from memory of the publications, not checked against them again.

Ours has to do more than the first: several players far apart, a server without a graphics card, saves, planets, digging. So the game owns the state and the picture follows it.

## State

- **Near: cells of 2.5 cm**, a quarter of the smallest terrain block, so that none lies over two blocks, in tiles of 64 x 64 (1.6 m), only where something disturbed the ground. A cell is 4 bytes: how much stuff, how firm it is, how wet it is. A tile is 16 KB, so 1 km of trail a tile wide is 625 tiles, 10 MB.
- **Far, and undisturbed: no state.** How deep it lies at a place is a function of the level's rule or of the weather's account for that area (as wide as the weather's own cells, and 1.6 km near who is there), its height, its slope and its shelter. The same function runs on the processor and the graphics card.
- A tile starts as what the function gives. It is dropped again when what fell or blew has made it the same as the function within what one can see.
- Tiles have a memory limit in settings. Over it, the oldest far from any player go to cells of 10 cm (1 KB), then are dropped.
- **Whole numbers only**, as in `fluids_sim`: what leaves one cell enters another exactly, any order of work gives the same result, and two machines agree.

On a planet the tiles lie on the six faces of `pulsar_solids::round`, in the planet's own frame, so they turn with it.

## What moves it

1. **Weight.** A foot or a wheel presses its shape down until the stuff under it is firm enough for the load. Part becomes firmer (snow), part goes to the rim (mud), the rest follows sideways motion (a rut is dug by a spinning wheel).
2. **Gravity.** Steeper than its own angle, stuff slides to the lower neighbour. Only tiles that changed are looked at, until they rest.
3. **Weather.** Falling snow, melting, rain that wets, sun and wind that dry. Applied as a change of the function; a tile catches up when it is next looked at.
4. **Wind.** Over a speed of its own, loose dry stuff leaves windward cells and drops in shelter. What flies along is drawn as streaks in the frame's gusts (as built), small ripples are drawn, not simulated. Dunes are a part of the ground's own height (row 10, as built in the voxel plugin: its `world/docs/dunes.md`), and storms move them there. This plugin lays its sand and its marks on them again where they went.
5. **Water.** It crosses through `pulsar_liquids` only, as an exact amount moved from one account to the other.

## Who treads on it

Before this, nothing in the engine said where a foot or a wheel comes down: the sound of footsteps guessed its own strides, the wheels knew theirs, and grass has a third kind of row for what pushes it. That was one idea with three owners.

The neutral contract, `crates/core/pulsar_treads`: a plugin registers what it has on the ground this step, each with a place, a shape, how it moves and what it weighs.

- Gives: the character controller of `pulsar.physics` (feet, from its strides until animation says better), `pulsar.vehicles` (wheels), `pulsar.audio` for a character that has no controller. Bodies that rest or roll come with step 3.
- Takes: loose ground, footstep sounds (which then stop guessing), grass that is pushed aside.

## What the game feels

The loose layer does not collide. A foot stands on the solid ground, or higher where pressed stuff holds it, so nothing rebuilds colliders for a footprint. A second small contract answers for a place: what it is, how deep, how firm, how wet. The character is slowed by depth, the wheels get grip and drag from it, sounds and NPC routes can read it.

## What is seen

- **Near (to about 40 m):** a drawer of the G-buffer phase, or of the forward phase, draws the top of the layer as a surface over the ground, from tiles kept on the graphics card. Only changed tiles are sent.
- **Farther:** a pass after the G-buffer covers what faces up with the substance's colour, roughness and normal. It is the same function, so near and far agree, and it works on meshes, voxels and plants alike.
- The two overlap for a few metres, where the near surface sinks to nothing.
- Not in the first version: the layer in the ray tracing scene. Up to 20 cm it matters little. Dunes are ground, so they are in it.

### On a world of blocks

The same state, two looks, chosen by the surface of the ground (the terrain component's `Blocks` or `Smooth`), and a setting for the rest.

- **Smooth:** the top is one surface through the cells, as above.
- **Blocks:** each cell is a small cube, 2.5 cm wide and as high as a whole number of 2.5 cm steps, so a footprint in snow is a print of small cubes. Four of them make a block's side, so the two never cut into each other. The stored amount keeps its full precision: only what is drawn is rounded.
- **Marks stay in the layer. Holes are the terrain's.** Feet, wheels, drifts, puddles and thin ice are in the loose layer. A blast, a dig or a slide that moves more than the layer holds changes real blocks, through the same calls a script digs with, and the layer over them goes with them.
- Snow on roofs and in trees is the layer on what is solid there, so it needs nothing of its own.

Both looks are made with the first picture (step 4) and shown side by side.

## What scales with what

| Cost | Grows with |
|---|---|
| Processor | Feet, wheels and bodies that move on loose ground, and tiles not yet at rest. Not with the world or with how many trails exist |
| Memory | Trails, up to the limit in settings |
| Sent to the graphics card | Tiles changed this frame, 16 KB each |
| Graphics card | The near surface's pixels and one pass over the screen |

## Steps

1. The numbers alone: a crate without the engine (cells, press, slide, rest) with tests: nothing is lost, the order does not matter, a slope ends at its angle, a footprint has its rim. Speed for 1,000 feet a step.
2. `pulsar_treads` with character and vehicles; footstep sounds move to it.
3. The component and its rule (what, how deep, where), tiles, the limit, saving, the character that is slowed (`pulsar_treads::soft`). As built: `README.md`.
4. The near surface and the far cover. As built: `README.md`, "How it is drawn". Open: an example level (a snow field, a mud track, a beach).
5. Wheels: grip, drag, ruts.
6. Weather (row 9), from `pulsar_air::weather`. As built: `README.md`, "The weather". Open: slopes in the sun melt first; rain and snow that fall on one place while the eye is above the clouds.
7. Wind, storms, dunes (row 10). Built: what blows into marks here, the dunes in the voxel plugin.

## Open

- While terrain is still coarse after a jump, the near surface lies at the ground's true height and coarse blocks stand in its light: it is dark until they are gone. Seen on the software graphics card, where that takes a minute. To look at on a real one.
- The height of the ground at 2.5 cm: `pulsar_solids` columns are asked for once a tile, at 10 cm. Between them smooth ground is filled in and blocks are level, so every cell of a block gives the block's own top. To measure.
- A print over the edge between two faces of a planet stays on the face it was made from.
- Snow on mud needs two layers in one tile. The first version has one substance a place.
- Shared play: each machine presses the same treads and gets the same cells, if the treads themselves are shared. Whether that is enough, or tiles must be sent, is to be tested.
