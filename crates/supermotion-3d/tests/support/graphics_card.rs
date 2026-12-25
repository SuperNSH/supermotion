use std::sync::OnceLock;

// why: Dx12's software adapter hangs, and Mesa's crashes, when test threads open and drop devices concurrently.
pub fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    static SHARED: OnceLock<Option<(wgpu::Device, wgpu::Queue)>> = OnceLock::new();
    SHARED.get_or_init(open_device).clone()
}

pub fn open_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let adapter = adapter()?;
    let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
    let descriptor = wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() };
    Some(pollster::block_on(adapter.request_device(&descriptor)).expect("the adapter opens a device"))
}

pub fn adapter() -> Option<wgpu::Adapter> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let found = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()));
    let required =
        cfg!(target_os = "macos") || std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
    assert!(found.is_ok() || !required, "this test must run on a graphics card, and none was found: {found:?}");
    if found.is_err() {
        eprintln!("skipped: no GPU adapter on this machine");
    }
    found.ok()
}
