# Loose ground

Mud, snow and sand for Pulsar (`pulsar.loose_ground`): one layer of loose stuff on whatever is solid, that feet and
wheels press, that slides where it stands too steep, and that wind and water will carry.

**State:** the ground keeps marks, on level ground and all the way round a planet, and shows them. Who walks
in it is slowed down by how deep it sinks. A saved game has the
marks. The plan is in `DESIGN.md`.

## In a level

Add a `LooseGroundComponent`:

| Where | What it covers |
|---|---|
| on a planet's own object | that planet, all the way round |
| on any other object | the ground of the level |

| Property | What |
|---|---|
| `substance` | Snow, Mud or Sand |
| `depth` | how deep it lies where nobody trod, up to 1 m |
| `firmness`, `wetness` | from loose to packed, from dry to soaked |
| `look` | Smooth: one surface. Cubes: small cubes of 2.5 cm, for a world of blocks |
| `bounded`, `size` | only in a box around the object |
| `follows_weather` | on: where the level has a weather, that decides how much of it lies and how wet it is. `depth` is then the most that lies, and `firmness` the least |

It lies on the highest thing at each place: on a roof, and not under it. It fills hollows and steps that are lower than
it is deep, and there is less of it where the ground is too steep to hold it. Characters with a controller and vehicles
leave marks by themselves, through `pulsar_treads`, and characters go slower the deeper they sink: where somebody trod
before, it is firm and they do not. **Project Settings > Loose Ground** limits the memory of the marks;
beyond it the oldest fill up again.

A saved game, and a server that keeps its world, have the marks in objects of the plugin's own under the layer's object
(`LooseGroundMarksComponent`, one for 25.6 x 25.6 m). Only those that changed are written again. Marks are of what lay
there: once the level has another substance or depth there, they are gone. What still slid as it was saved stays where it
was until somebody treads there.

## The weather

A level whose sky has a weather (`pulsar_air::weather`) does the rest by itself:

| What | What the weather does to it |
|---|---|
| Snow | lies on the cold heights and not below, gets deeper as it falls, melts by 4 kg/m² a day for each degree over freezing. Above where a summer's day thaws it lies all year |
| Mud | is wet after rain, dries in sun and wind until it holds a foot, and is as hard when it freezes |
| Sand | is wet while it rains |
| Marks in all of them | fill up by as much as falls or blows into them: a storm covers tracks in dry sand and cold snow |

Nobody simulates ground that nobody is near. An account at each corner of squares 1.6 km wide (`weathered`) begins as
the weather has the wide land, adds what falls, melts and dries while somebody is there, and goes back to the land's
mean in two days. What lies where nobody trod follows from it and from the height, by one function that the processor
(`helio_loose_ground_api::weather`) and the shaders (`loose_ground_weather.wgsl`) share, so snow lies on the same
heights near by and from orbit. A tile with marks remembers the account it was last looked after with, and is given the
difference when somebody comes within about 100 m.

The weather's time counts, not the game's (`Weather::runs`): with the weather at a thousandfold, tracks fill as fast. In
the editor nothing runs, and the ground is as the land's weather has it.

## Wet surfaces

Rain wets everything else that it reaches, in every level that has a weather, or clouds that rain
(`rain_mm_per_hour`): rock, roads, roofs, terrain, meshes. No component is needed, and the plugin's other half is not
either: a level without snow, mud or sand has it too.

| What | How it goes |
|---|---|
| Wet | a film of up to 0.4 mm that covers a surface within minutes. Rough stuff gets darker, all of it shinier |
| Puddles | what runs off gathers in the hollows of level ground, up to 8 mm. Drops make rings in them while it rains |
| Dry again | film and puddles dry as open water does in that air, wind and warmth (`weathered::dries`), so the puddles last longest |
| Frozen | below 0 °C ice grows from the top of what stands, by what the air cools it (`freezes`): a skin in half an hour of 6 degrees of frost, all of it after 7 hours. It thaws as fast. Air makes it white, and it has cracks |
| Snow | melts into the hollows where the weather has some on the land, by 4 kg/m² a day for each degree |
| Under a roof | stays dry: the frame's map of what lies open to the sky (`helio_frame_api::shelter`) says what rain reaches, to 256 m around the eye. Further away all counts as open |

Feet and wheels are told of it (`wet::soft`, by `pulsar_treads::soft`), and of the same puddles that are drawn: the
noise is in the shader and in `api/src/wet.rs`, and a test holds one to the other. Tires hold 0.7 of what they do on that
road dry, 0.6 in a puddle and 0.12 on ice, and characters slide on ice. Who asks says with a ray whether a roof is over it.

Three numbers are kept for the place around whoever looks (`component/src/wet.rs`): how much is on it, how full the
hollows are and how much of that is ice. A server keeps three for each
place with players. A place nobody looked after yet is as an hour of its present weather leaves it,
in frost with what the afternoon thawed of the snow. The picture is two passes
(`feature/src/wet.rs`) after the solid surfaces and before snow, mud and sand, which are as wet as they say themselves:
the first says how wet each pixel is, the second changes the colour, the roughness and the normal in the G-buffer, so
light, reflections and fog need nothing of their own. In a dry frame neither is there, and nobody asks for the map.

Where a puddle stands is no simulation: the hollows are a noise of whole cells of 25 cm (`Grid`), the same on every
machine and wherever the eye is, and none is on ground steeper than about 18 degrees. Leaves get a film and no puddle,
what moves gets no puddle either.

Not there yet: feet and wheels make no splash and leave no hole in the ice, light that bounces and mirrors see surfaces as dry, decals lie dry over a wet wall,
and on a graphics card that cannot trace rays only voxel terrain says where a roof is, so the floor under a roof of
meshes gets wet.

## The crates

| Crate | What |
|---|---|
| `sim/` (`loose_ground_sim`) | the ground itself: cells of 2.5 cm in whole numbers, pressed, sliding, at rest. No engine, no dependency |
| `component/` (`loose_ground_component`) | the component, where a cell is on flat ground and on a planet (`place`), what lies where nobody trod (`site`), what the weather did to it (`weathered`), the runs beside the game (`marks`), what a saved game has of them (`kept`), what lies around who looks (`shown`), and how wet the rain makes the rest (`wet`) |
| `api/` (`helio-loose-ground-api`) | what the scene tells a renderer: the layers, and patches of samples around the eye in levels, each twice as coarse as the one before; and how wet the rest is (`wet`) |
| `feature/` (`helio-pass-loose-ground`) | draws them: a surface near the eye, a cover over everything that is open to the sky, and the rain on all else |
| `.` (`loose_ground_plugin`) | the root: registers the component, its systems, its settings and, with the feature `gpu`, what draws it |

## How it is drawn

The surface is part of the G-buffer (`Geometry: Loose Ground`), so light and fog need nothing of their own. It is drawn
from patches of 64 x 64 squares in four levels, to about 35 m, where it sinks into the ground. Its shading follows a
curve through the samples (a quadratic B-spline), not straight lines between them. The cover
(`Geometry: Loose Ground Cover`) is one pass over the screen that colours whatever faces the sky: the ground further
away, roofs, rocks, trees and grass. A pixel that lies under something solid is left as it is.

A pipeline that lights surfaces as it draws them has a second way for both, with the same shaders. The surface is lit in
its own fragment (`Geometry: Lit Loose Ground`, `loose_ground_forward.wgsl`), and the cover is a change that every
surface's shader makes before it is lit (`loose_ground_change.wgsl`, `helio_frame_api::surface_change`):
`Geometry: Loose Ground Layers` puts everything the cover knows into two storage buffers, one with the patches of all
layers and one with the rest. The second way of the cover is there only when a surface says that it moves by itself
(`SURFACE_FLAG_MOVES` of Helio's surface contract), because snow would lie on characters and vehicles without it. Until
the contract has the flag, a level with loose ground takes the G-buffer there too, and so does a device whose surfaces
have no room for changes.

Wet surfaces always take the G-buffer. A puddle needs the normal of the drawn face, which the wet pass gets from the
depth of the pixels beside it, and a surface's change is told only the shading normal.

The frame's light rays meet the surface as well (`loose_ground_rays.wgsl`), so a print lies in the shadow of its own
wall and snow lights what stands in it. A ray passes over a patch that it stays above in one step, and walks from cell
to cell through the others, for 32 cells of each size at most. It meets what is drawn: the tests send a ray through
every pixel of a patch, and cubes are where they are drawn to a thousandth of a millimetre, the smooth surface to 4 mm.

Where the frame has a wind of more than 6 m/s, dry sand and dry, loose snow fly along over the ground
(`loose_ground_flies.wgsl`): soft streaks of 3 m and of 9 m in the field the gusts are, so they go with them and are
thick where a gust is. They colour the surface and the cover, nothing is simulated.

At most twice as much as the layer is deep stays in a hollow (`sim/src/lay.rs`), which is what a valley line between
blocks takes to be filled without dents.

The shaders take their look and their shape from the same places (`loose_ground_look.wgsl`,
`loose_ground_patches.wgsl`) and know places from the eye alone (`loose_ground_place.wgsl`), so a footprint on a planet
of the Earth's size is where it should be to a hundredth of a millimetre.

From further than 30 km only the cover is drawn, over all six faces of a planet, from a map of the land's weather of
49 x 49 places a face that is read a row a frame.

What is not there yet: a sunny slope melts no sooner than a shady one, rays do not see the cover, only the surface near by, and the ground under a planet that spins has
no motion for it.

A layer nobody treads on costs a look at the list of treads each frame. Everything else is worked out by a job beside
the game, for the tiles (1.6 x 1.6 m, 32 KB) that something touched.

```
cargo test -p helio-loose-ground-api -p helio-pass-loose-ground
cargo test -p loose_ground_sim -p loose_ground_component -p loose_ground_plugin -p scenedb_impl -p profiling_impl
cargo run --release -p loose_ground_sim --example look <folder>    pictures of prints and ruts, and what 1,000 feet cost
```
