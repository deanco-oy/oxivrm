//! What an app draws itself, behind and in front of the avatars.

use super::*;

/// When a [`Layer`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Before avatars and props, such as a wall or a window with rain.
    Behind,
    /// After them, such as steam or a curtain.
    Front,
}

/// The picture while your program draws into it, for [`Renderer::render_with_layers`].
///
/// Colors are linear and premultiplied, so an alpha of 0 adds light. Depth is 1 at the camera's
/// `near` and 0 at the far end. A pipeline that takes part in it compares with
/// `GreaterEqual`, and one that ignores it with `Always`.
pub struct Layer<'a> {
    #[allow(missing_docs)]
    pub place: Place,
    /// Where to put your passes. It already holds what comes before them. If you submit work of
    /// your own, submit this one first, and leave a new one here.
    pub encoder: &'a mut wgpu::CommandEncoder,
    /// Has the format [`Layer::COLOR`].
    pub color: &'a TextureView,
    /// Has the format [`Layer::DEPTH`].
    pub depth: &'a TextureView,
    /// In pixels.
    pub size: (u32, u32),
    /// From the world to the picture, as in [`Camera::view_projection`].
    pub view_projection: Mat4,
}

impl Layer<'_> {
    /// The format of the picture's colors.
    pub const COLOR: TextureFormat = COLOR;
    /// The format of its depth.
    pub const DEPTH: TextureFormat = DEPTH;

    /// Begins a pass that draws over what is there. A pass of your own has to load and store
    /// both views as well, and must not resolve them.
    pub fn begin(&mut self) -> wgpu::RenderPass<'_> {
        begin(self.encoder, self.color, self.depth, None)
    }
}

/// Loads what is there, or clears it first with a color and a depth.
fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    color: &TextureView,
    depth: &TextureView,
    clear: Option<(wgpu::Color, f32)>,
) -> wgpu::RenderPass<'a> {
    let (color_load, depth_load) =
        clear.map_or((LoadOp::Load, LoadOp::Load), |(c, d)| (LoadOp::Clear(c), LoadOp::Clear(d)));
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("oxivrm layer"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: color_load, store: StoreOp::Store },
        })],
        depth_stencil_attachment: depth_attachment(depth, depth_load, StoreOp::Store),
        ..Default::default()
    })
}

impl Targets {
    pub fn layer<'a>(
        &'a self,
        encoder: &'a mut wgpu::CommandEncoder,
        place: Place,
        view_projection: Mat4,
    ) -> Layer<'a> {
        let color = self.multisampled.as_ref().unwrap_or(&self.color);
        Layer { place, encoder, color, depth: &self.depth, size: self.size, view_projection }
    }

    /// Empties the picture, so that everything after this can add to it.
    pub fn begin_layers(&self, encoder: &mut wgpu::CommandEncoder) {
        let color = self.multisampled.as_ref().unwrap_or(&self.color);
        begin(encoder, color, &self.depth, Some((wgpu::Color::TRANSPARENT, 0.0)));
    }

    /// Smooths the edges, which otherwise happens while drawing the avatars.
    pub fn end_layers(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(view) = &self.multisampled else { return };
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oxivrm resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: Some(&self.color),
                ops: wgpu::Operations { load: LoadOp::Load, store: StoreOp::Discard },
            })],
            ..Default::default()
        });
    }
}

impl Renderer {
    /// Samples per pixel of the picture, for the pipelines of a [`Layer`]: 1 at
    /// [`Quality::Low`] and 4 otherwise.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// Like [`Renderer::render_with_props`], and lets your program draw into the same picture. It
    /// calls `layers` twice, once for each [`Place`]. Smooth edges, glow and
    /// [`Style::film`](crate::Style::film) come afterwards, so they also apply to what you draw.
    /// Avatars cast no shadows on it.
    ///
    /// Plain pictures behind the avatars are easier with [`Background::Picture`], and invisible
    /// furniture that hides them with [`Model::set_holdout`].
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_layers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &TextureView,
        size: (u32, u32),
        scene: &Scene,
        avatars: &[&Avatar],
        props: &[&Model],
        layers: &mut dyn FnMut(&mut Layer),
    ) {
        self.render_all(device, queue, Some(view), size, scene, avatars, props, Some(layers));
    }
}
