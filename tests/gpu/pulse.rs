use super::*;
use crate::pulse::{Rect, Sample};
use std::{fs, path::Path, sync::mpsc};

const SIZE: (u32, u32) = (576, 320);
const STRIDE: u32 = SIZE.0 * 4; // This fixture width gives a 256-byte-aligned row.
const WINDOW: Rect = Rect {
    x: 114,
    y: 56,
    width: 350,
    height: 200,
};

// Read back the same render pass that is presented on a Wayland surface.
fn capture(gpu: &Gpu, samples: [Option<Sample>; 2]) -> Vec<u8> {
    let extent = wgpu::Extent3d {
        width: SIZE.0,
        height: SIZE.1,
        depth_or_array_layers: 1,
    };
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("focus pulse test"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    gpu.render_frame(
        &texture.create_view(&Default::default()),
        format,
        SIZE,
        1,
        samples,
        false,
    );
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("focus pulse readback"),
        size: u64::from(STRIDE) * u64::from(SIZE.1),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(STRIDE),
                rows_per_image: None,
            },
        },
        extent,
    );
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = mpsc::channel();
    let slice = staging.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        tx.send(result).unwrap();
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    rx.recv().unwrap().unwrap();
    let bytes = slice.get_mapped_range().to_vec();
    staging.unmap();
    bytes
}

fn save_png(path: &Path, pixels: &[u8]) {
    let native: Vec<_> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]]).to_ne_bytes())
        .collect();
    let surface = cairo::ImageSurface::create_for_data(
        native,
        cairo::Format::ARgb32,
        SIZE.0 as i32,
        SIZE.1 as i32,
        STRIDE as i32,
    )
    .unwrap();
    surface
        .write_to_png(&mut fs::File::create(path).unwrap())
        .unwrap();
}

fn alpha_at(pixels: &[u8], x: u32, y: u32) -> u8 {
    pixels[(y * STRIDE + x * 4 + 3) as usize]
}

#[test]
fn focus_wave_lights_the_window_then_expands_outward() {
    let gpu = match Gpu::new() {
        Ok(gpu) => gpu,
        Err(e) if std::env::var("GLANCE_TEST_GPU").as_deref() != Ok("1") => {
            eprintln!("Skipping offscreen focus-pulse test: {e}");
            return;
        }
        Err(e) => panic!("Could not create the required GPU test device: {e}"),
    };
    let screenshot_dir = std::env::var_os("GLANCE_SCREENSHOT_DIR");
    if let Some(path) = &screenshot_dir {
        fs::create_dir_all(path).unwrap();
    }

    // At 40 ms the brightest contour is on the window. At 180 ms a
    // detectable blue wave must have traveled into the area to its left.
    for millis in (0..=300).step_by(20) {
        if screenshot_dir.is_none() && !matches!(millis, 40 | 180 | 300) {
            continue;
        }
        let sample = Sample {
            rect: WINDOW,
            age: millis as f32 / 300.0,
            gain: 1.0,
        };
        let pixels = capture(&gpu, [None, (millis < 300).then_some(sample)]);
        assert_eq!(
            alpha_at(&pixels, 290, 150),
            0,
            "keep the window interior clear"
        );
        if millis == 40 {
            let border = (108..120).map(|x| alpha_at(&pixels, x, 150)).max().unwrap();
            assert!(border > 60, "the left edge should glow at onset");
            assert!(alpha_at(&pixels, 45, 150) < 4);
        } else if millis == 180 {
            let outer = (1..99).map(|x| alpha_at(&pixels, x, 150)).max().unwrap();
            assert!(outer > 8, "the wave should travel away from the edge");
        } else if millis == 300 {
            assert!(pixels.iter().all(|&v| v == 0), "clear at the end");
        }
        if let Some(dir) = &screenshot_dir {
            save_png(
                &Path::new(dir).join(format!("focus-pulse-{millis:03}ms.png")),
                &pixels,
            );
        }
    }

    // During a same-output interruption both windows must contribute in one frame.
    let tail = Sample {
        rect: WINDOW,
        age: 0.13,
        gain: 0.5,
    };
    let active = Sample {
        rect: Rect {
            x: 16,
            y: 60,
            width: 72,
            height: 120,
        },
        age: 0.13,
        gain: 1.0,
    };
    let interrupted = capture(&gpu, [Some(tail), Some(active)]);
    let retiring = alpha_at(&interrupted, 114, 150);
    let newly_focused = alpha_at(&interrupted, 16, 150);
    assert!(retiring > 80 && newly_focused > retiring + 60);
}
