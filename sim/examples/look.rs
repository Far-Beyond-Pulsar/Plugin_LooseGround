//! Someone walks and something drives over snow, mud and dry sand: pictures from above, the
//! light low from the left (`look <folder>`, PPM), and what a thousand feet cost.

use std::time::Instant;

use loose_ground_sim::*;

/// Loose ground over gentle bumps.
struct Bumps {
    of: Substance,
    deep: i32,
    wet: u8,
}

impl Site for Bumps {
    fn lay(&self, tile: TileKey, ground: &mut [i32], cells: &mut [Cell]) -> bool {
        let tall = self.of.depth(Cell {
            amount: 6_400,
            ..Cell::default()
        });
        for (index, (ground, cell)) in ground.iter_mut().zip(cells).enumerate() {
            let on = [index % SIDE, index / SIDE];
            let [x, y] = [0, 1].map(|n| f64::from(tile.at[n]) * 1.6 + on[n] as f64 / 40.0);
            let bump = (x * 1.3).sin() * 12.0
                + (y * 1.9 + x).sin() * 9.0
                + (x * 5.0).sin() * (y * 6.0).cos() * 3.0;
            *ground = (bump * f64::from(MM)) as i32;
            cell.amount = (i64::from(self.deep * MM) * 6_400 / i64::from(tall)) as u16;
            cell.wet = self.wet;
        }
        true
    }
}

fn metres(m: f64) -> i64 {
    (m * 40.0 * PLACE as f64) as i64
}

fn turn(angle: f64) -> [i64; 2] {
    [angle.cos(), angle.sin()].map(|v| (v * TURN as f64) as i64)
}

fn main() {
    let folder = std::env::args().nth(1).expect("a folder");
    let kinds = [
        ("snow", Substance::SNOW, 250, 0, [235.0, 240.0, 250.0]),
        ("mud", Substance::MUD, 110, 190, [120.0, 92.0, 66.0]),
        ("sand", Substance::SAND, 200, 0, [222.0, 190.0, 140.0]),
    ];
    for (name, of, deep, wet, colour) in kinds {
        let site = Bumps { of, deep, wet };
        let mut field = Field::new(of);
        // Two people cross; each foot comes down once.
        for (from, angle) in [([0.3, 0.6], 0.12), ([5.6, 2.9], 3.5)] {
            for step in 0..9 {
                let along = f64::from(step) * 0.68;
                let side = if step % 2 == 0 { 0.09 } else { -0.09 };
                let (sin, cos) = f64::sin_cos(angle);
                let place = [
                    from[0] + cos * along - sin * side,
                    from[1] + sin * along + cos * side,
                ];
                field.press(
                    &Tread {
                        face: 0,
                        place: place.map(metres),
                        along: turn(angle + side),
                        sole: Sole::Round {
                            half: [metres(0.14), metres(0.05)],
                        },
                        load: 1_000,
                        push: turn(angle + std::f64::consts::PI).map(|v| v / 3),
                    },
                    &site,
                );
            }
        }
        // A car's two wheels of one side, one after the other.
        for _wheel in 0..2 {
            for step in 0..60 {
                let x = f64::from(step) * 0.1;
                for lane in [1.55, 1.55 + 1.3] {
                    let place = [x, lane + 0.12 * (x * 0.9).sin()];
                    let angle = (0.108 * (x * 0.9).cos()).atan();
                    field.press(
                        &Tread {
                            face: 0,
                            place: place.map(metres),
                            along: turn(angle),
                            sole: Sole::Square {
                                half: [metres(0.09), metres(0.11)],
                            },
                            load: 3_600,
                            push: [0, 0],
                        },
                        &site,
                    );
                }
                field.settle(&site);
            }
        }
        let steps = (0..5_000).find(|_| !field.settle(&site)).expect("rest");
        eprintln!(
            "{name}: {} tiles, at rest after {steps} steps more",
            field.tiles().count()
        );
        draw(&field, &site, colour, &format!("{folder}/{name}.ppm"));

        // A thousand feet in a step, 3 m apart.
        let mut crowd = Field::new(of);
        let feet: Vec<Tread> = (0..1_000)
            .map(|n| Tread {
                face: 0,
                place: [
                    metres(f64::from(n % 32) * 3.0),
                    metres(f64::from(n / 32) * 3.0),
                ],
                along: turn(f64::from(n)),
                sole: Sole::Round {
                    half: [metres(0.14), metres(0.05)],
                },
                load: 1_000,
                push: [0, 0],
            })
            .collect();
        for foot in &feet {
            crowd.press(foot, &site);
        }
        while crowd.settle(&site) {}
        let begun = Instant::now();
        for foot in &feet {
            crowd.press(
                &Tread {
                    place: foot.place.map(|p| p + metres(0.4)),
                    ..*foot
                },
                &site,
            );
        }
        let pressed = begun.elapsed();
        let mut settles = Vec::new();
        loop {
            let begun = Instant::now();
            let more = crowd.settle(&site);
            settles.push(begun.elapsed().as_secs_f64() * 1e3);
            if !more {
                break;
            }
        }
        eprintln!(
            "{name}: 1,000 feet pressed in {:.2} ms; {} steps to rest, the first {:.2} ms, all {:.1} ms",
            pressed.as_secs_f64() * 1e3,
            settles.len(),
            settles[0],
            settles.iter().sum::<f64>()
        );
    }
}

fn draw(field: &Field, site: &Bumps, colour: [f64; 3], path: &str) {
    let (wide, high) = (6 * 32, 4 * 32);
    let mut laid = {
        let mut tiles = std::collections::HashMap::new();
        move |key: TileKey| -> Vec<i32> {
            tiles
                .entry(key)
                .or_insert_with(|| {
                    if let Some(tile) = field.tile(key) {
                        (0..SIDE * SIDE)
                            .map(|n| tile.ground[n] + field.substance().depth(tile.cells[n]))
                            .collect()
                    } else {
                        let (mut ground, mut cells) =
                            (vec![0; SIDE * SIDE], vec![Cell::default(); SIDE * SIDE]);
                        site.lay(key, &mut ground, &mut cells);
                        (0..SIDE * SIDE)
                            .map(|n| ground[n] + field.substance().depth(cells[n]))
                            .collect::<Vec<_>>()
                    }
                })
                .clone()
        }
    };
    let mut tops = vec![0.0f64; (wide + 1) * (high + 1)];
    for ty in 0..=high / SIDE {
        for tx in 0..=wide / SIDE {
            let tile = laid(TileKey {
                face: 0,
                at: [tx as i32, ty as i32],
            });
            for (n, top) in tile.iter().enumerate() {
                let (x, y) = (tx * SIDE + n % SIDE, ty * SIDE + n / SIDE);
                if x <= wide && y <= high {
                    tops[y * (wide + 1) + x] = f64::from(*top) / f64::from(CELL);
                }
            }
        }
    }
    let zoom = 5;
    let top = |x: f64, y: f64| {
        let (x, y) = (
            x.clamp(0.0, wide as f64 - 0.01),
            y.clamp(0.0, high as f64 - 0.01),
        );
        let (i, j) = (x as usize, y as usize);
        let (u, v) = (x - i as f64, y - j as f64);
        let at = |i: usize, j: usize| tops[j * (wide + 1) + i];
        (at(i, j) * (1.0 - u) + at(i + 1, j) * u) * (1.0 - v)
            + (at(i, j + 1) * (1.0 - u) + at(i + 1, j + 1) * u) * v
    };
    let mut out = format!("P6 {} {} 255\n", wide * zoom, high * zoom).into_bytes();
    let light = [-0.75, -0.35, 0.56];
    for py in 0..high * zoom {
        for px in 0..wide * zoom {
            let (x, y) = (px as f64 / zoom as f64, py as f64 / zoom as f64);
            let slope = [
                top(x + 0.5, y) - top(x - 0.5, y),
                top(x, y + 0.5) - top(x, y - 0.5),
            ];
            let long = (slope[0] * slope[0] + slope[1] * slope[1] + 1.0f64).sqrt();
            let lit = ((-slope[0] * light[0] - slope[1] * light[1] + light[2]) / long).max(0.0);
            // What stands between it and the light.
            let mut free: f64 = 1.0;
            for step in 1..24 {
                let far = step as f64 * 0.5;
                let over = top(x + light[0] * far, y + light[1] * far) - top(x, y) - light[2] * far;
                free = free.min(1.0 - over * 4.0);
            }
            let shade = 0.28 + 1.15 * lit * free.max(0.0);
            out.extend(colour.map(|c: f64| (c * shade).min(255.0) as u8));
        }
    }
    // A picture for who runs this, outside any project.
    #[expect(clippy::disallowed_methods)]
    std::fs::write(path, out).unwrap();
}
