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
        }
    }

    pub(super) fn len(&self) -> usize {
        self.particles.len()
    }

    pub(super) fn particle(&self, id: usize) -> (SoftBodyHandle, u32) {
        self.particles[id]
    }

    pub(super) fn source(&self, id: usize) -> usize {
        self.sources[id - self.original] as usize
    }

    fn ids(&self, handle: SoftBodyHandle) -> Vec<u32> {
        let mut ids: Vec<(u32, u32)> = (0..)
            .zip(&self.particles)
            .filter(|(_, (held, _))| *held == handle)
            .map(|(id, &(_, local))| (local, id))
            .collect();
        ids.sort_unstable();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    pub(super) fn torn(&mut self, event: &SoftBodyTearEvent, world: &PhysicsWorld) -> Option<Crack> {
        let mut ids = self.ids(event.soft_body);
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

    pub(super) fn surface(&self, world: &PhysicsWorld) -> Vec<[u32; 3]> {
        let mut faces = Vec::new();
        for &handle in &self.handles {
            let Some(body) = world.soft_bodies.get(handle) else { continue };
            let ids = self.ids(handle);
            faces.extend(body.boundary().iter().map(|face| face.map(|corner| ids[corner as usize])));
        }
        faces
    }
}
