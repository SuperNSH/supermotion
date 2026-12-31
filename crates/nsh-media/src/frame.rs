use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

use crate::{FrameSize, MediaError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLayout {
    Rgba,
    Nv12,
    Yuv420p,
}

impl FrameLayout {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rgba => "rgba",
            Self::Nv12 => "nv12",
            Self::Yuv420p => "yuv420p",
        }
    }

    pub fn is_4_2_0(self) -> bool {
        matches!(self, Self::Nv12 | Self::Yuv420p)
    }

    fn byte_len(self, size: FrameSize) -> usize {
        match self {
            Self::Rgba => size.rgba_len(),
            Self::Nv12 | Self::Yuv420p => size.pixel_count() * 3 / 2,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct BufferPool {
    idle: Arc<Mutex<PoolState>>,
}

#[derive(Debug, Default)]
struct PoolState {
    buffers: Vec<Vec<u8>>,
    bytes: usize,
}

const MAX_POOL_IDLE_BUFFERS: usize = 64;
const MAX_POOL_IDLE_BYTES: usize = 256 << 20;

impl BufferPool {
    pub fn take(&self, len: usize) -> Vec<u8> {
        let mut idle = self.lock();
        let fits = idle
            .buffers
            .iter()
            .position(|buffer| buffer.len() == len)
            .or_else(|| idle.buffers.iter().position(|buffer| buffer.capacity() >= len));
        let Some(index) = fits else {
            drop(idle);
            return vec![0; len];
        };
        let mut buffer = idle.buffers.swap_remove(index);
        idle.bytes = idle.bytes.saturating_sub(buffer.capacity());
        drop(idle);
        buffer.resize(len, 0);
        buffer
    }

    pub fn give(&self, buffer: Vec<u8>) {
        let cap = buffer.capacity();
        if cap == 0 || cap > MAX_POOL_IDLE_BYTES {
            return;
        }
        let mut idle = self.lock();
        if idle.buffers.len() < MAX_POOL_IDLE_BUFFERS && idle.bytes.saturating_add(cap) <= MAX_POOL_IDLE_BYTES {
            idle.bytes += cap;
            idle.buffers.push(buffer);
        }
    }

    fn lock(&self) -> MutexGuard<'_, PoolState> {
        self.idle.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

struct Pixels {
    data: Vec<u8>,
    pool: Option<BufferPool>,
}

impl Drop for Pixels {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take()
            && self.data.capacity() > 0
        {
            pool.give(std::mem::take(&mut self.data));
        }
    }
}

type FrameRead = Box<dyn FnOnce(&mut [u8]) -> Result<(), String> + Send>;

struct UnreadPixels {
    len: usize,
    pool: BufferPool,
    read: Mutex<Option<FrameRead>>,
    pixels: OnceLock<Result<Pixels, String>>,
}

impl UnreadPixels {
    fn bytes(&self) -> Result<&[u8], &str> {
        let pixels = self.pixels.get_or_init(|| {
            let read = self.read.lock().unwrap_or_else(PoisonError::into_inner).take();
            let read = read.ok_or("reading the frame panicked before")?;
            let mut pixels = Pixels { data: self.pool.take(self.len), pool: Some(self.pool.clone()) };
            read(&mut pixels.data)?;
            Ok(pixels)
        });
        pixels.as_ref().map(|pixels| pixels.data.as_slice()).map_err(String::as_str)
    }
}

enum FrameBacking {
    Bytes(Pixels),
    Unread(UnreadPixels),
    #[cfg(target_os = "macos")]
    ApplePixelBuffer {
        buffer: crate::apple::ApplePixelBuffer,
        bytes: OnceLock<Vec<u8>>,
    },
    #[cfg(target_os = "linux")]
    NvencBuffer {
        buffer: crate::nvenc_direct::NvencPixelBuffer,
        bytes: OnceLock<Vec<u8>>,
    },
}

#[derive(Clone)]
pub struct Frame {
    size: FrameSize,
    layout: FrameLayout,
    pixels: Arc<FrameBacking>,
}

impl Frame {
    pub fn new(size: FrameSize, data: Vec<u8>) -> Result<Self, MediaError> {
        Self::wrap(size, FrameLayout::Rgba, data, None)
    }

    pub fn nv12(size: FrameSize, data: Vec<u8>) -> Result<Self, MediaError> {
        Self::wrap(size, FrameLayout::Nv12, data, None)
    }

    pub fn pooled(size: FrameSize, layout: FrameLayout, data: Vec<u8>, pool: &BufferPool) -> Result<Self, MediaError> {
        Self::wrap(size, layout, data, Some(pool.clone()))
    }

    pub fn unread(
        size: FrameSize,
        layout: FrameLayout,
        pool: &BufferPool,
        read: impl FnOnce(&mut [u8]) -> Result<(), String> + Send + 'static,
    ) -> Result<Self, MediaError> {
        check_even(size, layout)?;
        let unread = UnreadPixels {
            len: layout.byte_len(size),
            pool: pool.clone(),
            read: Mutex::new(Some(Box::new(read))),
            pixels: OnceLock::new(),
        };
        Ok(Self { size, layout, pixels: Arc::new(FrameBacking::Unread(unread)) })
    }

    pub fn is_unread(&self) -> bool {
        matches!(&*self.pixels, FrameBacking::Unread(unread) if unread.pixels.get().is_none())
    }

    pub fn finish_read(&self) -> Result<(), &str> {
        match &*self.pixels {
            FrameBacking::Unread(unread) => unread.bytes().map(|_| ()),
            _ => Ok(()),
        }
    }

    pub fn filled(size: FrameSize, rgba: [u8; 4]) -> Self {
        let mut data = vec![0; size.rgba_len()];
        for pixel in data.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&rgba);
        }
        Self { size, layout: FrameLayout::Rgba, pixels: Arc::new(FrameBacking::Bytes(Pixels { data, pool: None })) }
    }

    #[cfg(target_os = "macos")]
    pub fn from_apple_pixel_buffer(buffer: crate::apple::ApplePixelBuffer) -> Self {
        let size = buffer.size();
        let layout = if buffer.is_420v() { FrameLayout::Nv12 } else { FrameLayout::Rgba };
        Self { size, layout, pixels: Arc::new(FrameBacking::ApplePixelBuffer { buffer, bytes: OnceLock::new() }) }
    }

    #[cfg(target_os = "macos")]
    pub fn apple_pixel_buffer(&self) -> Option<&crate::apple::ApplePixelBuffer> {
        match &*self.pixels {
            FrameBacking::ApplePixelBuffer { buffer, .. } => Some(buffer),
            FrameBacking::Bytes(_) | FrameBacking::Unread(_) => None,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn from_nvenc_buffer(buffer: crate::nvenc_direct::NvencPixelBuffer) -> Self {
        let size = buffer.size();
        Self {
            size,
            layout: FrameLayout::Nv12,
            pixels: Arc::new(FrameBacking::NvencBuffer { buffer, bytes: OnceLock::new() }),
        }
    }

    #[cfg(target_os = "linux")]
    pub fn nvenc_buffer(&self) -> Option<&crate::nvenc_direct::NvencPixelBuffer> {
        match &*self.pixels {
            FrameBacking::NvencBuffer { buffer, .. } => Some(buffer),
            FrameBacking::Bytes(_) | FrameBacking::Unread(_) => None,
        }
    }

    fn wrap(size: FrameSize, layout: FrameLayout, data: Vec<u8>, pool: Option<BufferPool>) -> Result<Self, MediaError> {
        check_even(size, layout)?;
        let expected = layout.byte_len(size);
        if data.len() != expected {
            return Err(MediaError::invalid_frame(format!(
                "frame is {} bytes, expected {expected} for {size}",
                data.len()
            )));
        }
        Ok(Self { size, layout, pixels: Arc::new(FrameBacking::Bytes(Pixels { data, pool })) })
    }

    pub fn size(&self) -> FrameSize {
        self.size
    }

    pub fn layout(&self) -> FrameLayout {
        self.layout
    }

    pub fn data(&self) -> &[u8] {
        match &*self.pixels {
            FrameBacking::Bytes(pixels) => &pixels.data,
            FrameBacking::Unread(unread) => unread.bytes().expect("a failed read is reported by finish_read"),
            #[cfg(target_os = "macos")]
            FrameBacking::ApplePixelBuffer { buffer, bytes } => bytes.get_or_init(|| match self.layout {
                FrameLayout::Nv12 => buffer.nv12_bytes().unwrap_or_else(|_| vec![0; self.byte_len()]),
                FrameLayout::Rgba | FrameLayout::Yuv420p => {
                    buffer.straight_rgba().unwrap_or_else(|_| vec![0; self.size.rgba_len()])
                }
            }),
            #[cfg(target_os = "linux")]
            FrameBacking::NvencBuffer { buffer, bytes } => {
                bytes.get_or_init(|| buffer.nv12_bytes().unwrap_or_else(|_| vec![0; self.byte_len()]))
            }
        }
    }

    pub fn byte_len(&self) -> usize {
        self.layout.byte_len(self.size)
    }

    pub fn into_data(self) -> Vec<u8> {
        match Arc::try_unwrap(self.pixels) {
            Ok(FrameBacking::Bytes(mut pixels)) => std::mem::take(&mut pixels.data),
            Ok(backing) => Self { size: self.size, layout: self.layout, pixels: Arc::new(backing) }.data().to_vec(),
            Err(shared) => Self { size: self.size, layout: self.layout, pixels: shared }.data().to_vec(),
        }
    }
}

fn check_even(size: FrameSize, layout: FrameLayout) -> Result<(), MediaError> {
    if layout.is_4_2_0() && !(size.width.is_multiple_of(2) && size.height.is_multiple_of(2)) {
        return Err(MediaError::invalid_frame(format!(
            "{} needs an even width and height, got {size}",
            layout.as_str()
        )));
    }
    Ok(())
}

impl PartialEq for Frame {
    fn eq(&self, other: &Self) -> bool {
        self.size == other.size && self.layout == other.layout && self.data() == other.data()
    }
}

impl Eq for Frame {}

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("size", &self.size)
            .field("layout", &self.layout)
            .field("bytes", &self.byte_len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_buffer_length() {
        let error = Frame::new(FrameSize::new(2, 2), vec![0; 15]).unwrap_err();
        assert_eq!(error.code(), crate::code::INVALID_FRAME);
    }

    #[test]
    fn filled_frame_has_every_pixel() {
        let frame = Frame::filled(FrameSize::new(2, 1), [1, 2, 3, 4]);
        assert_eq!(frame.data(), &[1, 2, 3, 4, 1, 2, 3, 4]);
    }

    #[test]
    fn nv12_frames_are_three_halves_of_a_byte_a_pixel_and_need_even_sizes() {
        let frame = Frame::nv12(FrameSize::new(4, 2), vec![0; 12]).unwrap();
        assert_eq!(frame.layout(), FrameLayout::Nv12);
        assert_eq!(Frame::nv12(FrameSize::new(3, 2), vec![0; 9]).unwrap_err().code(), crate::code::INVALID_FRAME);
    }

    #[test]
    fn clones_share_one_buffer() {
        let frame = Frame::filled(FrameSize::new(2, 2), [9, 9, 9, 255]);
        let copy = frame.clone();
        assert!(Arc::ptr_eq(&frame.pixels, &copy.pixels));
        assert_eq!(copy, frame);
    }

    #[test]
    fn a_dropped_frame_returns_its_buffer_to_the_pool_once_the_last_clone_is_gone() {
        let pool = BufferPool::default();
        let size = FrameSize::new(2, 2);
        let frame = Frame::pooled(size, FrameLayout::Rgba, pool.take(16), &pool).unwrap();
        let address = frame.data().as_ptr();
        let copy = frame.clone();
        drop(frame);
        let fresh = pool.take(16);
        assert_ne!(fresh.as_ptr(), address, "a live clone keeps the buffer");
        drop(fresh);
        drop(copy);
        let reused = pool.take(16);
        assert_eq!(reused.as_ptr(), address, "the last drop gives the buffer back");
    }

    #[test]
    fn the_pool_hands_out_a_buffer_of_the_asked_length_before_one_it_must_grow() {
        let pool = BufferPool::default();
        let (large, small) = (pool.take(24), pool.take(16));
        let (large_address, small_address) = (large.as_ptr(), small.as_ptr());
        pool.give(large);
        pool.give(small);
        let again = pool.take(24);
        assert_eq!(again.as_ptr(), large_address, "the buffer already 24 bytes long is reused");
        let small_again = pool.take(16);
        assert_eq!(small_again.as_ptr(), small_address);
    }

    #[test]
    fn yuv420p_frames_are_three_halves_of_a_byte_a_pixel_and_need_even_sizes() {
        let size = FrameSize::new(4, 2);
        let frame = Frame::pooled(size, FrameLayout::Yuv420p, vec![0; 12], &BufferPool::default()).unwrap();
        assert_eq!((frame.layout(), frame.byte_len()), (FrameLayout::Yuv420p, 12));
        let odd = Frame::pooled(FrameSize::new(3, 2), FrameLayout::Yuv420p, vec![0; 9], &BufferPool::default());
        assert_eq!(odd.unwrap_err().code(), crate::code::INVALID_FRAME);
    }

    #[test]
    fn an_unread_frame_is_read_once_and_every_clone_shows_its_bytes() {
        let pool = BufferPool::default();
        let reads = Arc::new(Mutex::new(0));
        let count = reads.clone();
        let frame = Frame::unread(FrameSize::new(4, 2), FrameLayout::Yuv420p, &pool, move |out| {
            *count.lock().unwrap() += 1;
            out.copy_from_slice(&[7; 12]);
            Ok(())
        })
        .unwrap();
        let copy = frame.clone();
        assert!(frame.is_unread() && *reads.lock().unwrap() == 0, "making the frame does not read it");
        assert_eq!(frame.finish_read(), Ok(()));
        assert!(!copy.is_unread());
        assert_eq!((frame.data(), copy.data()), (&[7; 12][..], &[7; 12][..]));
        assert_eq!(*reads.lock().unwrap(), 1);
        let address = frame.data().as_ptr();
        drop(frame);
        assert_eq!(copy.into_data(), vec![7; 12]);
        let reused = pool.take(12);
        assert_eq!(reused.as_ptr(), address, "the last clone gives the buffer back");
    }

    #[test]
    fn a_failed_read_is_an_error_for_every_clone_and_gives_its_buffer_back() {
        let pool = BufferPool::default();
        let buffer = pool.take(12);
        let address = buffer.as_ptr();
        pool.give(buffer);
        let size = FrameSize::new(4, 2);
        let frame = Frame::unread(size, FrameLayout::Nv12, &pool, |_| Err("the device is lost".to_owned())).unwrap();
        let copy = frame.clone();
        assert_eq!(frame.finish_read(), Err("the device is lost"));
        assert_eq!(copy.finish_read(), Err("the device is lost"));
        let reused = pool.take(12);
        assert_eq!(reused.as_ptr(), address);
    }

    #[test]
    fn into_data_copies_only_a_shared_buffer() {
        let frame = Frame::filled(FrameSize::new(1, 1), [1, 2, 3, 4]);
        let copy = frame.clone();
        assert_eq!(frame.into_data(), vec![1, 2, 3, 4]);
        assert_eq!(copy.into_data(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn pool_holds_past_sixteen_hd_buffers_and_caps_total_idle_bytes() {
        let pool = BufferPool::default();
        let hd_len = 3 << 20;
        let held: Vec<Vec<u8>> = (0..40).map(|_| Vec::with_capacity(hd_len)).collect();
        let addrs: Vec<*const u8> = held.iter().map(|b| b.as_ptr()).collect();
        for buf in held {
            pool.give(buf);
        }
        assert_eq!(pool.lock().buffers.len(), 40);
        let reused: Vec<Vec<u8>> = (0..40).map(|_| pool.take(1)).collect();
        for buf in &reused {
            assert!(addrs.contains(&buf.as_ptr()), "every 3 MiB buffer within 256 MiB cap is reused");
            assert_eq!(buf.capacity(), hd_len);
        }
        drop(reused);

        let large_pool = BufferPool::default();
        let big_len = 32 << 20;
        for _ in 0..10 {
            large_pool.give(Vec::with_capacity(big_len));
        }
        let state = large_pool.lock();
        assert_eq!(state.buffers.len(), 8);
        assert!(state.bytes <= MAX_POOL_IDLE_BYTES);
    }
}
