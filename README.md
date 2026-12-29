# Loose ground

Mud, snow and sand for Pulsar: one layer of loose stuff on whatever is solid, that feet and wheels press, that slides
where it stands too steep, and that wind and water will carry.

**State:** the first step only. `sim/` (`loose_ground_sim`) has the cells and what presses and slides them, with tests.
No component, no renderer, no weather yet. The plan is in `DESIGN.md`.

```
cd sim
cargo test --release
cargo run --release --example look <folder>    pictures of prints and ruts, and what 1,000 feet cost
```
