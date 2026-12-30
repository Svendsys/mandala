// SPDX-License-Identifier: MPL-2.0

//! Positioned glyph runs: the renderer's path for a `GlyphRun`
//! element, which draws every glyph of **one** shaped run at its own
//! canvas position (design §13.2).
//!
//! glyphon draws whole buffers, each at one position, from the layout
//! cosmic-text computed for it; it offers no way to put a buffer's
//! glyphs anywhere else. This path does: it reads the glyphs of the
//! run's one shaped buffer, puts each where the run's placement says
//! ([`emit`]), rasterizes each distinct glyph once into an atlas of its
//! own ([`atlas`]), and draws every glyph of every run in the frame as
//! one instanced quad each, in **one draw call** ([`GlyphRunPass`]).
//! Nothing is shaped here and nothing is rotated: the shaping happened
//! once, in `baumhard::flow`, and the placement only moved upright
//! glyphs.
//!
//! What it shares with glyphon's path: the `FontSystem` (under the
//! guard the frame already holds for glyphon's prepare), cosmic-text's
//! `SwashCache` (the rasterizer's scratch state), the render pass, the
//! surface format, the way a color is written to it
//! ([`TargetEncoding`]) and the camera. What it does not share is the atlas,
//! because glyphon's is not reachable from outside it ([`atlas`]
//! explains). Instance data is plain floats, so the pipeline needs no
//! integer vertex attribute — wgpu's WebGL2 backend does not support
//! one on every browser — and no storage buffer (none on WebGL2).
//!
//! A frame hands it runs from two places, in this order, into one
//! instance list ([`GlyphRunPass::begin`]): the runs of the projection's
//! glyph layers, which the layer renderer keeps per glyph element and
//! hands over in their draw order (`renderer::layers`), seen through the
//! camera; and the runs of an open overlay — the color wheel's — laid
//! out in window pixels.

pub(crate) mod atlas;
pub(crate) mod emit;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use baumhard::gfx_structs::camera::Camera2D;
use baumhard::gfx_structs::run::GlyphRunData;
use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use glyphon::{FontSystem, LayoutGlyph, SwashCache};

use self::atlas::{AtlasCounts, GlyphAtlas, Page};
use self::emit::{emit_run, GlyphSprite};
use super::target_encoding::TargetEncoding;

/// The glyph pipeline's shader. One instance per glyph, drawn as a
/// four-vertex triangle strip; the instance carries the bitmap's
/// surface rectangle, its texel origin on its page, its color and
/// which page it is on.
///
/// Instance attributes are all `f32` — `page` included, rounded back
/// to an integer in the vertex stage — because wgpu's WebGL2 backend
/// does not support integer vertex attributes on every browser.
/// `vertex_index` is a builtin, not an attribute.
///
/// A mask glyph is its color with the mask as coverage. A color glyph
/// keeps its own colors and takes only the instance's alpha, which is
/// how a run's opacity reaches an emoji.
const GLYPH_SHADER_WGSL: &str = r#"
const PAGE_COLOR: u32 = 0u;

struct Params {
    surface: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var color_page: texture_2d<f32>;
@group(0) @binding(1) var mask_page: texture_2d<f32>;
@group(0) @binding(2) var page_sampler: sampler;
@group(1) @binding(0) var<uniform> params: Params;

struct GlyphIn {
    @builtin(vertex_index) corner: u32,
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) page: f32,
};

struct GlyphOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) page: u32,
};

@vertex
fn vs_main(in: GlyphIn) -> GlyphOut {
    let corner = vec2<f32>(f32(in.corner & 1u), f32((in.corner >> 1u) & 1u));
    let page = u32(round(in.page));
    var side: vec2<u32>;
    if (page == PAGE_COLOR) {
        side = textureDimensions(color_page);
    } else {
        side = textureDimensions(mask_page);
    }
    let pixel = in.pos + in.size * corner;
    var out: GlyphOut;
    out.position = vec4<f32>(
        pixel.x / params.surface.x * 2.0 - 1.0,
        1.0 - pixel.y / params.surface.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = (in.uv + in.size * corner) / vec2<f32>(side);
    out.color = in.color;
    out.page = page;
    return out;
}

@fragment
fn fs_main(in: GlyphOut) -> @location(0) vec4<f32> {
    if (in.page == PAGE_COLOR) {
        let texel = textureSampleLevel(color_page, page_sampler, in.uv, 0.0);
        return vec4<f32>(texel.rgb, texel.a * in.color.a);
    }
    let coverage = textureSampleLevel(mask_page, page_sampler, in.uv, 0.0).r;
    return vec4<f32>(in.color.rgb, in.color.a * coverage);
}
"#;

/// One glyph as the pipeline reads it. Every field is `f32`
/// ([`GLYPH_SHADER_WGSL`] says why); `page` is `0.0` for the color
/// page and `1.0` for the mask page.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GlyphInstance {
    /// The bitmap's top-left, in surface pixels.
    pub(crate) pos: [f32; 2],
    /// The bitmap's size, in surface pixels and texels alike.
    pub(crate) size: [f32; 2],
    /// The bitmap's top-left texel on its page.
    pub(crate) uv: [f32; 2],
    /// Linear RGB and alpha: the glyph's sRGB color decoded, the run's
    /// opacity folded into the alpha.
    pub(crate) color: [f32; 4],
    /// The page: `0.0` color, `1.0` mask.
    pub(crate) page: f32,
}

/// The instance attributes, slot for slot with `GlyphIn`'s locations.
const GLYPH_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x2,
    1 => Float32x2,
    2 => Float32x2,
    3 => Float32x4,
    4 => Float32,
];

/// The instance buffer's starting capacity, in instances. It doubles
/// on overflow and never shrinks.
const INITIAL_INSTANCE_CAPACITY: usize = 1024;

/// The uniform the vertex stage maps surface pixels to clip space
/// through: the surface size, padded to the 16 bytes a uniform binding
/// is sized in.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
struct Params {
    surface: [f32; 2],
    _pad: [f32; 2],
}

/// What the last prepared frame held, and running totals: the
/// structural facts the GPU-backed tests assert (TEST_CONVENTIONS §T8;
/// never pixels, never timings).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GlyphRunCounts {
    /// Frames prepared since the pass was made.
    pub(crate) prepares: u64,
    /// Runs the last frame was handed.
    pub(crate) runs: usize,
    /// Of those, runs inside their zoom window, on screen and not
    /// transparent.
    pub(crate) runs_drawn: usize,
    /// Of those not drawn, runs left out because the camera's zoom is
    /// outside their zoom window.
    pub(crate) runs_outside_zoom: usize,
    /// Glyph instances the last frame draws.
    pub(crate) instances: usize,
    /// Glyphs the last frame skipped: off screen, hostile values, or
    /// nothing to draw.
    pub(crate) skipped: usize,
    /// Draw calls the last frame issues for runs: `1` when there is
    /// any glyph, `0` otherwise — never one per run or per glyph.
    pub(crate) draws: u32,
    /// The atlas's running totals.
    pub(crate) atlas: AtlasCounts,
    /// The keys the atlas holds after the last frame.
    pub(crate) atlas_entries: usize,
}

/// The positioned-glyph pass: its atlas, its pipeline, and the
/// instance buffer one frame's runs are flattened into.
pub(crate) struct GlyphRunPass {
    atlas: GlyphAtlas,
    /// The encoding of the target this pass draws into: whether a mask
    /// glyph's color is decoded to linear light ([`instance`]).
    encoding: TargetEncoding,
    pipeline: wgpu::RenderPipeline,
    params: Params,
    params_buffer: wgpu::Buffer,
    params_bind_group: wgpu::BindGroup,
    instances: Vec<GlyphInstance>,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    /// How many instances the instance buffer holds for the last
    /// finished frame: what [`Self::render`] draws. Zeroed when a frame
    /// begins, so a frame begun and never finished draws nothing rather
    /// than the last frame's buffer under this one's count.
    uploaded: usize,
    counts: GlyphRunCounts,
}

impl GlyphRunPass {
    /// The pass for frames of `format` on `device`, whose colors are
    /// written for `encoding` — `TargetEncoding::of(format)`, derived
    /// once by `Renderer::new` for this pass and glyphon's atlas alike:
    /// an empty atlas, the pipeline, and the buffers at their starting
    /// sizes.
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, encoding: TargetEncoding) -> Self {
        let atlas = GlyphAtlas::new(device, encoding);
        let params_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glyph_runs params layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Params>() as u64),
                },
                count: None,
            }],
        });
        let params = Params {
            surface: [1.0, 1.0],
            _pad: [0.0, 0.0],
        };
        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glyph_runs params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glyph_runs params bind group"),
            layout: &params_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: params_buffer.as_entire_binding(),
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glyph_runs shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(GLYPH_SHADER_WGSL)),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glyph_runs pipeline layout"),
            bind_group_layouts: &[Some(atlas.layout()), Some(&params_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glyph_runs pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<GlyphInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &GLYPH_INSTANCE_ATTRIBUTES,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let instance_buffer = Self::instance_buffer(device, INITIAL_INSTANCE_CAPACITY);
        GlyphRunPass {
            atlas,
            encoding,
            pipeline,
            params,
            params_buffer,
            params_bind_group,
            instances: Vec::with_capacity(INITIAL_INSTANCE_CAPACITY),
            instance_buffer,
            instance_capacity: INITIAL_INSTANCE_CAPACITY,
            uploaded: 0,
            counts: GlyphRunCounts::default(),
        }
    }

    fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glyph_runs instances"),
            size: (capacity * std::mem::size_of::<GlyphInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Let go of what the atlas holds of a face `held` does not hold
    /// ([`GlyphAtlas::forget_faces`]).
    pub(crate) fn forget_faces(&mut self, held: impl Fn(glyphon::fontdb::ID) -> bool) {
        self.atlas.forget_faces(held);
    }

    /// The faces the atlas holds glyphs of, for the test of
    /// [`Self::forget_faces`].
    #[cfg(test)]
    pub(crate) fn atlas_faces(&self) -> Vec<glyphon::fontdb::ID> {
        self.atlas.faces()
    }

    /// Stop the atlas growing past its pages' present size
    /// ([`GlyphAtlas::freeze_growth`]).
    #[cfg(test)]
    pub(crate) fn freeze_atlas_growth(&mut self) {
        self.atlas.freeze_growth();
    }

    /// The encoding the pass writes colors for, and the format its
    /// color page was created in. For the GPU-backed test that holds
    /// both to the renderer's target.
    #[cfg(test)]
    pub(crate) fn encoding(&self) -> (TargetEncoding, wgpu::TextureFormat) {
        (self.encoding, self.atlas.color_page_format())
    }

    /// What the last prepared frame held, and the running totals.
    #[cfg(test)]
    pub(crate) fn counts(&self) -> GlyphRunCounts {
        self.counts
    }

    /// Begin the CPU half of a frame drawn through `camera`: the atlas
    /// starts a frame and the instance list is emptied. Every run the
    /// frame draws is then handed to [`GlyphRunFrame::draw`], in draw
    /// order — the glyph layers' (`renderer::layers`), then the open
    /// overlay's ([`GlyphRunFrame::draw_on_window`]) — and [`GlyphRunFrame::finish`] uploads the
    /// list.
    ///
    /// `font_system` is the guard the frame already holds for glyphon's
    /// prepare; nothing here takes the font lock or shapes text.
    ///
    /// Cost: O(1) here; see [`GlyphRunFrame::draw`] and
    /// [`GlyphRunFrame::finish`].
    pub(crate) fn begin<'f, 'r>(
        &'f mut self,
        device: &'f wgpu::Device,
        queue: &'f wgpu::Queue,
        font_system: &'f mut FontSystem,
        swash: &'f mut SwashCache,
        camera: &'f Camera2D,
    ) -> GlyphRunFrame<'f, 'r> {
        self.atlas.begin_frame();
        self.instances.clear();
        self.uploaded = 0;
        let counts = GlyphRunCounts {
            prepares: self.counts.prepares + 1,
            ..GlyphRunCounts::default()
        };
        GlyphRunFrame {
            pass: self,
            device,
            queue,
            font_system,
            swash,
            camera,
            layout: Vec::new(),
            counts,
        }
    }

    /// The GPU half: draw what the last finished frame
    /// ([`GlyphRunFrame::finish`]) uploaded, as one instanced draw, into
    /// `pass`. Nothing when it held no glyph, or when no frame was
    /// finished since the last one began.
    pub(crate) fn render(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.uploaded == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, self.atlas.bind_group(), &[]);
        pass.set_bind_group(1, &self.params_bind_group, &[]);
        let bytes = (self.uploaded * std::mem::size_of::<GlyphInstance>()) as u64;
        pass.set_vertex_buffer(0, self.instance_buffer.slice(..bytes));
        pass.draw(0..4, 0..self.uploaded as u32);
    }
}

/// One frame of the positioned-glyph pass while its runs are handed in
/// ([`GlyphRunPass::begin`]): the pass, the device, the font guard and
/// the camera the frame is drawn through, and the frame's counts so far.
///
/// `'r` is how long the runs handed to [`Self::draw`] are borrowed for:
/// a path run's laid-out glyphs are collected into scratch that lives as
/// long as the frame, so it grows once per frame rather than once per
/// run.
pub(crate) struct GlyphRunFrame<'f, 'r> {
    pass: &'f mut GlyphRunPass,
    device: &'f wgpu::Device,
    queue: &'f wgpu::Queue,
    font_system: &'f mut FontSystem,
    swash: &'f mut SwashCache,
    camera: &'f Camera2D,
    layout: Vec<&'r LayoutGlyph>,
    counts: GlyphRunCounts,
}

impl<'r> GlyphRunFrame<'_, 'r> {
    /// Draw `run`, with `offset` — the registered offset of the tree it
    /// is in — added to its origin: every glyph the camera shows becomes
    /// an instance after the ones already drawn, rasterized first if the
    /// atlas has not seen it. A run outside its zoom window, off screen
    /// or transparent draws nothing ([`emit_run`]).
    ///
    /// Cost: O(glyphs of the run) — one placement read, one
    /// [`glyphon::CacheKey`] and one atlas lookup per glyph — plus one
    /// rasterization and texture write per glyph the atlas has not seen.
    /// A run outside its zoom window or off screen costs one bounds test.
    pub(crate) fn draw(&mut self, run: &'r GlyphRunData, offset: Vec2) {
        self.emit(run, offset, self.camera, &|_, _| 1.0);
    }

    /// [`Self::draw`] with each glyph's alpha multiplied by `fade` of the
    /// window rectangle its bitmap covers (corner, corner): how a hushed
    /// map is drawn ([`Hush`](super::hush::Hush)). A glyph of factor zero
    /// is not drawn. The run is only read.
    pub(crate) fn draw_faded(&mut self, run: &'r GlyphRunData, fade: impl Fn(Vec2, Vec2) -> f32) {
        let ratio = self.camera.pixel_ratio;
        self.emit(run, Vec2::ZERO, self.camera, &|min, max| {
            fade(min / ratio, max / ratio)
        });
    }

    /// [`Self::draw`] for a run laid out in window pixels, as an overlay's
    /// is: the camera's position and zoom do not reach it, its pixel ratio
    /// does.
    pub(crate) fn draw_on_window(&mut self, run: &'r GlyphRunData, offset: Vec2) {
        let mut window = self.camera.clone();
        let (width, height) = window.viewport_size;
        window.position = Vec2::new(width as f32, height as f32) / (2.0 * window.pixel_ratio);
        window.zoom = 1.0;
        self.emit(run, offset, &window, &|_, _| 1.0);
    }

    /// The body of the three: every glyph of `run` that `camera` shows,
    /// as an instance, its alpha times `fade` of the target's pixels its
    /// bitmap covers.
    fn emit(
        &mut self,
        run: &'r GlyphRunData,
        offset: Vec2,
        camera: &Camera2D,
        fade: &impl Fn(Vec2, Vec2) -> f32,
    ) {
        let pass = &mut *self.pass;
        let (atlas, instances, encoding) = (&mut pass.atlas, &mut pass.instances, pass.encoding);
        let (device, queue) = (self.device, self.queue);
        let (font_system, swash) = (&mut *self.font_system, &mut *self.swash);
        let mut nothing_to_draw = 0;
        let emitted = emit_run(
            run,
            offset,
            camera,
            &mut self.layout,
            &mut |sprite: GlyphSprite| match atlas.slot(device, queue, font_system, swash, sprite.key) {
                Some(slot) => {
                    let mut glyph = instance(&sprite, slot, encoding);
                    let min = Vec2::from(glyph.pos);
                    let kept = fade(min, min + Vec2::from(glyph.size));
                    if kept > 0.0 {
                        glyph.color[3] *= kept;
                        instances.push(glyph);
                    }
                }
                None => nothing_to_draw += 1,
            },
        );
        self.counts.runs += 1;
        self.counts.runs_drawn += usize::from(emitted.drawn);
        self.counts.runs_outside_zoom += usize::from(emitted.outside_zoom);
        self.counts.skipped += emitted.skipped + nothing_to_draw;
    }

    /// End the CPU half: upload the instance list the frame's runs made,
    /// growing the instance buffer if it no longer fits, and record the
    /// frame's counts. One upload; nothing when no glyph was drawn.
    pub(crate) fn finish(self) {
        let pass = self.pass;
        let camera = self.camera;
        let surface = [camera.viewport_size.0 as f32, camera.viewport_size.1 as f32];
        if pass.params.surface != surface {
            pass.params.surface = surface;
            self.queue
                .write_buffer(&pass.params_buffer, 0, bytemuck::bytes_of(&pass.params));
        }
        if pass.instances.len() > pass.instance_capacity {
            pass.instance_capacity = pass.instances.len().next_power_of_two();
            pass.instance_buffer = GlyphRunPass::instance_buffer(self.device, pass.instance_capacity);
        }
        if !pass.instances.is_empty() {
            self.queue
                .write_buffer(&pass.instance_buffer, 0, bytemuck::cast_slice(&pass.instances));
        }
        pass.uploaded = pass.instances.len();
        let mut counts = self.counts;
        counts.instances = pass.instances.len();
        counts.draws = u32::from(!pass.instances.is_empty());
        counts.atlas = pass.atlas.counts();
        counts.atlas_entries = pass.atlas.entry_count();
        pass.counts = counts;
    }
}

/// The instance that draws `sprite` from `slot` into a target of
/// `encoding`: the bitmap's rectangle placed by its bearing from the
/// pen, and its color.
///
/// A mask glyph takes the sprite's color, alpha and all, written for
/// the target the way the clear and glyphon write theirs
/// ([`TargetEncoding::channel`]): decoded to linear light on an sRGB
/// target, as it is on a linear one. So a glyph colored like the
/// background matches it on every target. A color glyph (an emoji)
/// keeps its own colors, so its text color and any override color do
/// not reach it — their alpha included — and its alpha is the run's
/// opacity alone; its page's format follows the same encoding
/// ([`TargetEncoding::color_page_format`]). Decided here because it is
/// the slot, not the sprite, that knows which page a glyph is on.
pub(crate) fn instance(sprite: &GlyphSprite, slot: atlas::Slot, encoding: TargetEncoding) -> GlyphInstance {
    let [r, g, b, a] = sprite.color;
    let (color, page) = match slot.page {
        Page::Color => ([1.0, 1.0, 1.0, sprite.opacity], 0.0),
        Page::Mask => (
            [
                encoding.channel(r) as f32,
                encoding.channel(g) as f32,
                encoding.channel(b) as f32,
                f32::from(a) / 255.0,
            ],
            1.0,
        ),
    };
    GlyphInstance {
        pos: [
            (sprite.pen.0 + slot.left) as f32,
            (sprite.pen.1 - slot.top) as f32,
        ],
        size: [slot.size.0 as f32, slot.size.1 as f32],
        uv: [slot.uv.0 as f32, slot.uv.1 as f32],
        color,
        page,
    }
}
