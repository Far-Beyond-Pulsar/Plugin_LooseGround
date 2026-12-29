//! Tiles as bytes, for a saved game.
//!
//! Each of a tile's four numbers is written for all cells before the next: how much it is off from
//! what its neighbours lead to, in as few bytes as that takes, and of zeros only how many. Level
//! ground and what lies evenly take next to nothing.

use crate::cell::{Cell, SIDE, Since, Tile};

impl Tile {
    pub fn write(&self, out: &mut Vec<u8>) {
        write(self.ground.iter().copied(), out);
        write(self.cells.iter().map(|cell| cell.amount.into()), out);
        write(self.cells.iter().map(|cell| cell.firm.into()), out);
        write(self.cells.iter().map(|cell| cell.wet.into()), out);
        let Since { cover, filled } = self.since;
        let Cell { amount, firm, wet } = cover;
        for number in [amount.into(), firm.into(), wet.into(), filled] {
            write_number(number, out);
        }
    }

    /// Takes one from the front of `from`. `None` when there is none.
    pub fn read(from: &mut &[u8]) -> Option<Self> {
        let ground = read(from)?;
        let [amount, firm, wet] = [read(from)?, read(from)?, read(from)?];
        let cell = |index: usize| {
            Some(Cell {
                amount: amount[index].try_into().ok()?,
                firm: firm[index].try_into().ok()?,
                wet: wet[index].try_into().ok()?,
            })
        };
        let cells = (0..SIDE * SIDE).map(cell).collect::<Option<_>>()?;
        let mut number = || read_number(from);
        let cover = Cell {
            amount: number()?.try_into().ok()?,
            firm: number()?.try_into().ok()?,
            wet: number()?.try_into().ok()?,
        };
        let filled = number()?;
        Some(Self {
            cells,
            ground: ground.into(),
            since: Since { cover, filled },
        })
    }
}

/// What the numbers before the one at `index` lead to: a plane through three of them.
fn led_to(before: &[i32], index: usize) -> i32 {
    let on = [index % SIDE, index / SIDE];
    match on {
        [0, 0] => 0,
        [_, 0] => before[index - 1],
        [0, _] => before[index - SIDE],
        _ => {
            let [left, up] = [before[index - 1], before[index - SIDE]];
            left.wrapping_add(up).wrapping_sub(before[index - SIDE - 1])
        }
    }
}

fn write(numbers: impl Iterator<Item = i32>, out: &mut Vec<u8>) {
    let numbers: Vec<i32> = numbers.collect();
    let mut zeros = 0;
    for (index, number) in numbers.iter().enumerate() {
        let off = number.wrapping_sub(led_to(&numbers, index));
        if off == 0 {
            zeros += 1;
            continue;
        }
        write_zeros(&mut zeros, out);
        // Small ones either way are small.
        write_number(((off << 1) ^ (off >> 31)) as u32, out);
    }
    write_zeros(&mut zeros, out);
}

fn write_zeros(zeros: &mut u32, out: &mut Vec<u8>) {
    if *zeros > 0 {
        out.push(0);
        write_number(*zeros, out);
        *zeros = 0;
    }
}

/// Seven bits a byte, the lowest first.
fn write_number(mut number: u32, out: &mut Vec<u8>) {
    while number >= 0x80 {
        out.push(number as u8 | 0x80);
        number >>= 7;
    }
    out.push(number as u8);
}

fn read(from: &mut &[u8]) -> Option<Vec<i32>> {
    let mut numbers = Vec::with_capacity(SIDE * SIDE);
    while numbers.len() < SIDE * SIDE {
        let (off, times) = match read_number(from)? {
            0 => (0, read_number(from)? as usize),
            off => ((off >> 1) as i32 ^ -((off & 1) as i32), 1),
        };
        if times == 0 || times > SIDE * SIDE - numbers.len() {
            return None;
        }
        for _ in 0..times {
            numbers.push(led_to(&numbers, numbers.len()).wrapping_add(off));
        }
    }
    Some(numbers)
}

fn read_number(from: &mut &[u8]) -> Option<u32> {
    let mut number = 0;
    for shift in (0..32).step_by(7) {
        let (byte, rest) = from.split_first()?;
        *from = rest;
        number |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}
