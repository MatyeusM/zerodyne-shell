use super::*;

impl ShellApp {
    /// Drain tray snapshots + menu fetch replies.
    pub(crate) fn logic_tray(&mut self) {
        while let Ok(snap) = self.tray_rx.try_recv() {
            self.tray_items = snap.items;
            self.generation += 1;
            self.prefetch_tray_menus();
        }
        // Drain background root-menu prefetches into the cache.
        let mut i = 0;
        while i < self.tray_prefetch_inflight.len() {
            match self.tray_prefetch_inflight[i].1.try_recv() {
                Ok(Ok(entries)) => {
                    let (key, _) = self.tray_prefetch_inflight.remove(i);
                    self.tray_menu_cache
                        .entry(key)
                        .or_default()
                        .insert(0, entries);
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.tray_prefetch_inflight.remove(i);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => i += 1,
            }
        }
        // Submenu level replies: replace the displayed level when
        // the fresh fetch differs; keep it when identical.
        if let Some(rx) = &self.tray_submenu_rx
            && let Ok(result) = rx.try_recv()
        {
            self.tray_submenu_rx = None;
            if let Some((parent_id, label, depth)) = self.tray_submenu_pending.take() {
                let entries = result.unwrap_or_default();
                let key = self
                    .tray_menu
                    .as_ref()
                    .map(|s| (s.bus.clone(), s.menu_path.clone()));
                if let Some(key) = key {
                    self.tray_menu_cache
                        .entry(key)
                        .or_default()
                        .insert(parent_id, entries.clone());
                    if let Some(state) = &mut self.tray_menu {
                        if depth < state.levels.len() {
                            if state.levels[depth] != entries {
                                state.levels[depth] = entries;
                                self.generation += 1;
                            }
                        } else if depth == state.levels.len() {
                            state.levels.push(entries);
                            state.stack_labels.push(label);
                            self.tray_menu_scroll = 0.0;
                            self.generation += 1;
                        }
                        // depth > len: user backed out meanwhile; drop.
                    }
                }
            }
        }
        // Root replies: same stale-while-revalidate policy.
        if let Some(rx) = &self.tray_menu_rx
            && let Ok(result) = rx.try_recv()
        {
            self.tray_menu_rx = None;
            if let Some((bus, item_path, menu_path, title)) = self.tray_menu_pending.take() {
                let entries = result.unwrap_or_default();
                self.tray_menu_cache
                    .entry((bus.clone(), menu_path.clone()))
                    .or_default()
                    .insert(0, entries.clone());
                let showing_same = self
                    .tray_menu
                    .as_ref()
                    .is_some_and(|s| s.bus == bus && s.menu_path == menu_path);
                if showing_same {
                    if let Some(state) = &mut self.tray_menu
                        && state.levels.first().is_some_and(|cur| *cur != entries)
                    {
                        state.levels[0] = entries;
                        self.generation += 1;
                    }
                    // Identical elements in identical order: keep the
                    // displayed copy untouched (no flicker/repaint).
                } else if self.tray_menu_pending_open {
                    self.tray_menu = Some(crate::shell::TrayMenuState {
                        bus,
                        item_path,
                        menu_path,
                        title,
                        levels: vec![entries],
                        stack_labels: Vec::new(),
                    });
                    self.tray_menu_open = true;
                    self.tray_menu_scroll = 0.0;
                    self.generation += 1;
                }
                self.tray_menu_pending_open = false;
            }
        }
    }

    /// Begin opening an item's dbusmenu. A cached level (from a
    /// previous open) is displayed immediately while the fresh
    /// fetch runs in the background (stale-while-revalidate).
    /// Tray-icon menu click: another item's menu replaces the open
    /// one; the same item's menu toggles closed.
    pub(crate) fn toggle_tray_menu(&mut self, item: &zerodyne_core::tray::TrayItem) {
        let showing_this = self.tray_menu_open
            && self
                .tray_menu
                .as_ref()
                .is_some_and(|s| s.bus == item.bus_name && s.item_path == item.path);
        if showing_this {
            self.tray_menu_open = false;
            self.tray_menu = None;
            self.tray_menu_opened_at = None;
        } else {
            self.open_tray_menu(item);
        }
    }

    pub(crate) fn open_tray_menu(&mut self, item: &zerodyne_core::tray::TrayItem) {
        self.tray_menu_opened_at = Some(Instant::now());
        eprintln!(
            "zerodyne: timing tray click t={} item={}",
            timing_now_ms(),
            item.title
        );
        let (Some(handle), Some(menu_path)) = (&self.tray_handle, &item.menu_path) else {
            return;
        };
        let bus = item.bus_name.clone();
        let menu_path = menu_path.clone();
        let title = if item.title.is_empty() {
            item.id.clone()
        } else {
            item.title.clone()
        };
        let cached = self
            .tray_menu_cache
            .get(&(bus.clone(), menu_path.clone()))
            .and_then(|levels| levels.get(&0))
            .cloned();
        let (tx, rx) = std::sync::mpsc::channel();
        handle.fetch_menu(&bus, &menu_path, tx);
        self.tray_menu_rx = Some(rx);
        self.tray_menu_pending = Some((
            bus.clone(),
            item.path.clone(),
            menu_path.clone(),
            title.clone(),
        ));
        if let Some(entries) = cached {
            self.tray_menu = Some(crate::shell::TrayMenuState {
                bus,
                item_path: item.path.clone(),
                menu_path,
                title,
                levels: vec![entries],
                stack_labels: Vec::new(),
            });
            self.tray_menu_open = true;
            self.tray_menu_pending_open = false;
            self.tray_menu_scroll = 0.0;
            self.generation += 1;
        } else {
            self.tray_menu_pending_open = true;
        }
    }
}

impl ShellApp {
    /// Warm root-menu cache for items we have not fetched yet, so
    /// even the first open displays instantly (stale-while-
    /// revalidate then refreshes in the background).
    fn prefetch_tray_menus(&mut self) {
        let targets: Vec<(String, String)> = self
            .tray_items
            .iter()
            .filter_map(|item| {
                item.menu_path
                    .as_ref()
                    .map(|mp| (item.bus_name.clone(), mp.clone()))
            })
            .filter(|key| {
                !self.tray_menu_cache.contains_key(key)
                    && !self.tray_prefetch_inflight.iter().any(|(k, _)| k == key)
            })
            .collect();
        for (bus, menu_path) in targets {
            if let Some(handle) = &self.tray_handle {
                let (tx, rx) = std::sync::mpsc::channel();
                handle.fetch_menu(&bus, &menu_path, tx);
                self.tray_prefetch_inflight.push(((bus, menu_path), rx));
            }
        }
    }
}
