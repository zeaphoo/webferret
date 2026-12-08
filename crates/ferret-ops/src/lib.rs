//! The ops verbs: `status`, `health`, `doctor`, `verify`, `warmup`.
//!
//! Four questions, four answers, and one rule they share: **an absent capability says so**. This
//! build has no search sidecar, no cross-encoder, no embedding model and no `init` command, and each
//! of those is a state a caller can act on. The alternative — reporting the reference's success
//! value for a subsystem that is not installed — produces a status screen that reads better than the
//! system it describes, which is the one thing an ops command must not do.
//!
//! The reference's shapes are kept field for field (`m9-ops-verbs` captures `o01`–`o04`), so a
//! caller's parser works against either implementation. The *values* differ exactly where the
//! capability sets differ, and `doctor`/`verify` name the missing piece in `detail` rather than
//! returning an empty list.

pub mod agents;
pub mod doctor;
pub mod health;
pub mod status;
pub mod verify;
pub mod warmup;

pub use agents::{ConnectedAgent, home_dir, read_connected_agents};
pub use doctor::{Check, DoctorReport, Fix, FixAction, doctor};
pub use health::{HealthProbe, HealthReport, probe_daemon};
pub use status::{CacheTotals, StatusBag, cache_totals, format_status, status, status_with_home};
pub use verify::{Capability, VerifyReport, verify};
pub use warmup::{Warmup, WarmupCheck, warmup};
