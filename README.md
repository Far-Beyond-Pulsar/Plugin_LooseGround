# Loose ground

Mud, snow and sand for Pulsar (`pulsar.loose_ground`): one layer of loose stuff on whatever is solid, that feet and
wheels press, that slides where it stands too steep, and that wind and water will carry.

**State:** the ground keeps marks, on level ground and all the way round a planet. Nothing draws them yet, they are not
saved, and nothing slows down in them. The plan is in `DESIGN.md`.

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
| `bounded`, `size` | only in a box around the object |

It lies on the highest thing at each place: on a roof, and not under it. Characters with a controller and vehicles
leave marks by themselves, through `pulsar_treads`. **Project Settings > Loose Ground** limits the memory of the marks;
beyond it the oldest fill up again.

## The crates

| Crate | What |
|---|---|
| `sim/` (`loose_ground_sim`) | the ground itself: cells of 2.5 cm in whole numbers, pressed, sliding, at rest. No engine, no dependency |
| `component/` (`loose_ground_component`) | the component, where a cell is on flat ground and on a planet (`place`), what lies where nobody trod (`site`), and the runs beside the game (`marks`) |
| `.` (`loose_ground_plugin`) | the root: registers the component, its system and its settings |

A layer nobody treads on costs a look at the list of treads each frame. Everything else is worked out by a job beside
the game, for the tiles (1.6 x 1.6 m, 32 KB) that something touched.

```
cargo test -p loose_ground_sim -p loose_ground_component -p loose_ground_plugin -p scenedb_impl -p profiling_impl
cargo run --release -p loose_ground_sim --example look <folder>    pictures of prints and ruts, and what 1,000 feet cost
```
