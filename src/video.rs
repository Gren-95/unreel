//! The iced widget that shows a frame, as large as fits, with its subtitles.

use std::sync::Arc;

use iced::widget::shader::{self, Viewport};
use iced::{Element, Length, Rectangle, mouse, wgpu};

use crate::frame::Frame;
use crate::frames::FrameSource;
use crate::subtitles::{Overlay, Subtitles};

/// The widget. `subtitles` are drawn at the size of the window, so they stay sharp, and above the lowest `covered` part
/// of it, where the controls are.
pub fn view<'a, M: 'a>(frame: Option<Arc<Frame>>, subtitles: Subtitles, covered: f32) -> Element<'a, M> {
    shader::Shader::new(Video {
        frame,
        subtitles,
        covered,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// The newest frame, if there is one that was not taken yet.
pub fn next_frame(source: &FrameSource) -> Option<Arc<Frame>> {
    source.take().and_then(Frame::new).map(Arc::new)
}

struct Video {
    frame: Option<Arc<Frame>>,
    subtitles: Subtitles,
    covered: f32,
}

impl<M> shader::Program<M> for Video {
    type State = ();
    type Primitive = Picture;

    fn draw(&self, (): &(), _: mouse::Cursor, _: Rectangle) -> Picture {
        Picture {
            frame: self.frame.clone(),
            subtitles: self.subtitles.clone(),
            covered: self.covered,
        }
    }
}

#[derive(Debug)]
struct Picture {
    frame: Option<Arc<Frame>>,
    subtitles: Subtitles,
    covered: f32,
}

/// Left, top, width and height of a picture of `size` as large as fits into `space`, in the middle.
fn fit(size: (u32, u32), space: (f32, f32)) -> [f32; 4] {
    let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let scale = (space.0 / width).min(space.1 / height);
    let (width, height) = ((width * scale).round(), (height * scale).round());
    [
        ((space.0 - width) / 2.0).floor(),
        ((space.1 - height) / 2.0).floor(),
        width,
        height,
    ]
}

/// A rectangle in dots of `space` as the corners the graphics chip counts in: -1 to 1, up is more.
fn clip_corners([left, top, width, height]: [f32; 4], space: (f32, f32)) -> [f32; 4] {
    let x = |dots: f32| dots / space.0 * 2.0 - 1.0;
    let y = |dots: f32| 1.0 - dots / space.1 * 2.0;
    [x(left), y(top), x(left + width), y(top + height)]
}

/// The top for something of `height` that would be at `top`, moved up until it ends above `floor`.
fn above(top: f32, height: f32, floor: f32) -> f32 {
    top.min((floor - height).max(0.0))
}

const UNIFORM_FLOATS: usize = 44;
const UNIFORM_SIZE: u64 = UNIFORM_FLOATS as u64 * 4;

fn bytes(numbers: &[f32; UNIFORM_FLOATS]) -> Vec<u8> {
    numbers.iter().flat_map(|number| number.to_ne_bytes()).collect()
}

/// The numbers of `Uniforms` in video.wgsl.
fn uniforms(frame: Option<&Frame>, place: [f32; 4], wants_light: bool) -> [f32; UNIFORM_FLOATS] {
    let mut numbers = [0.0; UNIFORM_FLOATS];
    numbers[..4].copy_from_slice(&place);
    if let Some(frame) = frame {
        let conversion = frame.conversion();
        for (index, row) in frame.rotation().rows().iter().enumerate() {
            numbers[4 + index * 4..][..3].copy_from_slice(row);
        }
        for (index, row) in conversion.matrix.iter().chain(&conversion.gamut).enumerate() {
            numbers[12 + index * 4..][..4].copy_from_slice(row);
        }
        // Ten bits are stored at the top of sixteen.
        let largest = if frame.bits() == 8 { 255.0 } else { 1023.0 * 64.0 };
        numbers[36..39].copy_from_slice(&[largest, conversion.peak, conversion.screen]);
        numbers[40] = f32::from_bits(conversion.steps);
    }
    numbers[41] = f32::from_bits(u32::from(wants_light));
    numbers
}

/// What to draw one kind of thing with: its numbers and pictures.
struct Layer {
    uniforms: wgpu::Buffer,
    bindings: Option<wgpu::BindGroup>,
}

struct Painter {
    picture: wgpu::RenderPipeline,
    overlay: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    wants_light: bool,
    empty_numbers: wgpu::TextureView,
    empty_picture: wgpu::TextureView,
    frame: Layer,
    planes: Option<Planes>,
    subtitle: Layer,
    has_subtitle: bool,
}

/// The textures of a frame; kept while frames have the same shape.
struct Planes {
    shape: (u32, u32, u32),
    shown: u64,
    first: wgpu::Texture,
    second: wgpu::Texture,
}

fn texture(device: &wgpu::Device, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("dots-player picture"),
        size: extent(size),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: width.max(1),
        height: height.max(1),
        depth_or_array_layers: 1,
    }
}

fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &[u8], stride: u32) {
    let size = texture.size();
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(stride),
        rows_per_image: None,
    };
    queue.write_texture(texture.as_image_copy(), data, layout, size);
}

impl Painter {
    fn bind(&self, device: &wgpu::Device, uniforms: &wgpu::Buffer, views: [&wgpu::TextureView; 3]) -> wgpu::BindGroup {
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: uniforms.as_entire_binding(),
        }];
        entries.extend((1..).zip(views).map(|(binding, view)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        }));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dots-player"),
            layout: &self.layout,
            entries: &entries,
        })
    }

    fn load_frame(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Frame) {
        let shape = (frame.width(), frame.height(), frame.bits());
        if self.planes.as_ref().is_none_or(|planes| planes.shape != shape) {
            let formats = match frame.bits() {
                8 => (wgpu::TextureFormat::R8Uint, wgpu::TextureFormat::Rg8Uint),
                _ => (wgpu::TextureFormat::R16Uint, wgpu::TextureFormat::Rg16Uint),
            };
            let half = (frame.width().div_ceil(2), frame.height().div_ceil(2));
            let first = texture(device, (frame.width(), frame.height()), formats.0);
            let second = texture(device, half, formats.1);
            let views = [&first, &second].map(|texture| texture.create_view(&wgpu::TextureViewDescriptor::default()));
            let bindings = self.bind(
                device,
                &self.frame.uniforms,
                [&views[0], &views[1], &self.empty_picture],
            );
            self.frame.bindings = Some(bindings);
            self.planes = Some(Planes {
                shape,
                shown: 0,
                first,
                second,
            });
        }
        if let Some(planes) = self.planes.as_mut().filter(|planes| planes.shown != frame.id()) {
            planes.shown = frame.id();
            for (index, texture) in [&planes.first, &planes.second].into_iter().enumerate() {
                let (data, stride) = frame.plane(index as u32);
                upload(queue, texture, data, stride);
            }
        }
    }

    fn load_subtitle(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, overlay: &Overlay) {
        let texture = texture(device, (overlay.width, overlay.height), wgpu::TextureFormat::Bgra8Unorm);
        upload(queue, &texture, &overlay.pixels, overlay.width * 4);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let empty = &self.empty_numbers;
        self.subtitle.bindings = Some(self.bind(device, &self.subtitle.uniforms, [empty, empty, &view]));
    }
}

impl shader::Primitive for Picture {
    type Pipeline = Painter;

    fn prepare(
        &self,
        painter: &mut Painter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        painter.has_subtitle = false;
        let Some(frame) = &self.frame else { return };
        let limit = device.limits().max_texture_dimension_2d;
        if frame.width() > limit || frame.height() > limit {
            return;
        }
        let scale = viewport.scale_factor();
        let space = (bounds.width * scale, bounds.height * scale);
        let place = fit(frame.display_size(), space);
        painter.load_frame(device, queue, frame);
        let numbers = uniforms(Some(frame), clip_corners(place, space), painter.wants_light);
        queue.write_buffer(&painter.frame.uniforms, 0, &bytes(&numbers));

        let size = (place[2] as u32, place[3] as u32);
        if let Some(overlay) = self.subtitles.overlay(frame.time(), size) {
            painter.load_subtitle(device, queue, &overlay);
            let height = overlay.height as f32;
            let top = above(place[1] + overlay.y as f32, height, space.1 - self.covered * scale);
            let area = [place[0] + overlay.x as f32, top, overlay.width as f32, height];
            let numbers = uniforms(None, clip_corners(area, space), painter.wants_light);
            queue.write_buffer(&painter.subtitle.uniforms, 0, &bytes(&numbers));
            painter.has_subtitle = true;
        }
    }

    fn draw(&self, painter: &Painter, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let layers = [
            (self.frame.is_some(), &painter.picture, &painter.frame),
            (painter.has_subtitle, &painter.overlay, &painter.subtitle),
        ];
        for (is_shown, pipeline, layer) in layers {
            if let Some(bindings) = layer.bindings.as_ref().filter(|_| is_shown) {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bindings, &[]);
                pass.draw(0..6, 0..1);
            }
        }
        true
    }
}

fn bind_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty,
        count: None,
    };
    let picture = |sample_type| wgpu::BindingType::Texture {
        sample_type,
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    };
    let numbers = wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("dots-player"),
        entries: &[
            entry(0, numbers),
            entry(1, picture(wgpu::TextureSampleType::Uint)),
            entry(2, picture(wgpu::TextureSampleType::Uint)),
            entry(3, picture(wgpu::TextureSampleType::Float { filterable: false })),
        ],
    })
}

impl shader::Pipeline for Painter {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let layout = bind_layout(device);
        let module = device.create_shader_module(wgpu::include_wgsl!("video.wgsl"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dots-player"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = |fragment: &str, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("dots-player"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("corner"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let layer = || Layer {
            uniforms: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("dots-player"),
                size: UNIFORM_SIZE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            bindings: None,
        };
        let empty = |format| texture(device, (1, 1), format).create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            picture: pipeline("picture", None),
            overlay: pipeline("subtitles", Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            wants_light: format.is_srgb(),
            empty_numbers: empty(wgpu::TextureFormat::Rg8Uint),
            empty_picture: empty(wgpu::TextureFormat::Bgra8Unorm),
            frame: layer(),
            planes: None,
            subtitle: layer(),
            has_subtitle: false,
            layout,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_fit_a_picture_in_the_middle() {
        assert_eq!(fit((1920, 1080), (1920.0, 1200.0)), [0.0, 60.0, 1920.0, 1080.0]);
        assert_eq!(fit((100, 200), (400.0, 400.0)), [100.0, 0.0, 200.0, 400.0]);
        assert_eq!(fit((0, 0), (10.0, 10.0)), [0.0, 0.0, 10.0, 10.0]);
    }

    #[test]
    fn should_lift_subtitles_above_the_controls() {
        assert_eq!(above(600.0, 50.0, 720.0), 600.0);
        assert_eq!(above(660.0, 50.0, 628.0), 578.0);
        assert_eq!(above(0.0, 700.0, 628.0), 0.0);
    }

    #[test]
    fn should_count_corners_from_the_middle() {
        assert_eq!(
            clip_corners([0.0, 0.0, 50.0, 100.0], (100.0, 100.0)),
            [-1.0, 1.0, 0.0, -1.0]
        );
    }
}
