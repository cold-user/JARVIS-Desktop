use std::sync::Arc;

use eframe::{
    egui::{self, Vec2},
    egui_glow::CallbackFn,
    glow::{self, HasContext},
};

const MESH: &[u8] = include_bytes!("reactor_mesh.bin");
fn pose(time: f64, p: Vec2, work: f32, level: f32) -> [f32; 7] {
    let t = time as f32;
    let scan = (t * 1.65).sin() * work;
    let search = (t * 0.94 + 0.8).sin() * work;
    [
        p.x * 4. + scan * 9.,
        p.y * 4. + search * 5. + (t * 1.1).sin() * 2.,
        p.x * 0.27 + scan * 0.33 + (t * 0.67).sin() * 0.09,
        -0.10 + p.y * 0.20 + search * 0.19,
        1. + level * 0.10,
        t * 0.17,
        (work * 0.42 + level * 0.8).min(1.),
    ]
}
pub(crate) struct Geometry {
    program: glow::Program,
    vao: glow::VertexArray,
    buffer: glow::Buffer,
    opaque: i32,
    total: i32,
}

impl Geometry {
    pub(crate) fn new(gl: &glow::Context) -> Result<Self, String> {
        let count = u32::from_le_bytes(MESH[0..4].try_into().unwrap()) as usize;
        assert_eq!(MESH.len(), 4 + count * 74);
        let mut opaque = Vec::new();
        let mut glass = Vec::new();
        for triangle in MESH[4..].chunks_exact(74) {
            let material = triangle[0];
            let rotor = triangle[1];
            let output = if material == 3 {
                &mut glass
            } else {
                &mut opaque
            };
            for vertex in triangle[2..].chunks_exact(24) {
                output.extend_from_slice(vertex);
                output.extend_from_slice(&f32::from(material).to_le_bytes());
                output.extend_from_slice(&f32::from(rotor).to_le_bytes());
            }
        }
        let opaque_count = (opaque.len() / 32) as i32;
        opaque.extend(glass);
        let total = (opaque.len() / 32) as i32;
        unsafe {
            let program = gl.create_program()?;
            for (kind, source) in [
                (glow::VERTEX_SHADER, include_str!("reactor.vert")),
                (glow::FRAGMENT_SHADER, include_str!("reactor.frag")),
            ] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    let error = gl.get_shader_info_log(shader);
                    gl.delete_shader(shader);
                    gl.delete_program(program);
                    return Err(error);
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                let error = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(error);
            }
            let vao = gl.create_vertex_array()?;
            let buffer = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &opaque, glow::STATIC_DRAW);
            for (index, size, offset) in [(0, 3, 0), (1, 3, 12), (2, 2, 24)] {
                gl.enable_vertex_attrib_array(index);
                gl.vertex_attrib_pointer_f32(index, size, glow::FLOAT, false, 32, offset);
            }
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            Ok(Self {
                program,
                vao,
                buffer,
                opaque: opaque_count,
                total,
            })
        }
    }

    pub(crate) fn draw(&self, gl: &glow::Context, pose: [f32; 7], level: f32, hand: [f32; 4]) {
        let [_, _, yaw, pitch, scale, spin, energy] = pose;
        unsafe {
            gl.depth_mask(true);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.use_program(Some(self.program));
            gl.uniform_4_f32_slice(
                gl.get_uniform_location(self.program, "hand").as_ref(),
                &hand,
            );
            gl.uniform_4_f32(
                gl.get_uniform_location(self.program, "pose").as_ref(),
                yaw,
                pitch,
                yaw * 0.16,
                spin,
            );
            gl.uniform_1_f32(
                gl.get_uniform_location(self.program, "scale").as_ref(),
                scale,
            );
            gl.uniform_1_f32(
                gl.get_uniform_location(self.program, "energy").as_ref(),
                energy.max(level),
            );
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, self.opaque);
            gl.depth_mask(false);
            gl.draw_arrays(glow::TRIANGLES, self.opaque, self.total - self.opaque);
            gl.depth_mask(true);
            gl.disable(glow::DEPTH_TEST);
            gl.bind_vertex_array(None);
        }
    }

    pub(crate) fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_buffer(self.buffer);
            gl.delete_vertex_array(self.vao);
            gl.delete_program(self.program);
        }
    }
}

pub struct Reactor {
    geometry: Option<Arc<Geometry>>,
    pointer: Vec2,
}

impl Reactor {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let geometry = cc
            .gl
            .as_ref()
            .and_then(|gl| Geometry::new(gl).ok())
            .map(Arc::new);
        Self {
            geometry,
            pointer: Vec2::ZERO,
        }
    }

    pub fn show_pose(
        &mut self,
        ui: &mut egui::Ui,
        size: f32,
        working: bool,
        level: f32,
        manual: Option<crate::hands::Pose>,
    ) {
        let (space, _) = ui.allocate_exact_size(Vec2::splat(size + 20.0), egui::Sense::hover());
        let Some(geometry) = self.geometry.clone() else {
            ui.painter().text(
                space.center(),
                egui::Align2::CENTER_CENTER,
                "Reactor unavailable",
                egui::FontId::proportional(11.0),
                egui::Color32::WHITE,
            );
            return;
        };
        let center = space.center();
        let (time, pointer, dt) =
            ui.input(|input| (input.time, input.pointer.hover_pos(), input.stable_dt));
        let target = pointer.map_or(Vec2::ZERO, |position| {
            let relative = (position - center) / 420.0;
            Vec2::new(relative.x.clamp(-1.0, 1.0), relative.y.clamp(-1.0, 1.0))
        });
        self.pointer += (target - self.pointer) * (dt * 5.0).min(1.0);
        let work = ui
            .ctx()
            .animate_bool(egui::Id::new("reactor working"), working);
        let mut pose = pose(time, self.pointer, work, level);
        if manual.is_some() {
            pose[..4].fill(0.);
            pose[4] = 1.032;
        }
        let center = center + Vec2::new(pose[0], pose[1]) * (size / 122.0);
        let rect = egui::Rect::from_center_size(center, Vec2::splat(size + 10.0));
        ui.painter().add(egui::PaintCallback {
            rect,
            callback: Arc::new(CallbackFn::new(move |_info, painter| {
                geometry.draw(
                    painter.gl(),
                    pose,
                    level,
                    manual.unwrap_or_default().rotation.0,
                );
            })),
        });
    }

    pub fn destroy(&self, gl: &glow::Context) {
        if let Some(geometry) = &self.geometry {
            geometry.destroy(gl);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactor_motion_reacts_to_work_and_audio() {
        let idle = pose(2.0, Vec2::ZERO, 0.0, 0.0);
        let working = pose(2.0, Vec2::ZERO, 1.0, 0.0);
        let later = pose(3.0, Vec2::ZERO, 1.0, 0.0);
        let speaking = pose(2.0, Vec2::ZERO, 0.0, 0.8);
        assert_ne!(idle[2], working[2]);
        assert_ne!(working[5], later[5]);
        assert!(speaking[4] > idle[4] && speaking[6] > idle[6]);
    }
}
