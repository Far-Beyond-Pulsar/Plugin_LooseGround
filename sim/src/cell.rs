//! Cells, and tiles of them.

/// Heights and depths are in 1/64 mm.
pub const MM: i32 = 64;
/// A cell's side: 2.5 cm, a quarter of the smallest terrain block, so that no
/// cell lies over two blocks.
pub const CELL: i32 = 1_600;
/// Cells along a tile: 1.6 m.
pub const SIDE: usize = 64;
/// Cells in a square metre.
pub(crate) const IN_SQUARE_METRE: u64 = 1_600;

/// What lies on 2.5 x 2.5 cm of ground: 4 bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Cell {
    /// How much: 1/64 mm deep, pressed as firm as it gets. It only ever moves.
    pub amount: u16,
    pub firm: u8,
    pub wet: u8,
}

impl Cell {
    /// It with `amount` more, that was `firm` and `wet`: the two mixed.
    pub(crate) fn mixed(self, amount: u16, firm: u8, wet: u8) -> Self {
        let all = u32::from(self.amount) + u32::from(amount);
        debug_assert!(all <= u32::from(u16::MAX), "a cell holds what fits in it");
        if all == 0 {
            return self;
        }
        let mix = |own: u8, new: u8| {
            let sum = u32::from(own) * u32::from(self.amount) + u32::from(new) * u32::from(amount);
            ((sum + all / 2) / all) as u8
        };
        Self {
            amount: all as u16,
            firm: mix(self.firm, firm),
            wet: mix(self.wet, wet),
        }
    }
}

/// Where a tile is: on which face (0 on flat ground, 0 to 5 on a planet), and how many tiles
/// along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub face: u8,
    pub at: [i32; 2],
}

/// What the weather had done to a tile when it was last looked after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Since {
    /// What lay on level ground there where nobody trod.
    pub cover: Cell,
    /// How much had fallen or blown into marks by then, 1/64 mm. It only grows, until its count
    /// begins again.
    pub filled: u32,
}

/// 1.6 x 1.6 m of loose ground that something disturbed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    /// Row by row, along the first axis first.
    pub cells: Box<[Cell]>,
    /// How high the solid ground under each is.
    pub ground: Box<[i32]>,
    pub since: Since,
}

impl Tile {
    pub(crate) fn new() -> Self {
        Self {
            cells: vec![Cell::default(); SIDE * SIDE].into(),
            ground: vec![0; SIDE * SIDE].into(),
            since: Since::default(),
        }
    }

    /// How high the ground in its middle is.
    pub(crate) fn middle(&self) -> i32 {
        self.ground[(SIDE + 1) * SIDE / 2]
    }

    /// All that lies on it.
    pub fn amount(&self) -> u64 {
        self.cells.iter().map(|cell| u64::from(cell.amount)).sum()
    }
}
