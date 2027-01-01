//! Original renderer-domain experiment. Commands own their input bytes; a
//! consumer never consults the producer's current RAM or framebuffer. This
//! domain can drain serially or emit bounded transferable chunks. Production
//! Machine execution keeps the existing renderer unless explicitly enabled.
use super::BusError;
use crate::devices::VDP2;
use crate::timing::{Raster, RasterEvent};
use crate::vdp1::{DisplaySurface, Vdp1};
use crate::vdp2::Vdp2;
use std::collections::VecDeque;
mod wire;

#[cfg_attr(test, derive(PartialEq, Eq))]
#[derive(serde::Serialize, serde::Deserialize)]
pub struct FrontPatch {
    pub offset: usize,
    pub bytes: Vec<u8>,
}

/// VDP1 advances before the endpoint's raster event. HBlank display erase
/// follows scanout; a VBlankOut swap precedes new-field acquisition.
pub enum Endpoint {
    None,
    HBlankErase(Vec<FrontPatch>),
    /// The first HBlank-in after VBlank-OUT latched a framebuffer change:
    /// install the new front before composing the line, then erase it.
    FrameChange(DisplaySurface, Vec<FrontPatch>),
}

pub enum Command {
    Flush,
    Advance {
        clocks: u32,
        before: Vec<FrontPatch>,
        endpoint: Endpoint,
    },
    Vram {
        offset: usize,
        bytes: Vec<u8>,
    },
    Cram {
        offset: usize,
        bytes: Vec<u8>,
    },
    Register {
        address: u32,
        value: u16,
    },
    FrontMode(u16),
    FrontSurface(DisplaySurface),
    Pal(bool),
    Clock(bool),
    Reset {
        pal: bool,
    },
    /// Relaxed playback: render whole lines at scanout without slot timing.
    LineRendering(bool),
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Renderer {
    #[serde(skip)]
    rows: crate::vdp2::RetainedRows,
    raster: Raster,
    line_rendering: bool,
    video: Vdp2,
    pub(super) sprites: Vdp1,
    /// The frame of the field presented last. A reset and a restored state
    /// start without one.
    #[serde(skip)]
    presenter: crate::deinterlace::Deinterlacer,
    /// Completed fields for a GPU program to compose, oldest first; see
    /// `vdp2::capture`.
    #[serde(skip)]
    captured: VecDeque<crate::vdp2::capture::Field>,
}
impl Default for Renderer {
    fn default() -> Self {
        Self {
            rows: Default::default(),
            raster: Raster::default(),
            line_rendering: false,
            video: Vdp2::clocked(),
            sprites: Vdp1::default(),
            presenter: Default::default(),
            captured: VecDeque::new(),
        }
    }
}
impl Renderer {
    /// Leave the dots of the lines a GPU program can compose to it: each
    /// completed field then waits in `take_captured_field`, and
    /// `framebuffer` no longer holds those lines until `adopt_frame`
    /// brings the program's frame back.
    pub fn capture_fields(&mut self, enabled: bool) {
        self.video
            .enable_capture(enabled.then_some(crate::vdp2::capture::ROW_INDEX_LIMIT));
        if !enabled {
            self.captured.clear();
        }
    }
    /// As `capture_fields(true)`, with at most `bands` bands in a field:
    /// the lines of a field past them are composed in software, as the
    /// lines the program cannot compose are. A field has one band at the
    /// least, so none counts as one. See `vdp2::capture`.
    pub fn capture_fields_in_bands(&mut self, bands: u32) {
        self.video.enable_capture(Some(bands));
    }
    pub fn capturing_fields(&self) -> bool {
        self.video.capturing()
    }
    /// Whether a field completed since the capture began: at its start,
    /// after a reset and in a restored state the program holds no frame
    /// of this renderer, and `framebuffer` is the picture.
    pub fn capture_started(&self) -> bool {
        self.video.capture_started()
    }
    /// The error `framebuffer` returns for the completed field, without
    /// its dots: a captured field is as invalid as a composed one.
    pub fn frame_error(&self) -> Option<&str> {
        self.video.completed_error()
    }
    /// The oldest completed field not yet taken. The program must
    /// receive every field, in order.
    pub fn take_captured_field(&mut self) -> Option<crate::vdp2::capture::Field> {
        self.captured.pop_front()
    }
    /// Take the frame the program composed for the last completed field
    /// as the renderer's own. False if the frame has another size.
    pub fn adopt_frame(&mut self, pixels: &[u8]) -> bool {
        self.video.adopt_frame(pixels)
    }
    pub(crate) fn state_valid(&self) -> bool {
        self.raster.state_valid()
            && self.video.matches_raster(&self.raster, self.line_rendering)
            && self.video.state_valid()
            && self.sprites.state_valid()
    }

    #[cfg(all(feature = "video-worker", target_arch = "wasm32"))]
    pub(crate) fn video_boundary(&self) -> Vec<u8> {
        self.video.video_boundary(&self.raster, self.line_rendering)
    }

    #[cfg(test)]
    pub(super) fn vram(&self) -> &[u8] {
        &self.video.vram
    }
    pub fn replay_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        wire::replay(self, bytes)
    }
    pub fn frames(&self) -> u64 {
        self.raster.fields
    }
    pub fn dimensions(&self) -> (usize, usize) {
        self.video.output_dimensions()
    }
    pub fn framebuffer(&self) -> Result<Vec<u8>, String> {
        self.video.scanout(&self.sprites)
    }
    /// See [`Vdp2::completed_field_rows`].
    pub fn field_rows(&self) -> Option<usize> {
        self.video.completed_field_rows()
    }
    /// The frame for the screen in playback: `framebuffer`, with the rows
    /// of the earlier field of a double-density interlaced picture brought
    /// to the later one where the picture moved (see `deinterlace`). The
    /// first field after one that was not presented, after a reset or in a
    /// restored state is returned as it is.
    pub fn presentation(&mut self) -> Result<Vec<u8>, String> {
        let mut frame = self.framebuffer()?;
        self.presenter.present(
            &mut frame,
            self.video.output_dimensions(),
            self.video.completed_field_rows(),
            self.raster.fields,
        );
        Ok(frame)
    }

    fn acquire(&mut self) {
        if !self.video.display_active() {
            return;
        }
        if let Some((field, line, phase, slot)) = self.raster.display_slot() {
            self.video.acquire_display(field, line, phase, slot);
        }
        if self.video.rotation_display_active()
            && let Some((field, line, phase, x)) = self.raster.rotation_display_slot()
        {
            self.video
                .acquire_rotation_display(&self.sprites, field, line, phase, x);
        }
    }
    fn flush(&mut self) {
        if self.raster.line < self.raster.display_lines() {
            let end = self.raster.visible_pixels(self.video.dimensions().0);
            self.video
                .scan_to(&self.sprites, usize::from(self.raster.line), end);
        }
    }
    fn patch(&mut self, patches: Vec<FrontPatch>) {
        for patch in patches {
            self.sprites
                .patch_display_surface(patch.offset, &patch.bytes);
        }
    }
    fn advance(&mut self, mut clocks: u32, before: Vec<FrontPatch>, endpoint: Endpoint) {
        assert!(clocks > 0, "an endpoint needs a positive logical span");
        let slots = !self.line_rendering;
        if slots {
            self.acquire();
        }
        let mut before = Some(before);
        let mut endpoint = Some(endpoint);
        while clocks != 0 {
            let display = if slots && self.video.display_active() {
                self.raster
                    .clocks_to_display_slot()
                    .min(if self.video.rotation_display_active() {
                        self.raster.clocks_to_rotation_slot()
                    } else {
                        u32::MAX
                    })
            } else {
                u32::MAX
            };
            let delta = clocks.min(display).min(self.raster.clocks_to_event());
            let final_step = clocks == delta;
            if final_step {
                self.patch(before.take().unwrap());
            }
            let event = self.raster.advance(delta);
            match event {
                Some(RasterEvent::HBlankIn) => {
                    let erase = if final_step {
                        match endpoint.take().unwrap() {
                            Endpoint::None => Vec::new(),
                            Endpoint::HBlankErase(patches) => patches,
                            Endpoint::FrameChange(surface, patches) => {
                                self.sprites.install_display_surface(surface);
                                patches
                            }
                        }
                    } else {
                        Vec::new()
                    };
                    if self.raster.line < self.raster.display_lines() {
                        let line = usize::from(self.raster.line);
                        if !self.video.capture_line(&self.sprites, line) {
                            self.video
                                .scanline_retained(&self.sprites, line, &mut self.rows);
                        }
                    }
                    self.video.hblank = true;
                    self.patch(erase);
                }
                Some(RasterEvent::VBlankIn) => {
                    self.rows.finish_field();
                    self.video.finish_field();
                    if let Some(mut field) = self.video.take_captured_field() {
                        field.fields = self.raster.fields;
                        self.captured.push_back(field);
                    }
                    self.video.hblank = false;
                    self.video.vblank = true;
                }
                Some(RasterEvent::VBlankOut) => {
                    self.video.hblank = self.raster.line != 0;
                    self.video.vblank = false;
                    self.video
                        .scan_field(self.raster.odd(), self.raster.status_odd());
                    if self.raster.line == 0 {
                        self.video.begin_scanline(0);
                    }
                }
                Some(RasterEvent::LineStart) => {
                    self.video.hblank = false;
                    if self.raster.line < self.raster.display_lines() {
                        self.video.begin_scanline(usize::from(self.raster.line));
                    }
                }
                None => (),
            }
            if final_step {
                assert!(
                    matches!(endpoint.take(), None | Some(Endpoint::None)),
                    "a front action must match its original raster edge"
                );
            }
            let (h, v) = self.raster.counters();
            self.video.counters(h, v);
            self.video
                .scan_field(self.raster.odd(), self.raster.status_odd());
            if slots {
                self.acquire();
            }
            clocks -= delta;
        }
    }
    pub fn apply(&mut self, command: Command) -> Result<(), BusError> {
        match command {
            Command::Flush => self.flush(),
            Command::Advance {
                clocks,
                before,
                endpoint,
            } => self.advance(clocks, before, endpoint),
            Command::Vram { offset, bytes } => {
                // A write must still flush already scanned dots, even if
                // the bytes match. Only changed data invalidates later rows.
                self.flush();
                self.video.capture_write(false, offset, &bytes);
                self.rows
                    .update(&mut self.video.vram[offset..offset + bytes.len()], &bytes);
            }
            Command::Cram { offset, bytes } => {
                self.flush();
                self.video.capture_write(true, offset, &bytes);
                self.rows
                    .update(&mut self.video.cram[offset..offset + bytes.len()], &bytes);
            }
            Command::Register { address, value } => {
                self.flush();
                self.video.write16(address, value)?;
                if address == VDP2 {
                    self.raster.configure(value);
                }
            }
            Command::FrontMode(mode) => {
                self.flush();
                self.sprites.write16(crate::vdp1::REGISTERS, mode)?;
            }
            Command::FrontSurface(surface) => {
                self.flush();
                self.sprites.install_display_surface(surface);
            }
            Command::Pal(pal) => {
                self.raster.pal = pal;
                self.video.pal = pal;
            }
            Command::Clock(fast) => {
                self.raster.select_clock(fast);
                self.raster.configure(0);
                self.rows.reset();
                let bound = self.video.capture_band_limit();
                self.video = Vdp2::clocked();
                self.video.enable_capture(bound);
                self.video.set_clocked(!self.line_rendering);
                self.video.pal = self.raster.pal;
                self.sprites = Vdp1::default();
            }
            Command::LineRendering(enabled) => {
                self.flush();
                self.rows.reset();
                self.line_rendering = enabled;
                self.video.set_clocked(!enabled);
            }
            Command::Reset { pal } => {
                // The program still owes the fields before the reset.
                let bound = self.video.capture_band_limit();
                let captured = std::mem::take(&mut self.captured);
                *self = Self::default();
                self.video.enable_capture(bound);
                self.captured = captured;
                self.raster.pal = pal;
                self.video.pal = pal;
            }
        }
        Ok(())
    }
}

/// Owned FIFO with adjacent observer-free clock spans combined. No command
/// can overtake a memory write, surface change, endpoint action or reset.
#[derive(Default)]
pub struct Journal {
    commands: VecDeque<Command>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Domain {
    #[serde(skip)]
    journal: Journal,
    #[serde(skip)]
    pub(super) renderer: Renderer,
    external: bool,
    pending_clocks: u32,
    /// Relaxed line rendering observes the display only at raster events
    /// and flushes, so a run of event-free advances becomes one command.
    line_rendering: bool,
    quiet: Option<(u32, Vec<FrontPatch>)>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(with = "outgoing_state")]
    outgoing: VecDeque<Vec<u8>>,
}

// The paired renderer snapshot already includes the flushed commands. Keep
// the native queue slot empty and discard any chunks on restore.
#[cfg(not(target_arch = "wasm32"))]
mod outgoing_state {
    use super::VecDeque;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    type Chunks = VecDeque<Vec<u8>>;

    pub fn serialize<S: Serializer>(_: &Chunks, serializer: S) -> Result<S::Ok, S::Error> {
        Chunks::new().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Chunks, D::Error> {
        Chunks::deserialize(deserializer)?;
        Ok(Chunks::new())
    }
}

impl Domain {
    pub(super) fn new(video: &Vdp2, raster: &Raster, sprites: &Vdp1) -> Option<Self> {
        let mut renderer = Renderer {
            rows: Default::default(),
            raster: raster.clone(),
            line_rendering: false,
            video: video.renderer_seed()?,
            sprites: Vdp1::default(),
            presenter: Default::default(),
            captured: VecDeque::new(),
        };
        renderer
            .sprites
            .install_display_surface(sprites.display_surface());
        Some(Self {
            journal: Journal::default(),
            renderer,
            external: false,
            pending_clocks: 0,
            line_rendering: false,
            quiet: None,
            #[cfg(not(target_arch = "wasm32"))]
            outgoing: VecDeque::new(),
        })
    }
    /// An advance that ended on no raster event. In line rendering its
    /// front changes join the next advance, applied before that advance's
    /// own changes; the renderer scans nothing until then.
    pub(super) fn push_quiet_advance(&mut self, clocks: u32, before: Vec<FrontPatch>) {
        if !self.line_rendering {
            self.push(Command::Advance {
                clocks,
                before,
                endpoint: Endpoint::None,
            });
            return;
        }
        match &mut self.quiet {
            Some((total, patches))
                if total
                    .checked_add(clocks)
                    .is_some_and(|t| t <= wire::MAX_CLOCKS) =>
            {
                *total += clocks;
                patches.extend(before);
            }
            _ => {
                self.flush_quiet();
                self.quiet = Some((clocks, before));
            }
        }
    }
    fn flush_quiet(&mut self) {
        if let Some((clocks, before)) = self.quiet.take() {
            self.push_command(Command::Advance {
                clocks,
                before,
                endpoint: Endpoint::None,
            });
        }
    }
    pub(super) fn push(&mut self, mut command: Command) {
        if let Some((clocks, mut before)) = self.quiet.take() {
            match &mut command {
                Command::Advance {
                    clocks: next,
                    before: next_before,
                    ..
                } if next
                    .checked_add(clocks)
                    .is_some_and(|t| t <= wire::MAX_CLOCKS) =>
                {
                    *next += clocks;
                    before.append(next_before);
                    *next_before = before;
                }
                _ => self.push_command(Command::Advance {
                    clocks,
                    before,
                    endpoint: Endpoint::None,
                }),
            }
        }
        // The renderer's reset returns to slot-driven rendering.
        match command {
            Command::LineRendering(enabled) => self.line_rendering = enabled,
            Command::Reset { .. } => self.line_rendering = false,
            _ => (),
        }
        self.push_command(command);
    }
    fn push_command(&mut self, command: Command) {
        if self.external
            && let Command::Advance { clocks, .. } = &command
        {
            assert!(*clocks <= wire::MAX_CLOCKS, "bounded raster segment");
            if self.pending_clocks > wire::MAX_CLOCKS - clocks {
                self.drain();
            }
            self.pending_clocks += clocks;
        }
        self.journal.push(command);
        if self.journal.len() >= 4096 {
            self.drain();
        }
    }
    pub(super) fn drain(&mut self) {
        self.flush_quiet();
        if self.external {
            if self.journal.is_empty() {
                return;
            }
            let bytes = wire::encode(&mut self.journal);
            self.pending_clocks = 0;
            #[cfg(target_arch = "wasm32")]
            crate::wasm::emit_video_chunk(&bytes);
            #[cfg(not(target_arch = "wasm32"))]
            self.outgoing.push_back(bytes);
        } else {
            self.journal
                .drain_into(&mut self.renderer)
                .expect("producer validated video command");
        }
    }
}

impl super::Bus {
    pub(crate) fn enable_video_transport(&mut self, enabled: bool) -> bool {
        if !enabled {
            return self.enable_video_journal(false);
        }
        if self.main_clocks != 0 || self.raster.fields != 0 {
            return false;
        }
        let Some(mut domain) = Domain::new(&self.vdp2, &self.raster, &self.vdp1) else {
            return false;
        };
        domain.external = true;
        domain.journal.push(Command::Reset {
            pal: self.raster.pal,
        });
        domain
            .journal
            .push(Command::Clock(self.raster.renderer_clock_fast()));
        for command in self.vdp2.renderer_setup_commands() {
            domain.journal.push(command);
        }
        domain
            .journal
            .push(Command::FrontSurface(self.vdp1.display_surface()));
        if self.fast_video {
            domain.journal.push(Command::LineRendering(true));
            domain.line_rendering = true;
        }
        self.video_domain = Some(Box::new(std::cell::RefCell::new(domain)));
        self.vdp1.enable_display_journal(true);
        self.display_deadline = 0;
        true
    }
    pub(crate) fn video_mode_valid(&self) -> bool {
        self.video_domain
            .as_ref()
            .is_none_or(|d| d.borrow().line_rendering == self.fast_video)
    }
    pub(crate) fn video_transport_enabled(&self) -> bool {
        self.video_domain
            .as_ref()
            .is_some_and(|d| d.borrow().external)
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn take_video_chunks(&mut self) -> Vec<Vec<u8>> {
        self.video_domain.as_mut().map_or_else(Vec::new, |d| {
            let domain = d.get_mut();
            domain.drain();
            domain.outgoing.drain(..).collect()
        })
    }
    pub(crate) fn enable_video_journal(&mut self, enabled: bool) -> bool {
        if self.main_clocks != 0 || self.raster.fields != 0 {
            return false;
        }
        if enabled && self.video_domain.is_none() {
            let Some(domain) = Domain::new(&self.vdp2, &self.raster, &self.vdp1) else {
                return false;
            };
            self.video_domain = Some(Box::new(std::cell::RefCell::new(domain)));
        } else if !enabled {
            self.video_domain = None;
        }
        self.vdp1.enable_display_journal(enabled);
        self.display_deadline = 0;
        true
    }
    pub(crate) fn video_journal_enabled(&self) -> bool {
        self.video_domain.is_some()
    }
    /// Relaxed line rendering: event-free advances are held and joined, so
    /// their front changes need only be read when the held advance is sent.
    pub(super) fn video_front_deferred(&mut self) -> bool {
        #[cfg(test)]
        if self.eager_front {
            return false;
        }
        self.video_domain
            .as_mut()
            .is_some_and(|domain| domain.get_mut().line_rendering)
    }
    /// Attach the front changes still marked in VDP1 to the held advance.
    /// They were all made during that advance's span.
    pub(crate) fn settle_video_front(&mut self) {
        if let Some(domain) = &mut self.video_domain
            && let Some((_, held)) = &mut domain.get_mut().quiet
        {
            held.extend(self.vdp1.take_display_journal());
        }
    }
    pub(super) fn record_video_command(&mut self, command: Command) {
        self.settle_video_front();
        if let Some(domain) = &mut self.video_domain {
            domain.get_mut().push(command);
        }
    }
    pub(super) fn record_video_advance(
        &mut self,
        clocks: u32,
        before: Vec<FrontPatch>,
        event: Option<RasterEvent>,
    ) {
        if self.video_domain.is_none() {
            return;
        }
        if event.is_none() {
            // Deferred front changes stay marked in VDP1 (see
            // `settle_video_front`); otherwise an event-free edge writes none.
            if !self.video_front_deferred() {
                assert!(
                    self.vdp1.take_display_journal().is_empty(),
                    "unexpected front write after raster event"
                );
            }
            if let Some(domain) = &mut self.video_domain {
                domain.get_mut().push_quiet_advance(clocks, before);
            }
            return;
        }
        let after = self.vdp1.take_display_journal();
        let endpoint = match event {
            Some(RasterEvent::HBlankIn) => match self.vdp1.take_changed_front() {
                Some(surface) => Endpoint::FrameChange(surface, after),
                None => Endpoint::HBlankErase(after),
            },
            _ => {
                assert!(
                    after.is_empty(),
                    "unexpected front write after raster event"
                );
                Endpoint::None
            }
        };
        self.record_video_command(Command::Advance {
            clocks,
            before,
            endpoint,
        });
    }
    pub(crate) fn drain_video_journal(&self) {
        if let Some(domain) = &self.video_domain {
            domain.borrow_mut().drain();
        }
    }
    pub(crate) fn queued_framebuffer(&self) -> Option<Result<Vec<u8>, String>> {
        self.video_domain.as_ref().map(|domain| {
            let mut domain = domain.borrow_mut();
            domain.drain();
            if domain.external {
                return Err("external renderer owns video output".into());
            }
            domain.renderer.framebuffer()
        })
    }
    pub(crate) fn queued_dimensions(&self) -> Option<(usize, usize)> {
        self.video_domain.as_ref().map(|domain| {
            let mut domain = domain.borrow_mut();
            domain.drain();
            if domain.external {
                return (0, 0);
            }
            domain.renderer.dimensions()
        })
    }
}

impl crate::Machine {
    pub fn enable_video_transport(&mut self, enabled: bool) -> bool {
        self.bus.enable_video_transport(enabled)
    }
    pub fn video_transport_enabled(&self) -> bool {
        self.bus.video_transport_enabled()
    }
    /// Publish the exact current video prefix for paused debugger queries.
    pub fn flush_video_output(&self) {
        self.bus.drain_video_journal();
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn take_video_chunks(&mut self) -> Vec<Vec<u8>> {
        self.bus.take_video_chunks()
    }
    /// Experimental renderer pipeline boundary: return at the raster field
    /// event even while a CPU is sleeping or still waiting on its next issue.
    /// Unlike a debugger step, this does not wait for another CPU boundary.
    pub fn advance_video_field(&mut self) -> Result<(), crate::MachineError> {
        self.advance_frame_mode::<true>()
    }
    pub fn enable_video_journal(&mut self, enabled: bool) -> bool {
        self.bus.enable_video_journal(enabled)
    }
    pub fn video_journal_enabled(&self) -> bool {
        self.bus.video_journal_enabled()
    }
}
impl Journal {
    pub fn len(&self) -> usize {
        self.commands.len()
    }
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
    pub fn push(&mut self, command: Command) {
        if let Command::Advance {
            clocks,
            before,
            endpoint: Endpoint::None,
        } = &command
            && before.is_empty()
            && let Some(Command::Advance {
                clocks: old,
                before: old_before,
                endpoint: Endpoint::None,
            }) = self.commands.back_mut()
            && old_before.is_empty()
            && let Some(combined) = old.checked_add(*clocks)
        {
            *old = combined;
            return;
        }
        self.commands.push_back(command);
    }
    pub fn drain_into(&mut self, renderer: &mut Renderer) -> Result<(), BusError> {
        while let Some(command) = self.commands.pop_front() {
            renderer.apply(command)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
