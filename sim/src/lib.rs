//! Loose ground: what lies on the solid ground and gives way. Snow, mud and sand are one
//! thing here with other numbers ([`Substance`]).
//!
//! It is kept in cells of 2.5 cm, in tiles of 64 x 64 ([`Tile`]), and only where something
//! disturbed it: elsewhere it is what the [`Site`] says lies there. A foot or a wheel presses
//! it ([`Field::press`]), and what then stands too steep slides until it rests
//! ([`Field::settle`]). What falls, melts or blows is given to it when somebody looks
//! ([`Field::weather`]).
//!
//! Whole numbers only. What leaves a cell enters another, to the last unit, and nothing
//! depends on the order in which tiles are worked on: every machine gets the same ground from
//! the same steps. No dependency and no engine type.

mod cell;
mod field;
mod lay;
mod pack;
mod press;
mod slide;
mod substance;
mod weather;

pub use cell::{CELL, Cell, MM, SIDE, Since, Tile, TileKey};
pub use field::{Field, Site};
pub use press::{PLACE, Sole, Sunk, TURN, Tread};
pub use substance::Substance;
