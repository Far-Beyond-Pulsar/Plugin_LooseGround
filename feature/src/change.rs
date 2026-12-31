//! The cover in a frame that lights surfaces as it draws them: the change the
//! surfaces' own shaders make ([`cover_change`]) and the pass before them that
//! lays the layers out for it ([`CoverChangePass`]).
//!
//! A drawer has no room for five buffers of each layer, so all of them are in
//! two: the patches, which are in one pool already, and everything else, one
//! after another in the order of `loose_ground_change.wgsl`. A table or a land
//! is copied when it changed; the layers and the wind, 720 bytes with one
//! layer, every frame.

use std::sync::LazyLock;

use helio_core::graph::ports::{Access, Buffer, Io, Port, PortDecl, Ports, Value};
use helio_core::graph::PassIo;
use helio_core::shader::ShaderSnippet;
use helio_core::{
    PassContext, PortReads, PrepareContext, RenderPass, Result as HelioResult, SceneContent,
};
use helio_frame_api::surface_change::{
    ChangeBuffer, ChangeBuffers, SurfaceChange, SURFACE_CHANGES,
};
use helio_frame_api::{gbuffer, wind};
use helio_loose_ground_api::LOOSE_LAYERS;

use crate::frame::{Frame, GpuLayer, SharedFrame};
use crate::pass::{no_layers, LooseLayers, COVERED, FLIES, LOOK, NOISE, PLACE, TABLE, WEATHER};

/// The node that lays the layers out.
pub(crate) const NODE: &str = "loose_ground_covers";

/// The cover as the surfaces' shaders make it.
pub(crate) fn cover_change() -> SurfaceChange {
    static WGSL: LazyLock<[ShaderSnippet; 1]> = LazyLock::new(|| {
        let text = helio_frame_api::static_name(&change_text());
        [ShaderSnippet::new("//!use loose_ground_change", text)]
    });
    SurfaceChange {
        id: "loose_ground_cover",
        // Before the decals, as in the G-buffer.
        order: 90,
        node: "helio.pass.loose_ground_covers",
        gbuffer_node: "helio.pass.loose_ground_cover",
        wgsl: &*WGSL,
        buffers: &[
            ChangeBuffer {
                name: "loose_covers",
                ty: "array<vec4<u32>>",
            },
            ChangeBuffer {
                name: "loose_samples",
                ty: "array<vec2<u32>>",
            },
        ],
    }
}

/// Whether a surface says that it moves by itself (`SURFACE_FLAG_MOVES` of
/// `//!use frame_surface`). Without that the cover would lie on whoever walks
/// through the snow, so it stays the G-buffer's.
pub(crate) fn surfaces_say_what_moves() -> bool {
    let contract = gbuffer::SURFACE_SNIPPET.source;
    contract.contains("const SURFACE_FLAG_MOVES")
}

/// The change's program. The drawers it is put into may have the same snippets
/// of their own (the wind, or all of these in the near surface), so everything
/// it declares gets a name of its own.
fn change_text() -> String {
    let parts = [
        wind::SNIPPET,
        NOISE,
        PLACE,
        LOOK,
        TABLE,
        WEATHER,
        FLIES,
        COVERED,
    ];
    let mut text = String::new();
    for part in parts {
        text.push_str(part.source);
        text.push('\n');
    }
    text.push_str(include_str!("../shaders/loose_ground_change.wgsl"));
    with_own_names(&text, "cover_")
}

/// The length of the word that `text` begins with.
fn word(text: &str) -> usize {
    text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(text.len())
}

/// `text` with `prefix` before the name of everything declared at the start of
/// a line, wherever it is used, but for the change's own function.
fn with_own_names(text: &str, prefix: &str) -> String {
    let declared: std::collections::HashSet<&str> = text
        .lines()
        .filter_map(|line| {
            let kinds = ["fn ", "struct ", "const ", "var<private> "];
            let name = kinds.iter().find_map(|kind| line.strip_prefix(*kind))?;
            Some(&name[..word(name)])
        })
        .filter(|name| !name.starts_with("surface_change_"))
        .collect();
    let mut out = String::with_capacity(text.len() * 5 / 4);
    for line in text.lines() {
        let (mut code, comment) = line.split_at(line.find("//").unwrap_or(line.len()));
        while let Some(first) = code.chars().next() {
            let long = word(code).max(first.len_utf8());
            let (token, rest) = code.split_at(long);
            // After a dot is a member's name.
            if declared.contains(token) && !out.ends_with('.') {
                out.push_str(prefix);
            }
            out.push_str(token);
            code = rest;
        }
        out.push_str(comment);
        out.push('\n');
    }
    out
}

/// Bytes of a row of `loose_covers`.
const ROW: u64 = 16;
/// Where the wind is, and where the first layer is.
const WIND_ROW: u64 = 1;
const FIRST_ROW: u64 = WIND_ROW + wind::FRAME_BYTES / ROW;
const LAYER_ROWS: u64 = size_of::<GpuLayer>() as u64 / ROW;

/// Where a layer is in `loose_covers`, in rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    layer: u64,
    first: u64,
    table: u64,
    lands: u64,
    next: u64,
}

impl Place {
    /// The layers, each with the rows of its table and its land, one after
    /// another.
    fn all(layers: impl Iterator<Item = (u64, [u64; 2])>) -> Vec<Self> {
        let mut first = FIRST_ROW;
        layers
            .map(|(layer, [table_rows, lands_rows])| {
                let table = first + LAYER_ROWS + 1;
                let lands = table + table_rows;
                let next = lands + lands_rows;
                let place = Self {
                    layer,
                    first,
                    table,
                    lands,
                    next,
                };
                first = next;
                place
            })
            .collect()
    }

    fn of(frame: &Frame) -> Vec<Self> {
        Self::all(frame.layers.iter().map(|(id, shown)| {
            let lands = if shown.has_land() {
                shown.lands.size() / ROW
            } else {
                0
            };
            (*id, [shown.table.size() / ROW, lands])
        }))
    }
}

/// The scene's layers, the wind, and this frame's changes.
#[derive(Clone, Copy)]
pub(crate) struct CoverChangePorts {
    layers: LooseLayers,
    wind: Port<Buffer>,
    changes: Port<Value<ChangeBuffers>>,
}

impl Ports for CoverChangePorts {
    fn declare(io: &mut Io) -> Self {
        Self {
            layers: io.payload(LOOSE_LAYERS),
            wind: io.optional(wind::FRAME.name, wind::FRAME),
            changes: io.contribute("surface_changes", SURFACE_CHANGES, Access::Cpu),
        }
    }
}

/// Fills the buffers of [`cover_change`] (module docs).
pub struct CoverChangePass {
    decls: Vec<PortDecl>,
    io: CoverChangePorts,
    frame: SharedFrame,
    /// `loose_covers` and `loose_samples`, while there is a layer to see.
    buffers: Option<[wgpu::Buffer; 2]>,
    places: Vec<Place>,
    /// The version of each place's table and land that is in the buffer.
    versions: Vec<u64>,
}

impl CoverChangePass {
    pub(crate) fn new(frame: SharedFrame) -> Self {
        let (decls, io) = CoverChangePorts::declared(Vec::new());
        Self {
            decls,
            io,
            frame,
            buffers: None,
            places: Vec::new(),
            versions: Vec::new(),
        }
    }

    fn forget(&mut self) {
        self.buffers = None;
        self.places.clear();
        self.versions.clear();
    }
}

impl RenderPass for CoverChangePass {
    fn name(&self) -> &'static str {
        "LooseGroundCovers"
    }

    fn ports(&self) -> &[PortDecl] {
        &self.decls
    }

    /// Without layers there is no loose ground.
    fn is_member(&mut self, scene: &mut SceneContent<'_>) -> bool {
        !no_layers(scene)
    }

    fn on_leave(&mut self, _device: &wgpu::Device) {
        self.forget();
    }

    fn prepare(&mut self, ctx: &PrepareContext) -> HelioResult<()> {
        let shared = self.frame.clone();
        let frame = shared.of(ctx, ctx.try_value(self.io.layers));
        let Some(samples) = frame.layers.values().next().map(|it| it.samples.clone()) else {
            self.forget();
            return Ok(());
        };
        let places = Place::of(&frame);
        let bytes = places.last().map_or(FIRST_ROW, |last| last.next) * ROW;
        let kept = self.buffers.take().map(|[covers, _]| covers);
        let kept = kept.filter(|covers| covers.size() >= bytes);
        if kept.is_none() || places != self.places {
            self.versions = vec![0; places.len()];
        }
        let covers = kept.unwrap_or_else(|| {
            ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("loose ground covers"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let count = [places.len() as u32, 0, 0, 0];
        ctx.write_buffer(&covers, 0, bytemuck::cast_slice(&count));
        for place in &places {
            let row = [place.table, place.lands, place.next, 0].map(|row| row as u32);
            let at = (place.first + LAYER_ROWS) * ROW;
            ctx.write_buffer(&covers, at, bytemuck::cast_slice(&row));
        }
        self.places = places;
        self.buffers = Some([covers, samples]);
        Ok(())
    }

    fn publish(&self, ports: &mut PassIo<'_>) {
        let mut changes = if ports.read().written(self.io.changes) {
            (*ports.read().value(self.io.changes)).clone()
        } else {
            ChangeBuffers::default()
        };
        if let Some(buffers) = &self.buffers {
            changes = changes.with(cover_change().id, buffers.to_vec());
        }
        ports.publish(self.io.changes, changes);
    }

    fn execute(&mut self, ctx: &mut PassContext) -> HelioResult<()> {
        let Some([covers, _]) = &self.buffers else {
            return Ok(());
        };
        let wind = ctx.buffer(self.io.wind);
        let frame = self.frame.lock();
        let mut cmds = ctx.graphics_cmds();
        let mut copy = |from: &wgpu::Buffer, row: u64, bytes: u64| {
            cmds.copy_buffer_to_buffer(from, 0, covers, row * ROW, bytes);
        };
        copy(&wind, WIND_ROW, wind::FRAME_BYTES);
        for (place, version) in self.places.iter().zip(&mut self.versions) {
            let Some(shown) = frame.layers.get(&place.layer) else {
                continue;
            };
            copy(&shown.uniform, place.first, LAYER_ROWS * ROW);
            if *version != shown.version {
                copy(&shown.table, place.table, (place.lands - place.table) * ROW);
                if place.next > place.lands {
                    copy(&shown.lands, place.lands, (place.next - place.lands) * ROW);
                }
                *version = shown.version;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_changed_where_it_is_declared_and_used() {
        let text = "const A: u32 = 1u; // A\nstruct B {\n    a: f32,\n}\nfn f(b: B) -> f32 { return b.f + f32(A); }\nfn surface_change_x() { f(); }\n";
        assert_eq!(
            with_own_names(text, "my_"),
            "const my_A: u32 = 1u; // A\nstruct my_B {\n    a: f32,\n}\nfn my_f(b: my_B) -> f32 { return b.f + f32(my_A); }\nfn surface_change_x() { my_f(); }\n"
        );
    }

    #[test]
    fn the_rows_are_the_shaders() {
        let source = include_str!("../shaders/loose_ground_change.wgsl");
        assert_eq!(size_of::<GpuLayer>() as u64 % ROW, 0);
        assert!(source.contains(&format!("LOOSE_LAYER_ROWS: u32 = {LAYER_ROWS}u;")));
        assert!(source.contains(&format!("var row = {FIRST_ROW}u;")));
        let places = Place::all([(4, [512, 0]), (9, [1024, 100])].into_iter());
        assert_eq!(places[0].first, FIRST_ROW);
        assert_eq!(places[0].table, FIRST_ROW + LAYER_ROWS + 1);
        assert_eq!(places[0].next, places[0].lands);
        assert_eq!(places[1].first, places[0].next);
        assert_eq!(places[1].next - places[1].table, 1124);
    }
}
