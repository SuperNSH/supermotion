use rapier3d::{
    dynamics::{SoftBodyHandle, SoftBodyTearEvent},
    math::Vector,
    pipeline::PhysicsWorld,
};

pub(super) struct Pieces {
    pub(super) handles: Vec<SoftBodyHandle>,
    particles: Vec<(SoftBodyHandle, u32)>,
    sources: Vec<u32>,
    original: usize,
    ids_by_handle: Vec<Vec<u32>>,
    cached_surface: Option<Vec<[u32; 3]>>,
}

pub(super) struct Crack {
    pub(super) strength: f32,
    pub(super) position: Vector,
}

impl Pieces {
    pub(super) fn new(handle: SoftBodyHandle, particles: usize) -> Self {
        Self {
            handles: vec![handle],
            particles: (0..particles as u32).map(|particle| (handle, particle)).collect(),
            sources: Vec::new(),
            original: particles,
            ids_by_handle: vec![(0..particles as u32).collect()],
            cached_surface: None,
        }
    }

    pub(super) fn particles(&self) -> &[(SoftBodyHandle, u32)] {
        &self.particles
    }

    pub(super) fn particle(&self, id: usize) -> (SoftBodyHandle, u32) {
        self.particles[id]
    }

    pub(super) fn source(&self, id: usize) -> usize {
        self.sources[id - self.original] as usize
    }

    fn rebuild_ids(&mut self) {
        let mut grouped: Vec<Vec<(u32, u32)>> = vec![Vec::new(); self.handles.len()];
        for (id, &(held, local)) in self.particles.iter().enumerate() {
            if let Some(slot) = self.handles.iter().position(|&handle| handle == held) {
                grouped[slot].push((local, id as u32));
            }
        }
        self.ids_by_handle = grouped
            .into_iter()
            .map(|mut pairs| {
                pairs.sort_unstable();
                pairs.into_iter().map(|(_, id)| id).collect()
            })
            .collect();
    }

    pub(super) fn torn(&mut self, event: &SoftBodyTearEvent, world: &PhysicsWorld) -> Option<Crack> {
        let mut ids = self
            .handles
            .iter()
            .position(|&handle| handle == event.soft_body)
            .map(|slot| self.ids_by_handle[slot].clone())
            .unwrap_or_default();
        for &(copy, source) in &event.split_particles {
            debug_assert_eq!(copy as usize, ids.len());
            ids.push(self.particles.len() as u32);
            self.sources.push(ids[source as usize]);
            self.particles.push((event.soft_body, copy));
        }
        for &id in &ids {
            let particle = &mut self.particles[id as usize];
            if let Some(moved) = event.particle_destination(particle.1) {
                *particle = moved;
            }
        }
        self.handles.extend(event.pieces.iter().skip(1).map(|piece| piece.soft_body));
        self.rebuild_ids();
        self.cached_surface = None;
        let split = event.split_particles.len();
        let mut crack = Crack { strength: 0.0, position: Vector::ZERO };
        for &id in ids.iter().rev().take(split) {
            let (handle, local) = self.particles[id as usize];
            let body = world.soft_bodies.get(handle)?;
            crack.strength = crack.strength.max(body.particle_velocity(local as usize).length());
            crack.position += body.particle_position(local as usize) / split as f32;
        }
        (split > 0).then_some(crack)
    }

    pub(super) fn surface(&mut self, world: &PhysicsWorld, flip_winding: bool) -> &[[u32; 3]] {
        if self.cached_surface.is_none() {
            let mut faces = Vec::new();
            for (&handle, ids) in self.handles.iter().zip(&self.ids_by_handle) {
                let Some(body) = world.soft_bodies.get(handle) else { continue };
                let boundary = body.boundary();
                faces.reserve(boundary.len());
                if flip_winding {
                    faces.extend(boundary.iter().map(|&[a, b, c]| [ids[a as usize], ids[c as usize], ids[b as usize]]));
                } else {
                    faces.extend(boundary.iter().map(|face| face.map(|corner| ids[corner as usize])));
                }
            }
            self.cached_surface = Some(faces);
        }
        self.cached_surface.as_deref().unwrap_or(&[])
    }
}
