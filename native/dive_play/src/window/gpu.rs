//! The window's own drawing on the graphics card, for what egui's painter cannot do (M4-4):
//! drawing into a picture, a multiply blend, and shaders the game gives as text.
//!
//! The game's drawing stays egui shapes. The parts that need this are taken out as shapes,
//! tessellated by egui (so text, lines and sprites look the same), and drawn here: into a
//! picture's texture before egui's pass, or inside egui's pass at their place among its shapes
//! (a paint callback). Colours are as egui has them: premultiplied, not linear.

use eframe::egui::{self, epaint, Color32, Pos2, Rect, TextureId};
use eframe::{egui_wgpu, wgpu};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const HEAD: &str = r#"
struct U { min: vec2<f32>, span: vec2<f32>, size: vec2<f32>, time: f32, pad: f32, v: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var smp: sampler;
struct Px { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32>, @location(2) at: vec2<f32> };
@vertex fn vs(@location(0) p: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> Px {
    let n = (p - u.min) / u.span;
    return Px(vec4<f32>(n.x * 2.0 - 1.0, 1.0 - n.y * 2.0, 0.0, 1.0), uv, c, n);
}
fn pixel(uv: vec2<f32>) -> vec4<f32> { return textureSampleLevel(tex, smp, uv, 0.0); }
"#;
const PLAIN: &str = "fn effect(p: Px) -> vec4<f32> { return pixel(p.uv) * p.color; }";
const TAIL: &str = "\n@fragment fn fs(p: Px) -> @location(0) vec4<f32> { return effect(p); }\n";
/// pictures drawn into have this format; the screen has its own
const PICTURE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// How a part of the drawing differs from egui's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effect {
    pub multiply: bool,
    /// the shader's name and its four numbers
    pub shader: Option<(String, [f32; 4])>,
}

impl Effect {
    pub fn is_plain(&self) -> bool {
        !self.multiply && self.shader.is_none()
    }
}

/// The space a part is drawn in: `rect` (points) fills the target; `size` and `time` are for shaders.
#[derive(Clone, Copy)]
pub struct Space {
    pub rect: Rect,
    pub size: [f32; 2],
    pub time: f32,
    pub pixels_per_point: f32,
}

struct Item {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    n: u32,
    texture: wgpu::BindGroup,
}

enum Part {
    Mesh(Item),
    /// a part with an effect of its own, inside this one
    Sub(Arc<Run>),
}

/// Shapes ready to draw: on the screen and into a picture.
pub struct Run {
    uniform: wgpu::BindGroup,
    parts: Vec<Part>,
    on_screen: wgpu::RenderPipeline,
    in_picture: wgpu::RenderPipeline,
}

impl Run {
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>, picture: bool) {
        for part in &self.parts {
            match part {
                Part::Mesh(m) => {
                    pass.set_pipeline(if picture { &self.in_picture } else { &self.on_screen });
                    pass.set_bind_group(0, &self.uniform, &[]);
                    pass.set_bind_group(1, &m.texture, &[]);
                    pass.set_vertex_buffer(0, m.vertices.slice(..));
                    pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..m.n, 0, 0..1);
                }
                Part::Sub(r) => r.draw(pass, picture),
            }
        }
    }
}

struct InPass(Arc<Run>);

impl egui_wgpu::CallbackTrait for InPass {
    fn paint(&self, _info: epaint::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, _r: &egui_wgpu::CallbackResources) {
        self.0.draw(pass, false);
    }
}

struct Target {
    texture: wgpu::Texture,
    id: TextureId,
    size: [u32; 2],
    smooth: bool,
    bind: wgpu::BindGroup,
}

pub struct Gpu {
    rs: egui_wgpu::RenderState,
    uniforms: wgpu::BindGroupLayout,
    textures: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    smooth: wgpu::Sampler,
    sharp: wgpu::Sampler,
    white: wgpu::BindGroup,
    /// the game's shaders by name: the code, and whether it is usable
    shaders: HashMap<String, (String, bool)>,
    /// by (shader, multiply, into a picture)
    pipelines: HashMap<(Option<String>, bool, bool), wgpu::RenderPipeline>,
    targets: HashMap<String, Target>,
    /// pictures that went: egui lets go of them when the next frame begins (this one's shapes may still have them)
    went: Vec<TextureId>,
    /// egui's textures as this module binds them
    binds: HashMap<TextureId, (wgpu::Texture, wgpu::BindGroup)>,
    /// this frame's parts drawn in egui's pass, by the address of their callback
    in_pass: HashMap<usize, Arc<Run>>,
    missed: bool,
    letters: Letters,
}

/// Where in egui's picture of all letters those stand that are on the graphics card for certain.
#[derive(Default)]
struct Letters {
    sent: HashSet<[u32; 2]>,
    size: [usize; 2],
    full: f32,
}

fn check(src: &str) -> Result<(), String> {
    use wgpu::naga;
    let m = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    // no loops: one that does not end hangs the graphics card, and nothing here can stop it then
    fn loops(b: &naga::Block) -> bool {
        b.iter().any(|s| match s {
            naga::Statement::Loop { .. } => true,
            naga::Statement::Block(b) => loops(b),
            naga::Statement::If { accept, reject, .. } => loops(accept) || loops(reject),
            naga::Statement::Switch { cases, .. } => cases.iter().any(|c| loops(&c.body)),
            _ => false,
        })
    }
    if m.functions.iter().any(|(_, f)| loops(&f.body)) || m.entry_points.iter().any(|e| loops(&e.function.body)) {
        return Err("a shader cannot have a loop (for, while, loop): one that does not end would stop the graphics card. Write the steps out one by one".into());
    }
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&m)
        .map(|_| ()).map_err(|e| e.emit_to_string(src))
}

/// What the windows are drawn with. On Windows that is DirectX 12 where a graphics card has it, and
/// Vulkan is not even loaded then: some of its drivers end the program in the middle of a game
/// (Intel's for the UHD 630). Elsewhere, and when WGPU_BACKEND names one, eframe's own choice.
pub fn options() -> egui_wgpu::WgpuConfiguration {
    #[allow(unused_mut)]
    let mut c = egui_wgpu::WgpuConfiguration::default();
    #[cfg(windows)]
    if let (None, egui_wgpu::WgpuSetup::CreateNew(usual)) = (wgpu::Backends::from_env(), &c.wgpu_setup) {
        if let Some(dx) = directx(usual) {
            c.wgpu_setup = egui_wgpu::WgpuSetup::Existing(dx);
        }
    }
    c
}

/// A card that DirectX 12 can use for all that the `usual` way asks for (not the one that Windows
/// makes up on the processor).
#[cfg(windows)]
fn directx(usual: &egui_wgpu::WgpuSetupCreateNew) -> Option<egui_wgpu::WgpuSetupExisting> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::DX12, ..usual.clone().instance_descriptor });
    let wish = wgpu::RequestAdapterOptions { power_preference: usual.power_preference, ..Default::default() };
    let adapter = now(instance.request_adapter(&wish))?.ok().filter(|a| a.get_info().device_type != wgpu::DeviceType::Cpu)?;
    let (device, queue) = now(adapter.request_device(&(usual.device_descriptor)(&adapter)))?.ok()?;
    Some(egui_wgpu::WgpuSetupExisting { instance, adapter, device, queue })
}

/// A future that is ready at once (wgpu's on a desktop are).
fn now<T>(f: impl std::future::Future<Output = T>) -> Option<T> {
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(v) => Some(v),
        std::task::Poll::Pending => None,
    }
}

fn bind(d: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler, view: &wgpu::TextureView) -> wgpu::BindGroup {
    d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &[
        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) }] })
}

fn texture(w: u32, h: u32, usage: wgpu::TextureUsages) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor { label: Some("dive"), size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1,
        sample_count: 1, dimension: wgpu::TextureDimension::D2, format: PICTURE, usage, view_formats: &[] }
}

impl Gpu {
    pub fn new(rs: egui_wgpu::RenderState) -> Gpu {
        let (d, q) = (&rs.device, &rs.queue);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty, count: None };
        let uniforms = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            entry(0, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None })] });
        let textures = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            entry(0, wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                                  view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }),
            entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering))] });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&uniforms), Some(&textures)], immediate_size: 0 });
        let sampler = |f| d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: f, min_filter: f, ..Default::default() });
        let (smooth, sharp) = (sampler(wgpu::FilterMode::Linear), sampler(wgpu::FilterMode::Nearest));
        let t = d.create_texture(&texture(1, 1, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST));
        q.write_texture(t.as_image_copy(), &[255; 4], wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: None },
                        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 });
        let white = bind(d, &textures, &sharp, &t.create_view(&Default::default()));
        Gpu { rs, uniforms, textures, layout, smooth, sharp, white, shaders: HashMap::new(), pipelines: HashMap::new(), targets: HashMap::new(), went: Vec::new(),
              binds: HashMap::new(), in_pass: HashMap::new(), missed: false, letters: Letters::default() }
    }

    /// Whether a texture was not there yet since this was last asked.
    pub fn missed(&mut self) -> bool {
        std::mem::take(&mut self.missed)
    }

    /// For another play (a restart, a level): the pictures of the one before go, and what is wrong with a shader is told again.
    pub fn anew(mut self) -> Gpu {
        self.keep_targets(|_| false);
        self.shaders.clear();
        self
    }

    /// The rules are others now: what is still wrong with a shader is told again.
    pub fn tell_again(&mut self) {
        self.shaders.retain(|_, (_, ok)| *ok);
    }

    /// A new frame: last frame's parts are done with.
    pub fn begin_frame(&mut self) {
        self.in_pass.clear();
        for id in self.went.drain(..) {
            self.rs.renderer.write().free_texture(&id);
        }
        // egui's textures that are gone or made anew: let go of them (they stay alive while bound here)
        let r = self.rs.renderer.read();
        self.binds.retain(|id, (tex, _)| r.texture(id).and_then(|t| t.texture.as_ref()) == Some(&*tex));
    }

    /// The game's shaders as its draw code gives them now. Returns what is wrong with the new ones.
    pub fn set_shaders(&mut self, list: &[(String, String)]) -> Vec<String> {
        let mut errors = Vec::new();
        // (a wrong one stays known: it is told once, also when the draw code gives it only now and then)
        self.shaders.retain(|name, (_, ok)| !*ok || list.iter().any(|(n, _)| n == name));
        for (name, code) in list {
            if self.shaders.get(name).is_some_and(|(old, _)| old == code) {
                continue;
            }
            self.pipelines.retain(|k, _| k.0.as_deref() != Some(name.as_str()));
            let ok = match self.make(Some(code), false, false) {
                Ok(_) => true,
                Err(e) => {
                    errors.push(format!("shader {name:?}: {e}"));
                    false
                }
            };
            self.shaders.insert(name.clone(), (code.clone(), ok));
        }
        errors
    }

    fn make(&self, code: Option<&str>, multiply: bool, picture: bool) -> Result<wgpu::RenderPipeline, String> {
        let d = &self.rs.device;
        let src = format!("{HEAD}\n{}\n{TAIL}", code.unwrap_or(PLAIN));
        check(&src).map_err(|e| e.replace(HEAD, ""))?;
        // what the check does not see must not end the window either
        let scopes = [wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::Internal, wgpu::ErrorFilter::OutOfMemory].map(|f| d.push_error_scope(f));
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(src.into()) });
        let over = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add };
        // premultiplied: what is there times (colour + 1 - alpha)
        let color = if multiply { wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Dst, ..over } } else { over };
        let alpha = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::OneMinusDstAlpha, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let alpha = if multiply { wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, ..alpha } } else { alpha };
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4];
        let p = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: Some(&self.layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 20, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })] },
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: if picture { PICTURE } else { self.rs.target_format },
                                                         blend: Some(wgpu::BlendState { color, alpha }), write_mask: wgpu::ColorWrites::ALL })] }),
            multiview_mask: None, cache: None,
        });
        // (the last pushed is the first to pop)
        let mut wrong = None;
        for scope in scopes.into_iter().rev() {
            match now(scope.pop()) {
                Some(None) => {}
                Some(Some(e)) => wrong = Some(e.to_string()),
                None => wrong = Some("the graphics card did not answer".into()),
            }
        }
        wrong.map_or(Ok(p), Err)
    }

    /// The pipeline of an effect; a shader that is missing or wrong draws as none.
    fn pipeline(&mut self, effect: &Effect, picture: bool) -> Option<wgpu::RenderPipeline> {
        let name = effect.shader.as_ref().map(|s| s.0.clone()).filter(|n| self.shaders.get(n).is_some_and(|s| s.1));
        let key = (name, effect.multiply, picture);
        if !self.pipelines.contains_key(&key) {
            let code = key.0.as_ref().map(|n| self.shaders[n].0.clone());
            let p = self.make(code.as_deref(), effect.multiply, picture).ok()?;
            self.pipelines.insert(key.clone(), p);
        }
        self.pipelines.get(&key).cloned()
    }

    /// A picture to draw into, made or made anew when its size changes. Returns it for egui.
    pub fn target(&mut self, name: &str, w: u32, h: u32, smooth: bool) -> TextureId {
        let d = &self.rs.device;
        let filter = if smooth { wgpu::FilterMode::Linear } else { wgpu::FilterMode::Nearest };
        let old = self.targets.get(name);
        if let Some(t) = old.filter(|t| t.size == [w, h] && t.smooth == smooth) {
            return t.id;
        }
        let read = if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() }; // (`pixels`)
        let tex = d.create_texture(&texture(w, h, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT | read));
        let view = tex.create_view(&Default::default());
        let id = match old {
            Some(t) => {
                self.rs.renderer.write().update_egui_texture_from_wgpu_texture(d, &view, filter, t.id);
                t.id
            }
            None => self.rs.renderer.write().register_native_texture(d, &view, filter),
        };
        let bind = bind(d, &self.textures, if smooth { &self.smooth } else { &self.sharp }, &view);
        self.targets.insert(name.to_string(), Target { texture: tex, id, size: [w, h], smooth, bind });
        id
    }

    pub fn target_of(&self, name: &str) -> Option<(TextureId, [usize; 2])> {
        self.targets.get(name).map(|t| (t.id, [t.size[0] as usize, t.size[1] as usize]))
    }

    /// Pictures the game no longer draws into go.
    pub fn keep_targets(&mut self, keep: impl Fn(&str) -> bool) {
        let gone: Vec<String> = self.targets.keys().filter(|n| !keep(n)).cloned().collect();
        for n in gone {
            if let Some(t) = self.targets.remove(&n) {
                self.went.push(t.id);
            }
        }
    }

    /// How this module binds one of egui's textures. None: it is not on the graphics card (`send_pictures`
    /// sends those that egui still has: this one went with a pass that egui begins again).
    fn bind_of(&mut self, id: TextureId, not: Option<&str>) -> Option<wgpu::BindGroup> {
        if let Some((name, t)) = self.targets.iter().find(|(_, t)| t.id == id) {
            // a picture cannot be drawn into itself
            return (not != Some(name.as_str())).then(|| t.bind.clone());
        }
        let r = self.rs.renderer.read();
        let Some(tex) = r.texture(&id).and_then(|t| t.texture.as_ref().map(|x| (x.clone(), t.options))) else {
            self.missed = true;
            return None;
        };
        let (tex, options) = tex;
        drop(r);
        if let Some((old, b)) = self.binds.get(&id) {
            if *old == tex {
                return Some(b.clone());
            }
        }
        let smooth = options.is_none_or(|o| o.magnification == egui::TextureFilter::Linear);
        let b = bind(&self.rs.device, &self.textures, if smooth { &self.smooth } else { &self.sharp }, &tex.create_view(&Default::default()));
        self.binds.insert(id, (tex, b.clone()));
        Some(b)
    }

    /// egui sends the letters that are new in a frame to the graphics card when the frame ends, and a picture is
    /// drawn into before that. So letters that no part has had yet are sent first.
    fn send_letters(&mut self, ctx: &egui::Context, parts: &[epaint::ClippedPrimitive]) {
        let (size, full) = ctx.fonts(|f| (f.font_image_resolution(), f.font_atlas_fill_ratio()));
        if size != self.letters.size || full < self.letters.full {
            self.letters.sent.clear(); // (egui made its picture larger, or began it anew: other places)
        }
        (self.letters.size, self.letters.full) = (size, full);
        let before = self.letters.sent.len();
        for p in parts {
            if let epaint::Primitive::Mesh(m) = &p.primitive {
                if m.texture_id == TextureId::default() {
                    self.letters.sent.extend(m.vertices.iter().filter(|v| v.uv != epaint::WHITE_UV).map(|v| [v.uv.x.to_bits(), v.uv.y.to_bits()]));
                }
            }
        }
        if self.letters.sent.len() > before {
            let all = epaint::ImageDelta::full(ctx.fonts(|f| f.image()), epaint::TextureAtlas::texture_options());
            self.rs.renderer.write().update_texture(&self.rs.device, &self.rs.queue, TextureId::default(), &all);
        }
    }

    /// ... and so are egui's other new pictures: a sprite's file that was read in this frame.
    fn send_pictures(&mut self, ctx: &egui::Context) {
        let mut new = ctx.tex_manager().write().take_delta();
        let mut r = self.rs.renderer.write();
        // (not the letters': until the window's first frame ends egui has a picture without a size for them)
        for (id, all) in new.set.drain().filter(|(id, _)| *id != TextureId::default()) {
            all.iter().for_each(|d| r.update_texture(&self.rs.device, &self.rs.queue, id, d));
        }
        self.went.extend(new.free.drain());
    }

    fn uniform(&self, s: &Space, v: [f32; 4]) -> wgpu::BindGroup {
        use wgpu::util::DeviceExt;
        let mut u = Vec::with_capacity(48);
        for f in [s.rect.min.x, s.rect.min.y, s.rect.width(), s.rect.height(), s.size[0], s.size[1], s.time, 0.0, v[0], v[1], v[2], v[3]] {
            u.extend_from_slice(&f.to_le_bytes());
        }
        let d = &self.rs.device;
        let b = d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &u, usage: wgpu::BufferUsages::UNIFORM });
        d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.uniforms,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: b.as_entire_binding() }] })
    }

    fn item(&self, mesh: &epaint::Mesh, texture: wgpu::BindGroup) -> Item {
        use wgpu::util::DeviceExt;
        // SAFETY: epaint::Vertex is repr(C): two f32 pairs and four bytes, 20 bytes, no padding
        let v = unsafe { std::slice::from_raw_parts(mesh.vertices.as_ptr().cast::<u8>(), mesh.vertices.len() * 20) };
        // SAFETY: u32 has no padding
        let i = unsafe { std::slice::from_raw_parts(mesh.indices.as_ptr().cast::<u8>(), mesh.indices.len() * 4) };
        let d = &self.rs.device;
        let buf = |contents: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage });
        Item { vertices: buf(v, wgpu::BufferUsages::VERTEX), indices: buf(i, wgpu::BufferUsages::INDEX), n: mesh.indices.len() as u32, texture }
    }

    /// Shapes made ready to draw with an effect. `into`: the picture they will be drawn into.
    /// None: there is nothing to draw with (the effect's pipeline could not be made).
    pub fn run(&mut self, ctx: &egui::Context, shapes: Vec<epaint::ClippedShape>, space: Space, effect: &Effect, into: Option<&str>) -> Option<Arc<Run>> {
        let (on_screen, in_picture) = (self.pipeline(effect, false)?, self.pipeline(effect, true)?);
        let mut parts = Vec::new();
        let shapes = ctx.tessellate(shapes, space.pixels_per_point);
        self.send_letters(ctx, &shapes);
        self.send_pictures(ctx);
        for p in shapes {
            match p.primitive {
                epaint::Primitive::Mesh(m) if !m.indices.is_empty() => {
                    if let Some(t) = if m.texture_id == TextureId::default() && m.vertices.iter().all(|v| v.uv == epaint::WHITE_UV) {
                        Some(self.white.clone())
                    } else {
                        self.bind_of(m.texture_id, into)
                    } {
                        parts.push(Part::Mesh(self.item(&m, t)));
                    }
                }
                epaint::Primitive::Mesh(_) | epaint::Primitive::Clear(_) => {}
                epaint::Primitive::Callback(c) => {
                    if let Some(r) = self.in_pass.get(&(Arc::as_ptr(&c.callback) as *const () as usize)) {
                        parts.push(Part::Sub(r.clone()));
                    }
                }
            }
        }
        let v = effect.shader.as_ref().map_or([0.0; 4], |s| s.1);
        Some(Arc::new(Run { uniform: self.uniform(&space, v), parts, on_screen, in_picture }))
    }

    /// One picture as a part: `picture` stretched over `rect`, with an effect.
    pub fn picture_run(&mut self, picture: &str, rect: Rect, space: Space, effect: &Effect) -> Option<Arc<Run>> {
        let (on_screen, in_picture) = (self.pipeline(effect, false)?, self.pipeline(effect, true)?);
        let mut m = epaint::Mesh::default();
        m.add_rect_with_uv(rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        let t = self.targets.get(picture)?.bind.clone();
        let v = effect.shader.as_ref().map_or([0.0; 4], |s| s.1);
        Some(Arc::new(Run { uniform: self.uniform(&space, v), parts: vec![Part::Mesh(self.item(&m, t))], on_screen, in_picture }))
    }

    /// A part as a shape of egui's: drawn in egui's pass, at its place among the others. `rect`
    /// is the space the part was made for.
    pub fn shape(&mut self, run: Arc<Run>, rect: Rect) -> egui::Shape {
        let c = egui_wgpu::Callback::new_paint_callback(rect, InPass(run.clone()));
        self.in_pass.insert(Arc::as_ptr(&c.callback) as *const () as usize, run);
        egui::Shape::Callback(c)
    }

    /// Draw a part into a picture now (before egui draws this frame). `clear`: start from this
    /// colour (premultiplied, 0-1); None: over what is there.
    pub fn draw_into(&mut self, picture: &str, clear: Option<[f64; 4]>, run: &Run) {
        let Some(t) = self.targets.get(picture) else { return };
        let d = &self.rs.device;
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let view = t.texture.create_view(&Default::default());
            let load = match clear {
                Some([r, g, b, a]) => wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                None => wgpu::LoadOp::Load,
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, depth_stencil_attachment: None, timestamp_writes: None,
                occlusion_query_set: None, multiview_mask: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })] });
            run.draw(&mut pass, true);
        }
        self.rs.queue.submit([enc.finish()]);
    }
}

/// For the tests: a graphics card and no window.
#[cfg(test)]
impl Gpu {
    /// None: this machine has none, not even one on its processor.
    pub fn of_the_machine() -> Option<Gpu> {
        let c = options();
        let instance = match &c.wgpu_setup {
            egui_wgpu::WgpuSetup::Existing(e) => e.instance.clone(),
            egui_wgpu::WgpuSetup::CreateNew(n) => wgpu::Instance::new(n.clone().instance_descriptor),
        };
        now(egui_wgpu::RenderState::create(&c, &instance, None, Default::default()))?.ok().map(Gpu::new)
    }

    /// The frame ends: egui's new pictures and letters go to the graphics card.
    pub fn frame_ends(&mut self, mut new: egui::TexturesDelta) {
        let mut r = self.rs.renderer.write();
        for (id, all) in new.set.drain() {
            all.iter().for_each(|d| r.update_texture(&self.rs.device, &self.rs.queue, id, d));
        }
        new.clear();
    }

    /// Whether egui has this picture. (It leaves out a shape whose picture it has not.)
    pub fn has(&self, id: TextureId) -> bool {
        self.rs.renderer.read().texture(&id).is_some()
    }

    /// What is in a picture drawn into, row by row.
    pub fn pixels(&self, name: &str) -> Vec<[u8; 4]> {
        let t = &self.targets[name];
        let ([w, h], d) = (t.size, &self.rs.device);
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let to = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * h) as u64, mapped_at_creation: false,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ });
        let mut enc = d.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(t.texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &to,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } }, t.texture.size());
        self.rs.queue.submit([enc.finish()]);
        to.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
        d.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let all = to.get_mapped_range(..).unwrap();
        all.chunks(row as usize).flat_map(|r| r[..(w * 4) as usize].chunks(4)).map(|p| [p[0], p[1], p[2], p[3]]).collect()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_draws_with_directx_12_where_a_card_has_it() {
        let cards = |b: wgpu::Backends| now(wgpu::Instance::new(wgpu::InstanceDescriptor { backends: b, ..wgpu::InstanceDescriptor::new_without_display_handle() })
            .enumerate_adapters(b)).unwrap().iter().filter(|a| a.get_info().device_type != wgpu::DeviceType::Cpu).count();
        let asked = wgpu::Backends::from_env().is_some();
        match options().wgpu_setup {
            egui_wgpu::WgpuSetup::Existing(e) => assert!(!asked && e.adapter.get_info().backend == wgpu::Backend::Dx12),
            egui_wgpu::WgpuSetup::CreateNew(_) => assert!(asked || cards(wgpu::Backends::DX12) == 0),
        }
    }
}
