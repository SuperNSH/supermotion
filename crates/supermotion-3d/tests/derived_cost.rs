use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use supermotion_3d::{Assets, ModelPart, Result, Texture, parse_scene};

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const SIDE: u32 = 256;

struct Cached {
    image: Arc<Texture>,
    derived: HashMap<[u8; 32], Arc<Texture>>,
}

impl Assets for Cached {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Ok(self.image.clone())
    }

    fn derived_texture(&mut self, key: [u8; 32], build: &mut dyn FnMut() -> Result<Texture>) -> Result<Arc<Texture>> {
        if let Some(texture) = self.derived.get(&key) {
            return Ok(texture.clone());
        }
        let texture = Arc::new(build()?);
        self.derived.insert(key, texture.clone());
        Ok(texture)
    }
}

fn parse_cost(object: &str) -> Result<(usize, usize)> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,3],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"objects":[{{"kind":"mesh","component":"Mesh","geometry":"plane","args":[2,2],{object}}}]}}"#
    );
    let pixels = vec![128; (SIDE * SIDE * 4) as usize];
    let image = Arc::new(Texture::from_srgb_rgba8(SIDE, SIDE, &pixels)?);
    let mut assets = Cached { image, derived: HashMap::new() };
    parse_scene(&json, &mut assets)?;
    let (allocations, bytes) = (ALLOCATIONS.load(Ordering::Relaxed), BYTES.load(Ordering::Relaxed));
    parse_scene(&json, &mut assets)?;
    Ok((ALLOCATIONS.load(Ordering::Relaxed) - allocations, BYTES.load(Ordering::Relaxed) - bytes))
}

#[test]
fn a_later_frame_neither_copies_nor_walks_the_texels_of_a_bump_map_or_a_decal() -> Result<()> {
    for object in [
        r#""material":{"bumpMap":"big.png"}"#,
        r#""material":{},"decals":[{"map":"big.png","matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"size":[1,1,1]}]"#,
    ] {
        let (allocations, bytes) = parse_cost(object)?;
        assert!(allocations < 1000, "{object}: {allocations} allocations");
        assert!(bytes < (SIDE * SIDE * 4) as usize, "{object}: {bytes} bytes");
    }
    Ok(())
}
