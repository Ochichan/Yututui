//! Shared terminal liveness and output timeouts; vendored fork parser limits match these in PATCHES.md.

use std::time::Duration;

pub(crate) const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(500);
pub(crate) const OWNER_PROBE_INTERVAL: Duration = Duration::from_millis(2_500);
pub(crate) const OWNER_PROBE_TIMEOUT: Duration = Duration::from_millis(500);
pub(crate) const LIVENESS_OUTPUT_GATE_TIMEOUT: Duration = Duration::from_millis(1_000);
pub(crate) const CPR_TOTAL_TIMEOUT: Duration = Duration::from_millis(2_000);
pub(crate) const CPR_WRITE_TIMEOUT: Duration = Duration::from_millis(500);
pub(crate) const AMBIGUOUS_CONFIRMATIONS: u8 = 2;
pub(crate) const AMBIGUOUS_RETRY_INTERVAL: Duration = Duration::from_millis(250);
pub(crate) const HARD_WATCHDOG_TIMEOUT: Duration = Duration::from_millis(8_000);
pub(crate) const STARTUP_LIVENESS_REPORT_TIMEOUT: Duration = Duration::from_millis(8_250);

pub(crate) const OWNER_OUTPUT_TIMEOUT: Duration = Duration::from_millis(7_000);
pub const STARTUP_OUTPUT_TIMEOUT: Duration = Duration::from_millis(3_000);
pub(crate) const NORMAL_RESTORE_TIMEOUT: Duration = Duration::from_millis(1_000);
pub(crate) const EMERGENCY_RESTORE_TIMEOUT: Duration = Duration::from_millis(150);
pub(crate) const HARD_EXIT_QUERY_QUIESCE_TIMEOUT: Duration = Duration::from_millis(1_500);
// Literal because Duration::add is not const-stable on the MSRV.
pub(crate) const HARD_EXIT_TOTAL_TIMEOUT: Duration = Duration::from_millis(1_650);
pub(crate) const NOTIFICATION_OUTPUT_TIMEOUT: Duration = Duration::from_millis(1_000);

// Mirrors the protected values in the vendored crossterm Unix parser.
pub(crate) const GENERIC_PENDING_INPUT_IDLE: Duration = Duration::from_millis(1_000);
pub(crate) const ESCAPE_PENDING_INPUT_IDLE: Duration = Duration::from_millis(100);
pub(crate) const PASTE_PENDING_INPUT_IDLE: Duration = Duration::from_millis(3_000);
pub(crate) const PASTE_MAX_BYTES: usize = 16 * 1024 * 1024;
