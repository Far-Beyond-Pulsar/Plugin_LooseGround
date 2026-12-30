# Plugin_LooseGround

`pulsar.loose_ground`: mud, snow and sand: one layer of loose stuff on whatever is solid, that feet and wheels press,
that slides where it stands too steep, and that wind and water will carry.
Pulsar-Native will vendor this repository at `plugins/vendor/loose_ground`. Until the plugin's root crate lands, only
`sim/` (`loose_ground_sim`) is here, and it builds alone.

## Required for every agent

Before reading, designing, editing, reviewing or briefing any change here,
load the **`helio-architecture`** skill. Its single source is Helio's
[`.agents/skills/helio-architecture/SKILL.md`](https://github.com/Far-Beyond-Pulsar/Helio/blob/main/.agents/skills/helio-architecture/SKILL.md); in a Pulsar-Native
checkout it is at `crates/renderer/helio/.agents/skills/helio-architecture/SKILL.md`.
That applies to bug fixes, perf work, tests and small changes too.

Follow the skill's steps in order and end with its report section (Design,
AAA comparison, Deleted, Verified). Anything you brief (a subagent, another
session or another agent) must load the skill too. The skill is the single
source of these rules: this file only points to it, so change the skill
rather than copying rules here.

## Rules of `loose_ground_sim`

- Integer only: no float token in the library (`sim/tests/no_floats.rs`).
- No dependency, no engine type.
- Amounts are conserved: what a press or a slide takes from one cell is in others.

## Key commands

```
cd sim && cargo test --release
```
