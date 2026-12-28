use super::*;

impl KeyboardHandler for Backend {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _keysyms: &[Keysym],
    ) {
        self.keyboard_surface = Some(surface.clone());
        if let Some(index) = self.surface_index(surface) {
            self.surfaces[index].keyboard_focus = true;
            self.surfaces[index].dirty = true;
            if self.verbose {
                eprintln!(
                    "zerodyne: keyboard enter {:?} surface {}",
                    self.surfaces[index].kind, index
                );
            }
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if self.keyboard_surface.as_ref() == Some(surface) {
            self.keyboard_surface = None;
        }
        if let Some(index) = self.surface_index(surface) {
            self.surfaces[index].keyboard_focus = false;
            self.surfaces[index].dirty = true;
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.push_key(&event, true, false);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.push_key(&event, true, true);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.push_key(&event, false, false);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
        self.modifiers = modifiers_from_sctk(&modifiers);
        let event = Event::ModifiersChanged(self.modifiers);
        for rec in &mut self.surfaces {
            if rec.keyboard_focus {
                rec.pending.push(event.clone());
                rec.dirty = true;
            }
        }
    }
}

impl Backend {
    fn push_key(&mut self, key_event: &KeyEvent, pressed: bool, repeat: bool) {
        let Some(surface) = self.keyboard_surface.clone() else {
            return;
        };
        let Some(index) = self.surface_index(&surface) else {
            return;
        };
        if let Some(key) = egui_key(key_event.keysym) {
            self.surfaces[index].pending.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat,
                modifiers: self.modifiers,
            });
        }
        if pressed
            && let Some(text) = &key_event.utf8
            && !text.is_empty()
            && !text.chars().all(|c| c.is_control())
        {
            if self.verbose {
                eprintln!(
                    "zerodyne: key text len={} keysym={:?}",
                    text.len(),
                    key_event.keysym
                );
            }
            self.surfaces[index].pending.push(Event::Text(text.clone()));
        }
        self.surfaces[index].dirty = true;
    }
}

impl PointerHandler for Backend {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(index) = self.surface_index(&event.surface) else {
                continue;
            };
            let pos = pos2(event.position.0 as f32, event.position.1 as f32);
            let rec = &mut self.surfaces[index];
            match &event.kind {
                PointerEventKind::Enter { .. } => {
                    rec.pointer_inside = true;
                    rec.pending.push(Event::PointerMoved(pos));
                }
                PointerEventKind::Motion { .. } => {
                    rec.pending.push(Event::PointerMoved(pos));
                }
                PointerEventKind::Leave { .. } => {
                    rec.pointer_inside = false;
                    rec.pending.push(Event::PointerGone);
                    if self.cursor_for_viewport == Some(rec.viewport_id) {
                        self.cursor_for_viewport = None;
                    }
                }
                PointerEventKind::Press { button, .. } => {
                    rec.pending.push(Event::PointerButton {
                        pos,
                        button: pointer_button(*button),
                        pressed: true,
                        modifiers: self.modifiers,
                    });
                }
                PointerEventKind::Release { button, .. } => {
                    rec.pending.push(Event::PointerButton {
                        pos,
                        button: pointer_button(*button),
                        pressed: false,
                        modifiers: self.modifiers,
                    });
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => {
                    if self.verbose {
                        eprintln!(
                            "zerodyne: axis v120={} vabs={} h120={} habs={}",
                            vertical.value120,
                            vertical.absolute,
                            horizontal.value120,
                            horizontal.absolute
                        );
                    }
                    // Wayland axis values are positive when scrolling
                    // down/right; egui's delta is the direction the
                    // *content* moves, hence the negation.
                    let (delta, unit) = if vertical.value120 != 0 || horizontal.value120 != 0 {
                        (
                            Vec2::new(
                                -horizontal.value120 as f32 / 120.0,
                                -vertical.value120 as f32 / 120.0,
                            ),
                            MouseWheelUnit::Line,
                        )
                    } else {
                        (
                            Vec2::new(-horizontal.absolute as f32, -vertical.absolute as f32),
                            MouseWheelUnit::Point,
                        )
                    };
                    if delta != Vec2::ZERO {
                        rec.pending.push(Event::MouseWheel {
                            unit,
                            delta,
                            phase: TouchPhase::Move,
                            source: egui::MouseWheelSource::Unknown,
                            modifiers: self.modifiers,
                        });
                    }
                }
            }
            rec.dirty = true;
        }
    }
}
