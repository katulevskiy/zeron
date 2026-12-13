"""Wayland supplies a frame callback only after a surface commit."""

APPLICATION = [
    ("let mut frame = self.frame_timer.frame(now, self.frame_interval);", """// wl_surface.enter may arrive after the initial configure. Moving
                    // between outputs at the same scale needn't resize the window either.
                    #[cfg(target_os = "linux")]
                    if let Some(window) = self.window.clone()
                        && let Some(hz) = window.current_monitor().as_ref()
                            .and_then(crate::window_info::refresh_rate_hz)
                        && self.frame_interval != crate::frame_source::interval_for(Some(hz))
                    {
                        self.refresh_frame_interval(&window);
                    }
                    let mut frame = self.frame_timer.frame(now, self.frame_interval);
                    // The compositor already paced this redraw. Flooring two grants
                    // onto the same timer tick drops a frame and spins on empty draws.
                    #[cfg(target_os = "linux")]
                    if let Some(last) = self.frames.last() {
                        let elapsed = now.saturating_duration_since(last.time - last.interval);
                        let ticks = (elapsed.as_secs_f64() / self.frame_interval.as_secs_f64())
                            .round() as u64;
                        frame.index = last.index.saturating_add(ticks.max(1));
                    }"""),
    ("if !self.frame_redraw_requested\n                && let Some(window) = &self.window",
     """// If the last grant produced no damage (e.g. a capped animation),
            // there was no commit and winit won't wait for another callback.
            // Sleep until the next tick instead of polling with empty redraws.
            #[cfg(target_os = "linux")]
            if self.present_ready
                && let Some(last) = self.frame_heartbeat
                && now < last + self.frame_interval
            {
                self.frame_deadline = Some(last + self.frame_interval);
                return;
            }
            if !self.frame_redraw_requested
                && let Some(window) = &self.window"""),
    ("self.frame_deadline = None;\n            #[cfg(target_os = \"macos\")]\n            self.late_sample.start(now);",
     """self.frame_deadline = None;
            // Wayland's deadline only wakes sync_frames. Step once, on redraw.
            #[cfg(target_os = "linux")]
            if self.frame_paced {
                return;
            }
            #[cfg(target_os = "macos")]
            self.late_sample.start(now);"""),
]

BACKDROPS = [
    ("struct Backdrop {", """struct Backdrop {
    // Shrink only evicted zoom previews. Otherwise competing canvases
    // continuously evict and rerasterize each other, even at rest.
    reductions: u8,"""),
    ("oldest.made = None;", """oldest.made = None;
                    oldest.reductions = oldest.reductions.saturating_add(1);"""),
    ("if current || making {", "if current || making || backdrop.reductions > 4 {"),
    ("let done: Arc<Mutex<Option<MadeBackdrop>>> = Arc::default();",
     """let side = BACKDROP_SIDE / (1 << backdrop.reductions) as f32;
        let done: Arc<Mutex<Option<MadeBackdrop>>> = Arc::default();"""),
    ("let k = (BACKDROP_SIDE /", "let k = (side /"),
]

# The template poll asks for a fresh elements report every two seconds.
# Keep the live traversal and privacy checks, but tokenize the host UI only
# when its inputs change. A new Loaded instance starts with an empty cache.
LOADED = [
    ("struct Loaded {", """struct Loaded {
    element_sources: std::cell::RefCell<elements_report::Declarations>,"""),
    ("Ok(Loaded {", """Ok(Loaded {
            element_sources: Default::default(),"""),
    ("elements_report::report(ui, handle, &loaded.root, mounted.as_ref(), &sources)",
     """let mut cache = loaded.element_sources.borrow_mut();
        let declared = cache.update(sources);
        elements_report::report(ui, handle, &loaded.root, mounted.as_ref(), declared)"""),
]

ELEMENTS = [
    ("sources: &[(std::path::PathBuf, String)],", "declared: &crate::hook_targets::Targets,"),
    ("""    let files: Vec<_> = sources
        .iter()
        .map(|(path, source)| (path, crate::lint::tokenize(source).0))
        .collect();
    let files: Vec<_> = files
        .iter()
        .map(|(path, tokens)| crate::token_lint::File { path, tokens })
        .collect();
    let declared = crate::hook_targets::declared(&files);
""", ""),
    ("/// The report for `root`,", """#[derive(Default)]
pub(crate) struct Declarations {
    sources: Vec<(std::path::PathBuf, String)>,
    targets: crate::hook_targets::Targets,
}

impl Declarations {
    pub(crate) fn update(
        &mut self,
        sources: Vec<(std::path::PathBuf, String)>,
    ) -> &crate::hook_targets::Targets {
        if self.sources != sources {
            let files: Vec<_> = sources
                .iter()
                .map(|(path, source)| (path, crate::lint::tokenize(source).0))
                .collect();
            let files: Vec<_> = files
                .iter()
                .map(|(path, tokens)| crate::token_lint::File { path, tokens })
                .collect();
            self.targets = crate::hook_targets::declared(&files);
            self.sources = sources;
        }
        &self.targets
    }
}

/// The report for `root`,"""),
]
