//! Opening the window with the right graphics driver.

use eframe::{
    NativeOptions,
    egui::{IconData, Vec2, ViewportBuilder, vec2},
    egui_wgpu::{WgpuSetup, WgpuSetupCreateNew},
    wgpu,
};
use std::sync::Arc;

pub fn options() -> NativeOptions {
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.native_adapter_selector = Some(Arc::new(|cards, surface| {
        cards
            .iter()
            .filter(|card| surface.is_none_or(|s| card.is_surface_supported(s)))
            .min_by_key(|card| rank(&card.get_info()))
            .cloned()
            .ok_or_else(|| "No graphics card can show this window".to_owned())
    }));
    NativeOptions {
        viewport: window(),
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: WgpuSetup::CreateNew(setup),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub const SIZE: Vec2 = vec2(1280.0, 860.0);

/// How every window begins.
pub fn window() -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title("Manga Reader")
        .with_icon(icon())
        .with_inner_size(SIZE)
        .with_min_inner_size(vec2(720.0, 520.0))
        .with_drag_and_drop(true)
}

fn icon() -> IconData {
    let picture = image::load_from_memory(include_bytes!("../../icons/icon.png"))
        .expect("the icon is a picture")
        .into_rgba8();
    IconData {
        width: picture.width(),
        height: picture.height(),
        rgba: picture.into_raw(),
    }
}

/// A real card first, and DirectX before Vulkan: NVIDIA's Vulkan driver can hang while a window is
/// being resized.
fn rank(card: &wgpu::AdapterInfo) -> (u8, u8) {
    let kind = match card.device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu | wgpu::DeviceType::Other => 2,
        wgpu::DeviceType::Cpu => 3,
    };
    let driver = match card.backend {
        wgpu::Backend::Dx12 | wgpu::Backend::Metal => 0,
        wgpu::Backend::Vulkan => 1,
        _ => 2,
    };
    (kind, driver)
}
