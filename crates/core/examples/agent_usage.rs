//! Inspect aggregate counters without running a Wayland shell.
fn main() -> anyhow::Result<()> {
    let core = zerodyne_core::Core::new();
    let report = core.status("agent-usage").map_err(anyhow::Error::msg)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
