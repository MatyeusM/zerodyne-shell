use crate::runner::{Ctx, OutputRunner, Runner};
use std::time::Duration;

#[derive(Default)]
pub struct Monitor(zerodyne_agent_usage::Collector);

impl super::Monitor for Monitor {
    fn name(&self) -> &'static str {
        "agent-usage"
    }

    fn snapshot(&self, ctx: &Ctx) -> anyhow::Result<serde_json::Value> {
        let budget = ctx.with_timeout(Duration::from_secs(8));
        self.0.snapshot(
            || ctx.is_cancelled(),
            || budget.is_cancelled(),
            |args| OutputRunner::default().run(ctx, "sqlite3", args),
        )
    }
}
