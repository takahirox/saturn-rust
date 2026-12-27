//! The browser's display: a WebGPU canvas that a Worker owns.
use super::{Compositor, Filter, Screen, probe};
use crate::wasm::VideoRenderer;
use wasm_bindgen::prelude::*;

/// Scenes composed on both sides before the device is trusted.
const PROBE_SCENES: u64 = 8;
/// The longest the device may take to compose a picture of the largest
/// size at the rate it composes those scenes, in milliseconds: fields
/// arrive every 16.7. The scenes show more screens at once than a game
/// does. A slower device would fall behind, and the player never changes
/// renderer for the load it meets later.
const SLOWEST_FIELD: f64 = 12.0;

fn error(message: impl ToString) -> JsValue {
    JsValue::from_str(&message.to_string())
}

#[wasm_bindgen]
pub struct VideoDisplay {
    compositor: Compositor,
    screen: Screen,
    surface: wgpu::Surface<'static>,
    format: wgpu::TextureFormat,
    configured: (u32, u32),
    filter: Filter,
    output: (u32, u32),
    limit: u32,
    pace: f64,
    /// Whether the frame is the renderer's: false until its first field
    /// is composed, while the frame is still a probe scene's or belongs
    /// to a renderer that was set aside.
    composed: bool,
    /// The row parity of a composed field that was not presented yet.
    undeveloped: Option<Option<usize>>,
    /// A diagnostic: report a device that never finishes.
    stalled: bool,
}

#[wasm_bindgen]
impl VideoDisplay {
    /// A display on `canvas`, once the device composed the probe scenes
    /// exactly as the software renderer does; the reason otherwise.
    pub async fn create(canvas: web_sys::OffscreenCanvas) -> Result<VideoDisplay, JsValue> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::OffscreenCanvas(canvas))
            .map_err(error)?;
        let mut compositor = Compositor::new(&instance, Some(&surface))
            .await
            .map_err(error)?;
        if compositor.software_adapter() {
            return Err(error("Only a software graphics adapter is available"));
        }
        let format = compositor
            .surface_format(&surface)
            .ok_or_else(|| error("The canvas has no plain 8-bit format"))?;
        probe::verify(&mut compositor, 0..PROBE_SCENES)
            .await
            .map_err(error)?;
        let pace = probe::pace(&mut compositor, 0..PROBE_SCENES, 4, js_sys::Date::now)
            .await
            .map_err(error)?;
        if pace > SLOWEST_FIELD {
            return Err(error(format!(
                "The graphics adapter takes {pace:.1} ms to compose a full picture"
            )));
        }
        Ok(Self {
            pace,
            composed: false,
            undeveloped: None,
            stalled: false,
            screen: Screen::new(&compositor),
            limit: compositor.device().limits().max_texture_dimension_2d,
            compositor,
            surface,
            format,
            configured: (0, 0),
            filter: Filter::Clean,
            output: (0, 0),
        })
    }

    /// Whether `read` gives a frame of `renderer`: the display composed a
    /// field of it since it took over, since another renderer had it, and
    /// since the renderer was reset or restored.
    pub fn composed(&self, renderer: &VideoRenderer) -> bool {
        self.composed && renderer.inner.capture_started()
    }

    /// Fields the device has yet to finish. More than a few, field after
    /// field, is a device that cannot keep up.
    pub fn backlog(&self) -> u32 {
        if self.stalled {
            return u32::MAX;
        }
        self.compositor.backlog().min(u64::from(u32::MAX)) as u32
    }

    /// Milliseconds the device took for a full picture of the probe scenes.
    pub fn pace(&self) -> f64 {
        self.pace
    }

    /// Whether the device reported an error or was lost. Nothing drawn
    /// since may have reached the screen.
    pub fn failed(&self) -> bool {
        self.compositor.failed()
    }

    pub fn error(&self) -> Option<String> {
        self.compositor.error()
    }

    /// Compose the fields `renderer` completed since the last call. If
    /// the last one is `presented`, develop it as `Renderer::presentation`
    /// does, which sees presented fields only: the slot to `show`, or -1
    /// if no field was left to develop.
    pub fn field(&mut self, renderer: &mut VideoRenderer, presented: bool) -> i32 {
        while let Some(field) = renderer.inner.take_captured_field() {
            // A field without a frame leaves the one before it, which may
            // be another renderer's.
            if self.compositor.compose(&field) {
                self.undeveloped = Some(field.fresh);
                self.composed = true;
            }
        }
        if !presented {
            return -1;
        }
        let Some(fresh) = self.undeveloped.take() else {
            return -1;
        };
        self.screen
            .develop(&self.compositor, fresh, renderer.inner.frames())
            .map_or(-1, |slot| slot as i32)
    }

    /// The display filter by its name in the player, and the size of the
    /// canvas on the screen in physical pixels for the filters that use it.
    pub fn set_filter(&mut self, name: &str, width: u32, height: u32) {
        self.filter = match name {
            "composite" => Filter::Television([0.44, 0.72, 0.13, 0.028]),
            "s-video" => Filter::Television([0.19, 0.30, 0.12, 0.030]),
            "rgb" => Filter::Television([0.04, 0.04, 0.11, 0.044]),
            _ => Filter::Clean,
        };
        self.output = (width, height);
    }

    /// Put the developed frame in `slot` on the canvas.
    pub fn show(&mut self, slot: u32) -> bool {
        // A slot developed before the picture changed size holds nothing.
        if !self.screen.holds(slot as usize) {
            return false;
        }
        let Some(frame) = self.screen.size() else {
            return false;
        };
        let size = match self.filter {
            Filter::Television(_) if self.output.0 != 0 && self.output.1 != 0 => self.output,
            _ => (frame.0 as u32, frame.1 as u32),
        };
        let size = (size.0.min(self.limit), size.1.min(self.limit));
        let filter = if size == (frame.0 as u32, frame.1 as u32) && self.output.0 == 0 {
            Filter::Clean
        } else {
            self.filter
        };
        if self.configured != size {
            self.surface.configure(
                self.compositor.device(),
                &wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    format: self.format,
                    width: size.0,
                    height: size.1,
                    present_mode: wgpu::PresentMode::Fifo,
                    desired_maximum_frame_latency: 2,
                    alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                    view_formats: Vec::new(),
                    color_space: Default::default(),
                },
            );
            self.configured = size;
        }
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            _ => return false,
        };
        let view = texture.texture.create_view(&Default::default());
        let shown = self.screen.show(
            &self.compositor,
            slot as usize,
            &view,
            self.format,
            size,
            filter,
        );
        self.compositor.queue().present(texture);
        shown
    }

    /// Destroy the device, as a lost adapter would: a diagnostic for the
    /// path back to the software renderer.
    pub fn fault(&self) {
        self.compositor.device().destroy();
    }

    /// Report a backlog from now on, as a device that cannot keep up
    /// would: a diagnostic for the same path.
    pub fn stall(&mut self) {
        self.stalled = true;
    }

    /// Present the next field without the one before as its reference:
    /// after another renderer took this display.
    pub fn forget(&mut self) {
        self.screen.forget();
        self.composed = false;
        self.undeveloped = None;
    }

    /// A promise of the developed frame in `slot` as RGBA dots: the
    /// picture `show` draws with the clean filter.
    pub fn read_developed(&self, slot: u32) -> js_sys::Promise {
        let frame = self
            .screen
            .developed(slot as usize)
            .zip(self.screen.size())
            .map(|(texture, size)| self.compositor.read_texture(texture, size));
        wasm_bindgen_futures::future_to_promise(async move {
            frame
                .ok_or_else(|| error("No developed frame"))?
                .await
                .map(|pixels| js_sys::Uint8Array::from(&pixels[..]).into())
                .map_err(error)
        })
    }

    /// A promise of the last composed frame's RGBA dots, for
    /// `VideoRenderer.adopt_frame`.
    pub fn read(&self) -> js_sys::Promise {
        let frame = self.compositor.read();
        wasm_bindgen_futures::future_to_promise(async move {
            frame
                .await
                .map(|pixels| js_sys::Uint8Array::from(&pixels[..]).into())
                .map_err(error)
        })
    }
}
