use std::sync::{Arc, OnceLock};

use supermotion_3d::gpu::GpuRenderer;
use supermotion_3d::{Image, Result, Scene, render};

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub renderer: Arc<GpuRenderer>,
}

pub fn gpu() -> Option<&'static Gpu> {
    static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
    GPU.get_or_init(|| {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok();
        let Some(adapter) = adapter else {
            if cfg!(target_os = "macos") {
                panic!("a Mac has a Metal adapter");
            }
            eprintln!("skipped: no GPU adapter on this machine");
            return None;
        };
        let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        let descriptor = wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&descriptor)).expect("a device");
        let renderer = Arc::new(GpuRenderer::new(&device, &queue).expect("a renderer"));
        Some(Gpu { device, queue, renderer })
    })
    .as_ref()
}

impl Gpu {
    pub fn paint(&self, scene: &Scene, size: (u32, u32)) -> Result<Image> {
        self.renderer.encode_and_submit(scene, size.0, size.1)?.read(&self.device, &self.queue)
    }

    pub fn paint_one_and_four(&self, scene: &Scene, size: (u32, u32)) -> Result<Image> {
        let one = self.paint(scene, size)?;
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4).map(|_| scope.spawn(|| self.paint(scene, size))).collect();
            for thread in threads {
                let image = thread.join().expect("a thread")?;
                assert!(image.rgba == one.rgba, "four GPU threads paint the bytes one does");
            }
            Ok(one)
        })
    }
}

pub fn cpu_one_and_four(scene: &Scene, size: (u32, u32)) -> Result<Image> {
    let one = render(scene, size.0, size.1, 1)?;
    let four = render(scene, size.0, size.1, 4)?;
    assert!(one.rgba == four.rgba, "four CPU workers paint the bytes one does");
    Ok(one)
}

pub fn both(scene: &Scene, size: (u32, u32)) -> Result<Vec<(&'static str, Image)>> {
    let mut images = vec![("cpu", cpu_one_and_four(scene, size)?)];
    if let Some(gpu) = gpu() {
        images.push(("gpu", gpu.paint_one_and_four(scene, size)?));
    }
    Ok(images)
}

pub fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2], image.rgba[i + 3]]
}

pub fn psnr(a: &Image, b: &Image) -> f64 {
    let squared: f64 = a.rgba.iter().zip(&b.rgba).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum();
    let mse = squared / a.rgba.len() as f64;
    if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
}

pub fn assert_alike(images: &[(&str, Image)], what: &str, least_db: f64) {
    for pair in images.windows(2) {
        let db = psnr(&pair[0].1, &pair[1].1);
        eprintln!("{what}: {db:.2} dB");
        assert!(db >= least_db, "{what}: {} and {} differ, {db:.2} dB", pair[0].0, pair[1].0);
    }
}
