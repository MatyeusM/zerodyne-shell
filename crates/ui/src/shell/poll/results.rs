use super::*;

impl ShellApp {
    pub(super) fn apply_status(&mut self, source: SourceKey, result: Result<Value, String>) {
        self.in_flight_status.remove(&source);
        match source {
            SourceKey::Audio => match result {
                Ok(value) => {
                    self.audio = model::parse::<AudioView>(&value);
                    if self.open_audio {
                        self.audio_panel_error = None;
                    }
                }
                Err(error) => {
                    self.audio = None;
                    if self.open_audio {
                        self.audio_panel_error =
                            Some(nonempty(&error_text(&error), "audio unavailable"));
                    }
                }
            },
            SourceKey::Network => match result {
                Ok(value) => {
                    let link = model::parse::<LinkView>(&value).filter(|l| !l.link_type.is_empty());
                    self.link = link;
                }
                Err(_) => self.link = None,
            },
            SourceKey::WifiScan => {
                self.wifi_scanning = false;
                if let Ok(value) = result
                    && let Some(scan) = model::parse::<WifiScanView>(&value)
                {
                    self.apply_scan(scan);
                }
            }
            SourceKey::AgentUsage => {
                self.usage = result.ok().and_then(|v| serde_json::from_value(v).ok())
            }
            SourceKey::Performance => match result {
                Ok(value) => self.perf = model::parse::<PerformanceView>(&value),
                Err(error) => {
                    if self.open_performance {
                        self.perf_error =
                            Some(nonempty(&error_text(&error), "performance unavailable"));
                    }
                }
            },
            SourceKey::Gpu => {
                if let Ok(value) = result {
                    self.gpu = model::parse::<GpuView>(&value);
                }
            }
        }
    }

    pub(super) fn apply_scan(&mut self, scan: WifiScanView) {
        let mut networks = scan.networks;
        if self.drop_stale_use {
            for network in &mut networks {
                network.in_use = false;
            }
            self.drop_stale_use = false;
        }
        self.wifi_networks = networks;
    }

    pub(super) fn apply_exec(&mut self, tag: ExecTag, result: Result<ResultData, String>) {
        self.in_flight_exec.remove(&tag.area());
        match tag {
            ExecTag::AudioBarAfterPoll => {
                self.audio_due = Instant::now();
                self.request_status(SourceKey::Audio);
            }
            ExecTag::AudioPanel => {
                if let Err(error) = &result {
                    self.audio_panel_error = Some(error_text(error));
                }
                self.request_status(SourceKey::Audio);
            }
            ExecTag::NetworkConnect { ssid } => {
                self.network_busy = false;
                match result {
                    Ok(_) => {
                        self.network_prompt_for = None;
                        self.network_prompt_text.clear();
                        self.network_error = None;
                        self.request_status(SourceKey::Network);
                        self.rescan_wifi();
                    }
                    Err(error) => {
                        let detail = error_text(&error);
                        if detail == "need-password" {
                            self.network_prompt_for = Some(ssid.clone());
                            self.network_error = Some(format!("Password required for {ssid}"));
                        } else {
                            self.network_error = Some(detail);
                        }
                    }
                }
            }
            ExecTag::NetworkDisconnect => {
                self.network_busy = false;
                match result {
                    Ok(_) => {
                        self.clear_in_use();
                        self.drop_stale_use = true;
                        self.request_status(SourceKey::Network);
                        self.rescan_wifi();
                    }
                    Err(error) => {
                        self.network_error = Some(error_text(&error));
                        self.request_status(SourceKey::Network);
                    }
                }
            }
            ExecTag::NetworkForget { .. } => {
                self.network_busy = false;
                if let Err(error) = &result {
                    self.network_error = Some(error_text(error));
                }
                self.request_status(SourceKey::Network);
                self.rescan_wifi();
            }
            ExecTag::NetworkBandGet => {
                if let Ok(data) = result
                    && let Some(map) = data.data
                {
                    self.band = model::parse::<BandView>(&Value::Object(map));
                }
            }
            ExecTag::NetworkBandSet { .. } => {
                if let Err(error) = &result {
                    self.network_error = Some(error_text(error));
                }
                self.request_exec(ExecTag::NetworkBandGet, "wifi-band", &[]);
                self.request_status(SourceKey::Network);
            }
            ExecTag::NetworkRescan => {
                self.wifi_scanning = false;
                match result {
                    Ok(data) => {
                        if let Some(map) = data.data
                            && let Some(scan) = model::parse::<WifiScanView>(&Value::Object(map))
                        {
                            self.apply_scan(scan);
                        }
                    }
                    Err(_) => self.request_status(SourceKey::WifiScan),
                }
            }
            ExecTag::WifiQr => {
                self.qr_loading = false;
                match result {
                    Ok(data) => {
                        self.qr_error = None;
                        self.qr = data
                            .data
                            .and_then(|map| model::parse::<QrView>(&Value::Object(map)));
                    }
                    Err(error) => {
                        self.qr = None;
                        self.qr_error = Some(error_text(&error));
                    }
                }
            }
            ExecTag::BluetoothPower => {
                if let Err(error) = &result {
                    self.bt_error = Some(error_text(error));
                }
            }
            ExecTag::BluetoothDevice { action: _, address } => {
                if let Err(error) = &result {
                    self.bt_pending.remove(&address);
                    self.bt_error = Some(error_text(error));
                }
                // Ok: best-effort op; live BlueZ snapshots reconcile
                // the pending label (see reconcile_bt_pending).
            }
            ExecTag::Power { .. } => {}
        }
    }

    fn clear_in_use(&mut self) {
        for network in &mut self.wifi_networks {
            network.in_use = false;
        }
    }

    fn rescan_wifi(&mut self) {
        self.wifi_scanning = true;
        self.request_exec(ExecTag::NetworkRescan, "wifi-scan", &["rescan".to_string()]);
    }
}
