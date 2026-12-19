//! GPU monitor: utilization, temperature, power and VRAM read straight from
//! amdgpu sysfs — no subprocess.
//!
//! This used to shell out to `amd-smi metric/static --json` on every poll.
//! On this system `amd-smi` is a Python program that initializes ROCm per
//! run (~170 ms CPU each, ~350 ms for the pair), touching the driver/KFD
//! constantly for data the kernel already exposes in a few small sysfs
//! files. The nodes below are the ones btop's amdgpu-sysfs backend and
//! fastfetch's `pciDetectAmdSpecific` rely on:
//!
//! - `device/gpu_busy_percent` (SMU-computed core utilization, %)
//! - `device/mem_info_vram_total` / `mem_info_vram_used` (bytes)
//! - `device/hwmon/hwmon*/temp1_input` (millidegrees C)
//! - `device/hwmon/hwmon*/power1_average`, falling back to `power1_input`
//!   (microwatts; the average is the filtered/EMA sensor)
//!
//! When several amdgpu devices exist the one with the largest VRAM total
//! wins (the discrete card on dual-GPU machines), matching the old
//! `amd-smi -g 0` behaviour and keeping an iGPU's small carve-out out of
//! the stress reading. Missing/unreadable sensors degrade to zero like the
//! old parser's "N/A" measures; only "no amdgpu device at all" is an error.
//!
//! The marketing name comes from Mesa's `amdgpu.ids` table (the same
//! device/revision lookup fastfetch does), not from `amd-smi static`.

use anyhow::{Result, anyhow};
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

use crate::monitor::Monitor as MonitorTrait;
use crate::runner::Ctx;

const DRM_ROOT: &str = "/sys/class/drm";
const UDEV_ROOT: &str = "/run/udev/data";
const AMDGPU_IDS: &str = "/usr/share/libdrm/amdgpu.ids";

/// The first (discrete) GPU's state.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Status {
    pub name: String,
    pub util_pct: f64,
    pub temp_c: f64,
    pub power_w: f64,
    pub vram_used_mb: f64,
    pub vram_total_mb: f64,
    pub vram_pct: f64,
}

/// Collector gathers GPU state from a sysfs tree. `root`/`udev_root`/
/// `amdgpu_ids` are injectable so tests can point at a fake sysfs layout.
pub struct Collector {
    root: PathBuf,
    udev_root: PathBuf,
    amdgpu_ids: PathBuf,
}

impl Default for Collector {
    fn default() -> Self {
        Self::new()
    }
}

impl Collector {
    pub fn new() -> Self {
        Self::with_roots(DRM_ROOT, UDEV_ROOT, AMDGPU_IDS)
    }

    pub fn with_roots(
        root: impl Into<PathBuf>,
        udev_root: impl Into<PathBuf>,
        amdgpu_ids: impl Into<PathBuf>,
    ) -> Self {
        Self {
            root: root.into(),
            udev_root: udev_root.into(),
            amdgpu_ids: amdgpu_ids.into(),
        }
    }

    pub fn collect(&self, _ctx: &Ctx) -> Result<Status> {
        self.collect_from(&self.root)
    }

    fn collect_from(&self, root: &Path) -> Result<Status> {
        let cards = enumerate_amdgpu(root)?;
        let card = pick_card(&cards)
            .ok_or_else(|| anyhow!("gpu: no amdgpu device found in {}", root.display()))?;
        let device = &card.device;

        let util_pct = read_u64(&device.join("gpu_busy_percent"))
            .unwrap_or(0)
            .min(100) as f64;
        let vram_total_mb = bytes_to_mb(card.vram_total);
        let vram_used_mb = bytes_to_mb(read_u64(&device.join("mem_info_vram_used")).unwrap_or(0));
        let vram_pct = if card.vram_total > 0 {
            vram_used_mb / vram_total_mb * 100.0
        } else {
            0.0
        };

        let hwmon = first_hwmon(device);
        let temp_c = hwmon
            .as_deref()
            .and_then(|h| read_u64(&h.join("temp1_input")))
            .map(|millidegrees| millidegrees as f64 / 1000.0)
            .unwrap_or(0.0);
        let power_w = hwmon
            .as_deref()
            .and_then(|h| {
                read_u64(&h.join("power1_average")).or_else(|| read_u64(&h.join("power1_input")))
            })
            .map(|microwatts| microwatts as f64 / 1_000_000.0)
            .unwrap_or(0.0);

        Ok(Status {
            name: self.resolve_name(device),
            util_pct,
            temp_c,
            power_w,
            vram_used_mb,
            vram_total_mb,
            vram_pct,
        })
    }

    /// Marketing name without asking the driver: `product_name` (often
    /// empty), then Mesa's `amdgpu.ids` device/revision table (exact
    /// strings like `AMD Radeon RX 7800 XT`, the same lookup fastfetch
    /// performs), then the udev hwdb entry (`Codename [Marketing Name]`,
    /// reduced to the bracketed marketing name), then a btop-style PCI-id
    /// fallback.
    fn resolve_name(&self, device: &Path) -> String {
        if let Some(name) = read_trimmed(&device.join("product_name")) {
            return name;
        }
        let device_id = read_hex(&device.join("device")).and_then(|v| u16::try_from(v).ok());
        if let Some(id) = device_id
            && let Some(name) = self.amdgpu_ids_name(device, id)
        {
            return name;
        }
        if let Some(name) = self.udev_model_name(device) {
            return name;
        }
        match device_id {
            Some(id) => format!("AMD GPU (1002:{id:04x})"),
            None => "AMD GPU".to_string(),
        }
    }

    /// Exact `(device, revision)` entry from `amdgpu.ids`, whose lines are
    /// `747E,\tC8,\tAMD Radeon RX 7800 XT`. One small file read per poll.
    fn amdgpu_ids_name(&self, device: &Path, device_id: u16) -> Option<String> {
        let revision = read_hex(&device.join("revision")).and_then(|v| u8::try_from(v).ok())?;
        let content = fs::read_to_string(&self.amdgpu_ids).ok()?;
        let needle = format!("{device_id:04X},\t{revision:02X},\t");
        for line in content.lines() {
            if let Some(name) = line.strip_prefix(&needle) {
                let name = name.trim();
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
        None
    }

    fn udev_model_name(&self, device: &Path) -> Option<String> {
        let slot = fs::read_link(device)
            .ok()
            .and_then(|target| target.file_name().map(|s| s.to_string_lossy().into_owned()))
            .or_else(|| device.file_name().map(|s| s.to_string_lossy().into_owned()))?;
        let data = fs::read_to_string(self.udev_root.join(format!("+pci:{slot}"))).ok()?;
        for line in data.lines() {
            if let Some(value) = line.strip_prefix("E:ID_MODEL_FROM_DATABASE=") {
                let name = reduce_hwdb_name(&decode_udev_escapes(value));
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
        None
    }
}

struct Card {
    device: PathBuf,
    vram_total: u64,
}

/// `card12` -> Some(12); `renderD128`, `card1-DP-1`, ... -> None.
fn card_number(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("card")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

fn enumerate_amdgpu(root: &Path) -> Result<Vec<Card>> {
    let rd =
        fs::read_dir(root).map_err(|e| anyhow!("gpu: cannot read {}: {}", root.display(), e))?;
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| card_number(&e.file_name().to_string_lossy()).unwrap_or(u64::MAX));

    let mut cards = Vec::new();
    for entry in entries {
        if card_number(&entry.file_name().to_string_lossy()).is_none() {
            continue;
        }
        let device = entry.path().join("device");
        if read_trimmed(&device.join("vendor")).as_deref() != Some("0x1002") {
            continue;
        }
        let driver = fs::read_link(device.join("driver"))
            .ok()
            .and_then(|target| target.file_name().map(|s| s.to_string_lossy().into_owned()));
        if driver.as_deref() != Some("amdgpu") {
            continue;
        }
        let vram_total = read_u64(&device.join("mem_info_vram_total")).unwrap_or(0);
        cards.push(Card { device, vram_total });
    }
    Ok(cards)
}

/// Largest VRAM total wins; ties (including all-zero) keep the lowest card.
fn pick_card(cards: &[Card]) -> Option<&Card> {
    let mut best: Option<&Card> = None;
    for card in cards {
        if best.is_none_or(|b| card.vram_total > b.vram_total) {
            best = Some(card);
        }
    }
    best
}

fn first_hwmon(device: &Path) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(device.join("hwmon"))
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.into_iter().next()
}

fn read_trimmed(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn read_u64(path: &Path) -> Option<u64> {
    read_trimmed(path)?.parse().ok()
}

/// Hex file contents like `0x747e` / `0xc8` (PCI `device`/`revision` nodes).
fn read_hex(path: &Path) -> Option<u32> {
    let text = read_trimmed(path)?;
    u32::from_str_radix(text.trim_start_matches("0x"), 16).ok()
}

fn bytes_to_mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// udev escapes non-printable/special bytes as `\xXX` in property values.
fn decode_udev_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'x') {
            chars.next();
            let hi = chars.next();
            let lo = chars.next();
            let decoded = match (hi, lo) {
                (Some(a), Some(b)) => {
                    let hex = format!("{a}{b}");
                    u8::from_str_radix(&hex, 16).ok().map(|v| v as char)
                }
                _ => None,
            };
            match decoded {
                Some(d) => out.push(d),
                None => {
                    out.push('\\');
                    out.push('x');
                    if let Some(a) = hi {
                        out.push(a);
                    }
                    if let Some(b) = lo {
                        out.push(b);
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// `Navi 32 [Radeon RX 7700 XT / 7800 XT]` -> `Radeon RX 7700 XT / 7800 XT`;
/// names without the hwdb `Codename [Marketing]` shape pass through.
fn reduce_hwdb_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.ends_with(']')
        && let Some(open) = trimmed.rfind('[')
    {
        return trimmed[open + 1..trimmed.len() - 1].trim().to_string();
    }
    trimmed.to_string()
}

/// The registered "gpu" monitor.
pub struct Monitor {
    collector: Collector,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            collector: Collector::new(),
        }
    }

    pub fn new_with_collector(collector: Collector) -> Self {
        Self { collector }
    }
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

impl MonitorTrait for Monitor {
    fn name(&self) -> &'static str {
        "gpu"
    }

    fn snapshot(&self, ctx: &Ctx) -> Result<Value> {
        Ok(serde_json::to_value(self.collector.collect(ctx)?)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Ctx;

    const MIB: u64 = 1024 * 1024;

    /// A fake sysfs layout: `<base>/drm/cardN/device -> <base>/devices/<slot>`,
    /// `<base>/drivers/<driver>`, and a fake udev database under `<base>/udev`.
    struct FakeSysfs {
        base: PathBuf,
    }

    impl FakeSysfs {
        fn new(test: &str) -> Self {
            let base =
                std::env::temp_dir().join(format!("zerodyne-gpu-{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("drm")).unwrap();
            fs::create_dir_all(base.join("udev")).unwrap();
            Self { base }
        }

        fn drm_root(&self) -> PathBuf {
            self.base.join("drm")
        }

        fn udev_root(&self) -> PathBuf {
            self.base.join("udev")
        }

        fn collector(&self) -> Collector {
            Collector::with_roots(
                self.drm_root(),
                self.udev_root(),
                self.base.join("amdgpu.ids"),
            )
        }

        fn amdgpu_ids(&self, content: &str) {
            fs::write(self.base.join("amdgpu.ids"), content).unwrap();
        }

        #[allow(clippy::too_many_arguments)]
        fn card(
            &self,
            card: &str,
            slot: &str,
            vendor: &str,
            driver: &str,
            files: &[(&str, String)],
        ) -> PathBuf {
            let device = self.base.join("devices").join(slot);
            fs::create_dir_all(&device).unwrap();
            let driver_target = self.base.join("drivers").join(driver);
            fs::create_dir_all(&driver_target).unwrap();
            std::os::unix::fs::symlink(&driver_target, device.join("driver")).unwrap();
            fs::write(device.join("vendor"), format!("{vendor}\n")).unwrap();
            for (rel, content) in files {
                let path = device.join(rel);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, content).unwrap();
            }
            let card_dir = self.drm_root().join(card);
            fs::create_dir_all(&card_dir).unwrap();
            std::os::unix::fs::symlink(&device, card_dir.join("device")).unwrap();
            device
        }

        fn udev_model(&self, slot: &str, model: &str) {
            fs::write(
                self.udev_root().join(format!("+pci:{slot}")),
                format!("E:ID_MODEL_FROM_DATABASE={model}\n"),
            )
            .unwrap();
        }
    }

    impl Drop for FakeSysfs {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn mib(n: u64) -> String {
        format!("{}\n", n * MIB)
    }

    #[test]
    fn discrete_card_wins_and_units_convert() {
        let fx = FakeSysfs::new("discrete");
        // iGPU: small carve-out, power1_input only, in1_input present.
        fx.card(
            "card0",
            "0000:12:00.0",
            "0x1002",
            "amdgpu",
            &[
                ("device", "0x164e\n".to_string()),
                ("gpu_busy_percent", "0\n".to_string()),
                ("mem_info_vram_total", mib(512)),
                ("mem_info_vram_used", mib(25)),
                ("hwmon/hwmon0/temp1_input", "42000\n".to_string()),
                ("hwmon/hwmon0/power1_input", "37814000\n".to_string()),
                ("hwmon/hwmon0/in1_input", "1300\n".to_string()),
            ],
        );
        // dGPU: the metrics the shell actually stresses under.
        fx.card(
            "card1",
            "0000:03:00.0",
            "0x1002",
            "amdgpu",
            &[
                ("device", "0x747e\n".to_string()),
                ("gpu_busy_percent", "62\n".to_string()),
                ("mem_info_vram_total", mib(16368)),
                ("mem_info_vram_used", mib(2242)),
                ("hwmon/hwmon0/temp1_input", "54000\n".to_string()),
                ("hwmon/hwmon0/power1_average", "120000000\n".to_string()),
            ],
        );
        fx.udev_model("0000:03:00.0", "Navi 32 [Radeon RX 7700 XT / 7800 XT]");

        let st = fx.collector().collect(&Ctx::new()).unwrap();
        assert_eq!(st.name, "Radeon RX 7700 XT / 7800 XT");
        assert_eq!(st.util_pct, 62.0);
        assert_eq!(st.temp_c, 54.0);
        assert_eq!(st.power_w, 120.0);
        assert_eq!(st.vram_used_mb, 2242.0);
        assert_eq!(st.vram_total_mb, 16368.0);
        assert!((st.vram_pct - 2242.0 / 16368.0 * 100.0).abs() < 1e-9);
    }

    #[test]
    fn power_falls_back_to_input_and_name_to_pci_id() {
        let fx = FakeSysfs::new("fallback");
        fx.card(
            "card0",
            "0000:12:00.0",
            "0x1002",
            "amdgpu",
            &[
                ("device", "0x164e\n".to_string()),
                ("gpu_busy_percent", "7\n".to_string()),
                ("mem_info_vram_total", mib(512)),
                ("mem_info_vram_used", mib(256)),
                ("hwmon/hwmon0/temp1_input", "42000\n".to_string()),
                ("hwmon/hwmon0/power1_input", "37814000\n".to_string()),
            ],
        );

        let st = fx.collector().collect(&Ctx::new()).unwrap();
        assert_eq!(st.name, "AMD GPU (1002:164e)");
        assert_eq!(st.util_pct, 7.0);
        assert_eq!(st.temp_c, 42.0);
        assert!((st.power_w - 37.814).abs() < 1e-9);
        assert_eq!(st.vram_pct, 50.0);
    }

    #[test]
    fn product_name_wins_over_udev() {
        let fx = FakeSysfs::new("product");
        fx.card(
            "card1",
            "0000:03:00.0",
            "0x1002",
            "amdgpu",
            &[
                ("device", "0x747e\n".to_string()),
                ("product_name", "AMD Radeon RX 7800 XT\n".to_string()),
                ("mem_info_vram_total", mib(16368)),
            ],
        );
        fx.udev_model("0000:03:00.0", "Navi 32 [Radeon RX 7800 XT]");

        let st = fx.collector().collect(&Ctx::new()).unwrap();
        assert_eq!(st.name, "AMD Radeon RX 7800 XT");
    }

    #[test]
    fn amdgpu_ids_name_wins_over_udev() {
        let fx = FakeSysfs::new("ids");
        fx.card(
            "card1",
            "0000:03:00.0",
            "0x1002",
            "amdgpu",
            &[
                ("device", "0x747e\n".to_string()),
                ("revision", "0xc8\n".to_string()),
                ("mem_info_vram_total", mib(16368)),
            ],
        );
        fx.udev_model("0000:03:00.0", "Navi 32 [Radeon RX 7700 XT / 7800 XT]");
        fx.amdgpu_ids(
            "# comment\n747E,\tFF,\tAMD Radeon RX 7700 XT\n747E,\tC8,\tAMD Radeon RX 7800 XT\n",
        );

        let st = fx.collector().collect(&Ctx::new()).unwrap();
        assert_eq!(st.name, "AMD Radeon RX 7800 XT");
    }

    #[test]
    fn missing_metrics_degrade_to_zero() {
        let fx = FakeSysfs::new("sparse");
        fx.card(
            "card0",
            "0000:03:00.0",
            "0x1002",
            "amdgpu",
            &[("device", "0x747e\n".to_string())],
        );

        let st = fx.collector().collect(&Ctx::new()).unwrap();
        assert_eq!(st.name, "AMD GPU (1002:747e)");
        assert_eq!(st.util_pct, 0.0);
        assert_eq!(st.temp_c, 0.0);
        assert_eq!(st.power_w, 0.0);
        assert_eq!(st.vram_total_mb, 0.0);
        assert_eq!(st.vram_pct, 0.0);
    }

    #[test]
    fn no_amdgpu_device_is_an_error() {
        let fx = FakeSysfs::new("none");
        fx.card("card0", "0000:00:02.0", "0x8086", "i915", &[]);
        fx.card(
            "card1",
            "0000:03:00.0",
            "0x1002",
            "radeon",
            &[("gpu_busy_percent", "5\n".to_string())],
        );
        assert!(fx.collector().collect(&Ctx::new()).is_err());
    }

    #[test]
    fn monitor_name_and_snapshot_shape() {
        let fx = FakeSysfs::new("shape");
        fx.card(
            "card1",
            "0000:03:00.0",
            "0x1002",
            "amdgpu",
            &[
                ("device", "0x747e\n".to_string()),
                ("gpu_busy_percent", "62\n".to_string()),
                ("mem_info_vram_total", mib(16368)),
                ("mem_info_vram_used", mib(2242)),
                ("hwmon/hwmon0/temp1_input", "54000\n".to_string()),
                ("hwmon/hwmon0/power1_average", "120000000\n".to_string()),
            ],
        );
        let m = Monitor::new_with_collector(fx.collector());
        assert_eq!(m.name(), "gpu");
        let v = m.snapshot(&Ctx::new()).unwrap();
        assert_eq!(v["name"], "AMD GPU (1002:747e)");
        assert_eq!(v["util_pct"].as_f64(), Some(62.0));
        assert_eq!(v["temp_c"].as_f64(), Some(54.0));
        assert_eq!(v["power_w"].as_f64(), Some(120.0));
        assert_eq!(v["vram_used_mb"].as_f64(), Some(2242.0));
        assert_eq!(v["vram_total_mb"].as_f64(), Some(16368.0));
        assert!(v["vram_pct"].is_number());
    }

    #[test]
    fn reads_real_sysfs_when_present() {
        // Tolerate GPU-less environments; validate against live sysfs here.
        let c = Collector::new();
        match c.collect(&Ctx::new()) {
            Ok(st) => {
                assert!(
                    st.vram_total_mb > 0.0,
                    "live GPU should report VRAM: {st:?}"
                );
                assert!(
                    (0.0..=100.0).contains(&st.util_pct),
                    "util in range: {st:?}"
                );
                assert!(!st.name.is_empty());
                if Path::new(AMDGPU_IDS).exists() {
                    assert!(
                        st.name.starts_with("AMD Radeon"),
                        "live name should resolve via amdgpu.ids: {st:?}"
                    );
                }
            }
            Err(e) => eprintln!("skipping live GPU check: {e}"),
        }
    }
}
