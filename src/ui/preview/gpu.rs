use super::{FaceQuad, PreviewCamera, PreviewMesh};
use eframe::{
    egui, egui_glow,
    glow::{self, HasContext},
};
use std::sync::{Arc, Mutex, Weak};

// One instance per quad. Keep explicit normals because baked models can be double-sided.
const VERT: &str = r#"#version 330 core
layout(location=0) in vec3 corner[4];
layout(location=4) in vec2 uv[4];
layout(location=8) in vec3 normal;
layout(location=9) in vec4 tint;
uniform vec3 right, up, view;
uniform vec2 pan;
uniform float zscale;
out vec2 tex, local;
out vec4 color;
void main() {
    int i = gl_VertexID;
    vec3 p = corner[i];
    gl_Position = vec4(vec2(dot(p,right),dot(p,up)) + pan, -dot(p,view)*zscale, 1.);
    if (dot(normal,view) <= -0.02) gl_Position = vec4(2.,2.,2.,1.);
    tex = uv[i];
    local = vec2(i==1 || i==2, i>=2);
    color = tint;
}"#;

const FRAG: &str = r#"#version 330 core
in vec2 tex, local;
in vec4 color;
uniform sampler2D atlas;
uniform bool translucent, edges, srgb;
uniform float dim;
out vec4 pixel;
void main() {
    vec4 t = texture(atlas,tex);
    if (srgb) t.rgb = mix(12.92*t.rgb,1.055*pow(t.rgb,vec3(1./2.4))-.055,greaterThan(t.rgb,vec3(.0031308)));
    pixel = color*t;
    vec2 dist = min(local,1.-local)/max(fwidth(local),vec2(.00001));
    if (pixel.a < .01 || (pixel.a < .999) != translucent) discard;
    if (edges && min(dist.x,dist.y)<.65) pixel.rgb *= .82;
    pixel.rgb *= dim;
}"#;

struct Buffers {
    program: glow::Program,
    vao: glow::VertexArray,
    buffer: glow::Buffer,
    source: Weak<Vec<FaceQuad>>,
}

pub struct GpuPreview(Arc<Mutex<Buffers>>);

impl GpuPreview {
    pub fn new(gl: &Arc<glow::Context>) -> Option<Self> {
        // SAFETY: eframe makes the GL context current during setup, paint and shutdown.
        unsafe {
            let program = gl.create_program().ok()?;
            for (kind, src) in [(glow::VERTEX_SHADER, VERT), (glow::FRAGMENT_SHADER, FRAG)] {
                let shader = gl.create_shader(kind).ok()?;
                gl.shader_source(shader, src);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    eprintln!("Preview: {}", gl.get_shader_info_log(shader));
                    gl.delete_shader(shader);
                    gl.delete_program(program);
                    return None;
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                eprintln!("Preview: {}", gl.get_program_info_log(program));
                gl.delete_program(program);
                return None;
            }
            let vao = gl.create_vertex_array().ok()?;
            let buffer = gl.create_buffer().ok()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            let mut offset = 0;
            for (index, n) in [3, 3, 3, 3, 2, 2, 2, 2, 3, 4].into_iter().enumerate() {
                let i = index as u32;
                gl.enable_vertex_attrib_array(i);
                gl.vertex_attrib_pointer_f32(i, n, glow::FLOAT, false, 27 * 4, offset);
                gl.vertex_attrib_divisor(i, 1);
                offset += n * 4;
            }
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            Some(Self(Arc::new(Mutex::new(Buffers {
                program,
                vao,
                buffer,
                source: Weak::new(),
            }))))
        }
    }

    pub fn destroy(self, gl: &glow::Context) {
        let b = self.0.lock().unwrap();
        unsafe {
            gl.delete_buffer(b.buffer);
            gl.delete_vertex_array(b.vao);
            gl.delete_program(b.program);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        id: egui::TextureId,
        mesh: &PreviewMesh,
        cam: &PreviewCamera,
        right: [f32; 3],
        up: [f32; 3],
        view: [f32; 3],
        scale: f32,
        dim: f32,
    ) {
        let state = self.0.clone();
        let faces = mesh.faces.clone();
        let edges = cam.show_edges;
        let zscale = 1.0 / (mesh.radius + 4.);
        let (sx, sy) = (2. / rect.width(), 2. / rect.height());
        let pan = (cam.pan_x * sx, -cam.pan_y * sy);
        let callback = egui_glow::CallbackFn::new(move |_, painter| {
            let Some(texture) = painter.texture(id) else {
                return;
            };
            let gl = painter.gl();
            let mut b = state.lock().unwrap();
            unsafe {
                gl.bind_vertex_array(Some(b.vao));
                if !b.source.ptr_eq(&Arc::downgrade(&faces)) {
                    gl.bind_buffer(glow::ARRAY_BUFFER, Some(b.buffer));
                    // Bound staging memory even for very large imports.
                    gl.buffer_data_size(
                        glow::ARRAY_BUFFER,
                        (faces.len() * 108) as i32,
                        glow::STATIC_DRAW,
                    );
                    let mut data = Vec::new();
                    for (i, batch) in faces.chunks(16384).enumerate() {
                        data.clear();
                        for f in batch {
                            data.extend_from_slice(f.corners.as_flattened());
                            data.extend_from_slice(f.uv.as_flattened());
                            data.extend_from_slice(&f.normal);
                            data.extend(f.color.to_array().map(|v| v as f32 / 255.));
                        }
                        gl.buffer_sub_data_u8_slice(
                            glow::ARRAY_BUFFER,
                            (i * 16384 * 108) as i32,
                            bytemuck::cast_slice(&data),
                        );
                    }
                    gl.bind_buffer(glow::ARRAY_BUFFER, None);
                    b.source = Arc::downgrade(&faces);
                }
                gl.use_program(Some(b.program));
                let loc = |name| gl.get_uniform_location(b.program, name);
                for (name, v) in [
                    ("right", right.map(|x| x * sx * scale)),
                    ("up", up.map(|x| x * sy * scale)),
                    ("view", view),
                ] {
                    gl.uniform_3_f32_slice(loc(name).as_ref(), &v);
                }
                gl.uniform_2_f32(loc("pan").as_ref(), pan.0, pan.1);
                gl.uniform_1_f32(loc("zscale").as_ref(), zscale);
                gl.uniform_1_f32(loc("dim").as_ref(), dim);
                gl.uniform_1_i32(loc("edges").as_ref(), edges as i32);
                gl.uniform_1_i32(
                    loc("srgb").as_ref(),
                    gl.supported_extensions().iter().any(|e| e.contains("sRGB")) as i32,
                );
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.uniform_1_i32(loc("atlas").as_ref(), 0);
                gl.enable(glow::DEPTH_TEST);
                gl.depth_mask(true);
                gl.depth_func(glow::LESS);
                gl.clear(glow::DEPTH_BUFFER_BIT);
                // Cutouts write depth before translucent glass and water.
                for pass in 0..2 {
                    gl.depth_mask(pass == 0);
                    gl.uniform_1_i32(loc("translucent").as_ref(), pass);
                    gl.draw_arrays_instanced(glow::TRIANGLE_FAN, 0, 4, faces.len() as i32);
                }
                gl.depth_mask(true);
                gl.disable(glow::DEPTH_TEST);
                gl.bind_vertex_array(None);
            }
        });
        painter.add(egui::PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    }
}
