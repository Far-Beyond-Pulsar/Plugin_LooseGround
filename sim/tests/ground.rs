//! What must hold of loose ground whatever its numbers are.

use loose_ground_sim::*;

/// Flat ground under `deep` mm of loose stuff, `wet`.
struct Flat {
    of: Substance,
    deep: i32,
    firm: u8,
    wet: u8,
}

impl Site for Flat {
    fn lay(&self, _: TileKey, ground: &mut [i32], cells: &mut [Cell]) -> bool {
        ground.fill(0);
        // How much lies `deep`: the depth of 64 units tells how tall each is.
        let tall = self.of.depth(Cell {
            amount: 6_400,
            firm: self.firm,
            wet: 0,
        });
        let amount = (i64::from(self.deep * MM) * 6_400 / i64::from(tall)) as u16;
        cells.fill(Cell {
            amount,
            firm: self.firm,
            wet: self.wet,
        });
        true
    }
}

const KINDS: [(&str, Substance, i32, u8, u8); 4] = [
    ("fresh snow", Substance::SNOW, 300, 0, 0),
    ("mud", Substance::MUD, 120, 60, 200),
    ("dry sand", Substance::SAND, 200, 0, 0),
    ("damp sand", Substance::SAND, 200, 60, 90),
];

fn site(kind: usize) -> Flat {
    let (_, of, deep, firm, wet) = KINDS[kind];
    Flat {
        of,
        deep,
        firm,
        wet,
    }
}

fn metres(m: f64) -> i64 {
    (m * 40.0 * PLACE as f64).round() as i64
}

/// A boot of 28 x 10 cm with someone of 80 kg on it.
fn boot(at: [f64; 2]) -> Tread {
    Tread {
        face: 0,
        place: at.map(metres),
        along: [TURN, 0],
        sole: Sole::Round {
            half: [metres(0.14), metres(0.05)],
        },
        load: 785,
        push: [0, 0],
    }
}

fn all(field: &Field) -> u64 {
    field.tiles().map(|(_, tile)| tile.amount()).sum()
}

fn laid(field: &Field, site: &Flat) -> u64 {
    let (mut ground, mut cells) = (vec![0; SIDE * SIDE], vec![Cell::default(); SIDE * SIDE]);
    site.lay(
        TileKey {
            face: 0,
            at: [0, 0],
        },
        &mut ground,
        &mut cells,
    );
    cells.iter().map(|c| u64::from(c.amount)).sum::<u64>() * field.tiles().count() as u64
}

fn rest(field: &mut Field, site: &Flat) -> usize {
    (0..5_000)
        .find(|_| !field.settle(site))
        .expect("it comes to rest")
}

fn height(field: &Field, at: [i32; 2]) -> i32 {
    let side = SIDE as i32;
    let key = TileKey {
        face: 0,
        at: at.map(|c| c.div_euclid(side)),
    };
    let on = at.map(|c| c.rem_euclid(side) as usize);
    let index = on[1] * SIDE + on[0];
    let tile = field.tile(key).expect("a tile there");
    tile.ground[index] + field.substance().depth(tile.cells[index])
}

/// Nothing is made or lost, whoever walks and spins where, over the edges of tiles too.
#[test]
fn nothing_is_lost() {
    for (kind, (name, ..)) in KINDS.into_iter().enumerate() {
        let site = site(kind);
        let mut field = Field::new(site.of);
        for step in 0..60 {
            let t = f64::from(step);
            let mut tread = boot([t * 0.11 - 2.0, (t * 0.7).sin()]);
            tread.along = [
                ((t * 0.3).cos() * TURN as f64) as i64,
                ((t * 0.3).sin() * TURN as f64) as i64,
            ];
            tread.push = [-tread.along[0], -tread.along[1]];
            tread.load = 400 * (step as u64 % 9);
            field.press(&tread, &site);
            field.settle(&site);
            assert_eq!(all(&field), laid(&field, &site), "{name} step {step}");
        }
        rest(&mut field, &site);
        assert_eq!(all(&field), laid(&field, &site));
    }
}

/// A print is as deep as such ground lets a person sink, and holds them the second time.
#[test]
fn a_boot_sinks_as_far_as_it_should() {
    // Millimetres: fresh snow of 30 cm to near the ground, mud over the ankle, sand a little.
    let expected = [(120, 270), (15, 120), (2, 40), (1, 25)];
    for (kind, (least, most)) in expected.into_iter().enumerate() {
        let site = site(kind);
        let mut field = Field::new(site.of);
        let first = field.press(&boot([0.8, 0.8]), &site);
        let deep = first.deep / MM;
        assert!(
            (least..=most).contains(&deep),
            "{}: {deep} mm",
            KINDS[kind].0
        );
        if first.through {
            continue;
        }
        let again = field.press(&boot([0.8, 0.8]), &site);
        let more = (first.height - again.height) / MM;
        assert!(
            more <= deep / 2,
            "{}: {more} mm more after {deep}",
            KINDS[kind].0
        );
    }
}

/// What is told to who asks before treading is what treading there does, where whole cells are under
/// the sole.
#[test]
fn it_says_how_deep_a_sole_will_sink() {
    for (kind, (name, ..)) in KINDS.into_iter().enumerate() {
        let site = site(kind);
        let mut fresh = [Cell::default()];
        site.lay(
            TileKey {
                face: 0,
                at: [0; 2],
            },
            &mut [0],
            &mut fresh,
        );
        for load in [20u64, 200, 2_000] {
            // 40 x 40 cm.
            let tread = Tread {
                sole: Sole::Square {
                    half: [metres(0.2); 2],
                },
                load,
                ..boot([0.8, 0.8])
            };
            let mut field = Field::new(site.of);
            let sunk = field.press(&tread, &site).deep;
            let said = site.of.sinks(fresh[0], load * 100 / 16);
            assert!(
                (said - sunk).abs() <= MM,
                "{name} under {load} N: {said}, {sunk}"
            );
        }
    }
}

/// Twice the weight never sinks less.
#[test]
fn more_weight_sinks_deeper() {
    for (kind, (name, ..)) in KINDS.into_iter().enumerate() {
        let site = site(kind);
        let mut last = 0;
        for load in [50, 200, 785, 2_000, 8_000, 40_000] {
            let sunk = Field::new(site.of).press(
                &Tread {
                    load,
                    ..boot([0.8, 0.8])
                },
                &site,
            );
            assert!(sunk.deep >= last, "{name} under {load} N");
            last = sunk.deep;
        }
        assert!(last > 0);
    }
}

/// What mud gives way with stands beside the print; snow mostly gets firmer.
#[test]
fn mud_has_a_rim_and_snow_has_little() {
    let rim = |kind: usize| {
        let site = site(kind);
        let mut field = Field::new(site.of);
        let sunk = field.press(&boot([0.8, 0.8]), &site);
        rest(&mut field, &site);
        let flat = site.deep * MM;
        let beside = (24..40).map(|y| height(&field, [32, y])).max().unwrap();
        f64::from(beside - flat) / f64::from(sunk.deep)
    };
    let (snow, mud) = (rim(0), rim(1));
    assert!(mud > 0.15, "mud's rim is {mud} of the print's depth");
    assert!(snow < 0.5 * mud, "snow's is {snow}, mud's {mud}");
}

/// A spinning wheel throws the ground out behind it.
#[test]
fn a_push_sends_it_that_way() {
    let site = site(1);
    let mut field = Field::new(site.of);
    field.press(
        &Tread {
            push: [-TURN, 0],
            ..boot([0.8, 0.8])
        },
        &site,
    );
    let sum = |cells: std::ops::Range<i32>| -> i64 {
        let flat = site.deep * MM;
        cells
            .map(|x| i64::from((height(&field, [x, 32]) - flat).max(0)))
            .sum()
    };
    let (behind, ahead) = (sum(20..32), sum(32..44));
    assert!(behind > 4 * ahead.max(1), "{behind} behind, {ahead} ahead");
}

/// A heap slides until no side of it is steeper than the stuff stands.
#[test]
fn a_heap_rests_at_its_own_angle() {
    struct Heap;
    impl Site for Heap {
        fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]) -> bool {
            ground.fill(0);
            if tile.at == [0, 0] {
                for y in 28..36 {
                    for x in 28..36 {
                        cells[y * SIDE + x].amount = 40_000;
                    }
                }
            }
            true
        }
    }
    let of = Substance::SAND;
    let mut field = Field::new(of);
    // A feather's step wakes it.
    field.press(
        &Tread {
            load: 100_000,
            ..boot([0.8, 0.8])
        },
        &Heap,
    );
    let before = all(&field);
    let steps = (0..20_000)
        .find(|_| !field.settle(&Heap))
        .expect("it comes to rest");
    assert_eq!(all(&field), before);
    let limit = CELL * of.stands[0] as i32 / 256;
    let mut steepest = 0;
    for y in 2..62 {
        for x in 2..62 {
            let here = height(&field, [x, y]);
            for there in [[x + 1, y], [x, y + 1]] {
                steepest = steepest.max((here - height(&field, there)).abs());
            }
        }
    }
    // What slid under a tread may be firmer and stand steeper; loose sand never does.
    assert!(
        steepest >= limit * 9 / 10,
        "it stands at all: {steepest} of {limit}"
    );
    let firm = CELL * of.stands[1] as i32 / 256;
    assert!(steepest <= firm, "{steepest} of {firm} after {steps} steps");
}

/// The same steps give the same ground, bit for bit.
#[test]
fn the_same_steps_give_the_same_ground() {
    let walk = || {
        let site = site(2);
        let mut field = Field::new(site.of);
        for step in 0..40 {
            field.press(&boot([f64::from(step) * 0.2 - 3.0, 0.4]), &site);
            field.settle(&site);
        }
        field
            .tiles()
            .map(|(key, tile)| (key, tile.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(walk(), walk());
}

/// Blocks of 10 cm on a hill, with a wall of 3 m: what lies on them was laid at rest.
struct Blocks {
    of: Substance,
    cover: Cell,
}

impl Site for Blocks {
    fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]) -> bool {
        let margin = self.of.margin(self.cover, 1);
        let wide = SIDE + 2 * margin;
        let side = SIDE as i32;
        let high = |x: i32, y: i32| {
            let (x, y) = (x.div_euclid(4), y.div_euclid(4));
            let bumps = (x * 7 + y * 13).rem_euclid(5) / 2 + x.div_euclid(3) + y.div_euclid(2);
            (bumps + if x > 20 { 30 } else { 0 }) * 100 * MM
        };
        let around: Vec<i32> = (0..wide * wide)
            .map(|index| {
                let on = [index % wide, index / wide].map(|n| n as i32 - margin as i32);
                high(tile.at[0] * side + on[0], tile.at[1] * side + on[1])
            })
            .collect();
        for (index, ground) in ground.iter_mut().enumerate() {
            *ground = around[(index / SIDE + margin) * wide + index % SIDE + margin];
        }
        let lies = vec![self.of.depth(self.cover); around.len()];
        self.of.lie(self.cover, 1, &around, &lies, margin, cells);
        true
    }
}

/// What nobody touched rests as it was laid, over the edges of its tiles too: waking it
/// (reading the ground again after it changed and changed back) moves next to nothing. A cell
/// gives at most an eighth of what is too much, and laying rounds down by under 6/64 mm.
#[test]
fn it_is_laid_at_rest() {
    for (name, of, deep, firm, wet) in KINDS {
        let cover = Cell {
            amount: of.amount_for(deep * MM, firm),
            firm,
            wet,
        };
        let site = Blocks { of, cover };
        let mut field = Field::new(of);
        let keys: Vec<_> = (0..4)
            .map(|n| TileKey {
                face: 0,
                at: [n % 2, n / 2],
            })
            .collect();
        // A weight of nothing lays the tiles.
        for key in &keys {
            let mut nothing = boot(key.at.map(|n| f64::from(n) * 1.6 + 0.8));
            nothing.load = 0;
            field.press(&nothing, &site);
        }
        struct Moved<'a>(&'a Blocks);
        impl Site for Moved<'_> {
            fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]) -> bool {
                let known = self.0.lay(tile, ground, cells);
                ground.iter_mut().for_each(|ground| *ground += 1);
                known
            }
        }
        let before = all(&field);
        assert!(before > 0, "{name}: something lies there");
        for site in [&Moved(&site) as &dyn Site, &site] {
            for key in &keys {
                field.ground_changed(*key, site);
            }
        }
        assert!(!field.rests(), "{name}: all of it was looked at again");
        let was: Vec<_> = keys.iter().map(|key| field.tile(*key).cloned()).collect();
        while field.settle(&site) {}
        for (key, was) in keys.iter().zip(was) {
            let (was, is) = (was.unwrap(), field.tile(*key).unwrap());
            for (was, is) in was.cells.iter().zip(&is.cells) {
                assert!(
                    was.amount.abs_diff(is.amount) <= 8,
                    "{name}: {was:?} {is:?}"
                );
            }
        }
    }
}

/// A tile that is let go is what the site says again, and is told of.
#[test]
fn a_forgotten_tile_is_as_it_was() {
    let site = site(0);
    let mut field = Field::new(site.of);
    field.press(&boot([0.8, 0.8]), &site);
    field.take_changed();
    let key = TileKey {
        face: 0,
        at: [0, 0],
    };
    field.forget(key);
    assert!(field.tile(key).is_none());
    assert!(field.take_changed().contains(&key));
    let sunk = field.press(&boot([0.8, 0.8]), &site);
    assert!(sunk.deep > 100 * MM, "fresh snow again: {sunk:?}");
}

/// What falls on steps of 10 cm fills them: its top is a slope, and no more is on a roof's edge
/// or by its wall for the drop there.
#[test]
fn it_fills_steps_and_not_storeys() {
    let of = KINDS[0].1;
    let cover = Cell {
        amount: of.amount_for(200 * MM, 0),
        firm: 0,
        wet: 0,
    };
    let margin = of.margin(cover, 1);
    let wide = SIDE + 2 * margin;
    let lie = |ground: &dyn Fn(i32) -> i32| {
        let row: Vec<i32> = (0..wide as i32)
            .map(|x| ground(x - margin as i32))
            .collect();
        let ground = row.repeat(wide);
        let mut cells = vec![Cell::default(); SIDE * SIDE];
        let lies = vec![of.depth(cover); ground.len()];
        of.lie(cover, 1, &ground, &lies, margin, &mut cells);
        let top = |x: usize| ground[x + margin] + of.depth(cells[SIDE * 32 + x]);
        (0..SIDE).map(top).collect::<Vec<_>>()
    };
    // A step each metre.
    let tops = lie(&|x| x.div_euclid(40) * 100 * MM);
    for pair in tops.windows(2) {
        let rise = pair[1] - pair[0];
        assert!((0..=6 * MM).contains(&rise), "{} mm a cell", rise / MM);
    }
    // A roof 3 m over the ground, whose edge is in the middle.
    let tops = lie(&|x| if x < 32 { 3000 * MM } else { 0 });
    let deep = of.depth(cover);
    assert_eq!((tops[0], tops[63]), (3000 * MM + deep, deep));
    assert!(tops[33] <= deep, "no drift by the wall");
}

/// A wheel that rolls leaves an even track: where one step ends and the next begins is less of a
/// ridge than a tyre's own pattern (8 mm) would leave.
#[test]
fn a_track_is_even_along() {
    for (kind, (name, ..)) in KINDS.into_iter().enumerate() {
        let site = site(kind);
        let mut field = Field::new(site.of);
        for step in 0..40 {
            let wheel = Tread {
                sole: Sole::Square {
                    half: [metres(0.125), metres(0.11)],
                },
                load: 3_500,
                ..boot([f64::from(step) * 0.1, 0.8])
            };
            field.press(&wheel, &site);
            field.settle(&site);
        }
        while field.settle(&site) {}
        let along: Vec<i32> = (40..120).map(|x| height(&field, [x, 32])).collect();
        let (low, high) = (along.iter().min().unwrap(), along.iter().max().unwrap());
        let deep = site.deep * MM - low;
        assert!(deep > 20 * MM, "{name}: {} mm deep", deep / MM);
        let off = high - low;
        assert!(off <= 5 * MM, "{name}: {} mm uneven", off / MM);
    }
}

/// Ground that is not known yet: who treads there gets a guess that is not kept, and a mark that
/// was there stays.
#[test]
fn a_mark_waits_for_its_ground() {
    struct Loading;
    impl Site for Loading {
        fn lay(&self, _: TileKey, ground: &mut [i32], _: &mut [Cell]) -> bool {
            ground.fill(i32::MIN / 2);
            false
        }
    }
    let site = site(0);
    let mut field = Field::new(site.of);
    field.press(&boot([0.8, 0.8]), &site);
    let marks: Vec<_> = field
        .tiles()
        .map(|(key, tile)| (key, tile.clone()))
        .collect();
    field.press(&boot([8.0, 8.0]), &Loading);
    for (key, _) in &marks {
        field.ground_changed(*key, &Loading);
    }
    field.forget_guesses();
    let left: Vec<_> = field
        .tiles()
        .map(|(key, tile)| (key, tile.clone()))
        .collect();
    assert!(left == marks);
}

/// A tile comes back as it was, from few bytes, and what is no tile is told apart.
#[test]
fn a_tile_is_written_and_read() {
    let of = Substance::SNOW;
    let site = Blocks {
        of,
        cover: Cell {
            amount: of.amount_for(300 * MM, 0),
            ..Cell::default()
        },
    };
    let mut field = Field::new(of);
    for step in 0..8 {
        field.press(&boot([0.4 + 0.6 * f64::from(step), 0.8]), &site);
    }
    while field.settle(&site) {}
    let mut bytes = Vec::new();
    for (_, tile) in field.tiles() {
        tile.write(&mut bytes);
    }
    let each = bytes.len() / field.tiles().count();
    assert!(each < 8_000, "{each} bytes a tile of 32 KB");
    let mut from = &bytes[..];
    let mut again = Field::new(of);
    for (key, tile) in field.tiles() {
        let read = Tile::read(&mut from).unwrap();
        assert!(read == **tile);
        again.put(key, read.into());
    }
    assert!(from.is_empty() && again.rests());
    for end in [0, 1, bytes.len() / 3] {
        let mut from = &bytes[..end];
        while Tile::read(&mut from).is_some() {}
    }
    assert!(
        Tile::read(&mut &[0u8, 0xff, 0xff, 0x7f][..]).is_none(),
        "too many cells"
    );
}

/// Snow, mud or sand on level ground under a weather.
struct Under {
    of: Substance,
    since: Since,
}

impl Site for Under {
    fn lay(&self, _: TileKey, ground: &mut [i32], cells: &mut [Cell]) -> bool {
        ground.fill(0);
        cells.fill(self.since.cover);
        true
    }

    fn since(&self, _: TileKey, _: i32) -> Since {
        self.since
    }
}

impl Under {
    /// With `deep` mm of `kind` on the ground.
    fn new(kind: usize, deep: i32) -> Self {
        let (_, of, _, firm, wet) = KINDS[kind];
        let amount = of.amount_for(deep * MM, firm);
        let cover = Cell { amount, firm, wet };
        let since = Since { cover, filled: 0 };
        Self { of, since }
    }

    fn deep(&mut self, deep: i32) {
        self.since.cover.amount = self.of.amount_for(deep * MM, self.since.cover.firm);
    }

    fn turn(&self, field: &mut Field) {
        let tiles: Vec<_> = field.tiles().map(|(key, _)| key).collect();
        for tile in tiles {
            assert!(field.is_behind(tile, self));
            assert!(field.weather(tile, self));
            assert!(!field.is_behind(tile, self));
        }
        while field.settle(self) {}
    }

    /// A print in the middle of a tile, and how much lower than all round it is, in mm.
    fn print(&self) -> (Field, i32) {
        let mut field = Field::new(self.of);
        field.press(&boot([0.8, 0.8]), self);
        while field.settle(self) {}
        let deep = self.lower(&field);
        (field, deep)
    }

    fn lower(&self, field: &Field) -> i32 {
        (self.of.depth(self.since.cover) - height(field, [32, 32])) / MM
    }
}

/// As much snow falls on a print as beside it, so it is as deep as before, until as much blew
/// into it as fills it: then it is gone, and its tile with it.
#[test]
fn snow_falls_on_prints_and_wind_fills_them() {
    let mut site = Under::new(0, 200);
    let (mut field, deep) = site.print();
    assert!(deep > 100, "{deep} mm");
    site.deep(230);
    site.turn(&mut field);
    let after = site.lower(&field);
    assert!((after - deep).abs() <= 6, "{deep} mm, then {after} mm");
    // In small steps or at once, it gets less deep by what came into it.
    for step in [10, 10, 20] {
        site.since.filled += step * MM as u32;
        site.turn(&mut field);
    }
    let less = site.lower(&field);
    assert!((after - less - 40).abs() <= 15, "{less} of {after} mm");
    site.since.filled += 2 * deep as u32 * MM as u32;
    site.turn(&mut field);
    assert_eq!(field.tiles().count(), 0, "nothing is left to see");
}

/// Snow that melted is gone from a print too, and one in snow that is all gone is no more.
#[test]
fn prints_melt_with_the_snow() {
    let mut site = Under::new(0, 200);
    let (mut field, _) = site.print();
    site.deep(60);
    site.turn(&mut field);
    let depth = |field: &Field, at| height(field, at) / MM;
    assert!((depth(&field, [2, 2]) - 60).abs() <= 1);
    assert!(depth(&field, [32, 32]) < 60);
    site.deep(0);
    site.turn(&mut field);
    let left: Vec<_> = field.tiles().map(|(_, tile)| tile.amount()).collect();
    // What the foot had pushed to its side lay deeper, and lasts longer.
    let most = (SIDE * SIDE) as u64 * MM as u64 / 10;
    assert!(left.iter().all(|left| *left < most), "{left:?}");
}

/// A rut in mud that dries stays as it is, too firm for another; the rain makes it soft again.
#[test]
fn ruts_dry_and_get_soft_again() {
    let mut site = Under::new(1, 120);
    let (mut field, deep) = site.print();
    assert!(deep > 10, "{deep} mm");
    let wet = site.since.cover;
    (site.since.cover.firm, site.since.cover.wet) = (255, 0);
    site.turn(&mut field);
    let dry = site.lower(&field);
    let kept = height(&field, [32, 32]);
    field.press(&boot([0.8, 0.8]), &site);
    assert_eq!(height(&field, [32, 32]), kept, "it holds a foot now");
    assert!((dry - deep).abs() < deep / 2, "{deep} mm, then {dry} mm");
    site.since.cover = wet;
    site.turn(&mut field);
    field.press(&boot([0.8, 0.8]), &site);
    let again = height(&field, [32, 32]);
    assert!(kept - again > 5 * MM, "{kept}, then {again}");
}

/// A saved tile knows what lay round it.
#[test]
fn a_saved_tile_knows_its_weather() {
    let mut site = Under::new(0, 200);
    site.since.filled = 123_456;
    let (field, _) = site.print();
    for (_, tile) in field.tiles() {
        let mut bytes = Vec::new();
        tile.write(&mut bytes);
        assert_eq!(Tile::read(&mut &bytes[..]).as_ref(), Some(&**tile));
    }
}

/// Sand deeper than a block is high has no dents in a valley of blocks: its top bends no more from cell to
/// cell than half a cell's slope, however far the floor steps down under it.
#[test]
fn a_valley_of_blocks_is_filled_without_dents() {
    let of = Substance::SAND;
    for depth in [150 * MM, 250 * MM] {
        let cover = Cell {
            amount: of.amount_for(depth, 0),
            ..Cell::default()
        };
        let margin = of.margin(cover, 1);
        let wide = SIDE + 2 * margin;
        let block = |n: usize| (n / 4) as i32 - wide as i32 / 8;
        let ground: Vec<i32> = (0..wide * wide)
            .map(|at| {
                // A valley across the blocks that goes down along itself, in millimetres.
                let (x, y) = (block(at % wide) * 100, block(at / wide) * 100);
                let (off, along) = ((x * 9 + y * 4) / 10, (y * 9 - x * 4) / 10);
                let height = (off * 3 / 10).max(-off / 2) + along * 11 / 100;
                height.div_euclid(100) * 100 * MM
            })
            .collect();
        let mut cells = vec![Cell::default(); SIDE * SIDE];
        let lies = vec![depth; wide * wide];
        of.lie(cover, 1, &ground, &lies, margin, &mut cells);
        let top = |x: usize, y: usize| {
            ground[(y + margin) * wide + x + margin] + of.depth(cells[y * SIDE + x])
        };
        let mut sharpest = 0;
        for y in 1..SIDE - 1 {
            for x in 1..SIDE - 1 {
                for sides in [top(x - 1, y) + top(x + 1, y), top(x, y - 1) + top(x, y + 1)] {
                    sharpest = sharpest.max((2 * top(x, y) - sides).abs());
                }
            }
        }
        assert!(
            sharpest < CELL / 4,
            "{} mm of {}",
            sharpest / MM,
            depth / MM
        );
    }
}
