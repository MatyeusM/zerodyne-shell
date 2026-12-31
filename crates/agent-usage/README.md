# Local agent usage

Run `cargo run -p zerodyne-core --example agent_usage` from the workspace
to inspect a snapshot without starting the shell. The core monitor
`agent-usage` caches results for up to 60 seconds or until local midnight.
There is no background polling, network access or separate usage database.

Codex reads JSONL under `CODEX_HOME` (default `~/.codex`), including archived
sessions. OpenCode requires the SQLite CLI with JSON support and reads
`OPENCODE_DB` or the database under `$XDG_DATA_HOME/opencode` in read-only
mode. The report excludes conversations, file paths and session identifiers.

The combined counters cover today and the current week from Monday at
local midnight. Each app also reports seven local dates and per-model
totals. Totals include cache reads and writes. Output includes reasoning.
These are local activity counts and may include automated reviews.
Check each source's status when `combined.complete` is false. Missing,
unavailable or partial histories can understate usage.

Codex percentages come from the last recorded quota observation. Check
`observed_at` and hide windows past `resets_at` (Unix seconds). These windows
have independent reset schedules. OpenCode quota is unknown.

The performance panel requests usage while open. Its Codex bar shows weekly
capacity remaining. The bright portion estimates how much can be used in
the current five-hour window, capped at the weekly remainder. The reset
label follows whichever window has less capacity left as a percentage.

The estimate uses the last five qualifying pairs of reset windows from
local logs. Each needs a change of at least 20 percentage points in
five-hour usage. At least three consistent samples covering a combined
100 percentage points are required. The estimate disappears when samples
disagree or the five-hour observation expires. Removing session history
also removes the corresponding observations.
