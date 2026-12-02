//! Idle kernel hibernation: a published kernel nobody has used for the idle
//! TTL flushes its namespace snapshot and exits; the next `ensure()` boots a
//! replacement gated on that flush and restores the snapshot.
//!
//! One watcher task per published kernel. It holds only weak references, so
//! it never keeps a provisioner or a kernel alive, and it stands down as soon
//! as its kernel is no longer the published one (a stop, kill, dispose, or a
//! defunct kernel replaced). The claim reads the activity stamp `ensure()`
//! writes under the same lock, so a caller handed the kernel is never
//! hibernated under it.

use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::time::Instant;

use super::ProvisionerInner;
use crate::kernel::cancellation::AbortSignal;
use crate::kernel::manager::{Inner as KernelInner, ReplKernelManager};

/// The progress stage an `ensure()` reports when it joins an in-flight
/// hibernation, before the revival boot's own stages.
#[allow(dead_code)]
pub(super) const REVIVE_MESSAGE: &str = "Restarting the hibernated Python kernel...";

const IDLE_TTL_ENV: &str = "PRIME_AGENT_KERNEL_IDLE_TTL_SECS";

/// Idle TTL applied when neither the option nor the environment sets one:
/// long enough that a reading or thinking turn never looks idle, short
/// enough that an abandoned session releases its interpreter.
const DEFAULT_IDLE_TTL_SECS: u64 = 30 * 60;

/// Ceiling on a configured idle TTL (a day).
const MAX_IDLE_TTL_SECS: u64 = 24 * 60 * 60;

/// The idle TTL, or `None` when hibernation is disabled. A numeric
/// environment value wins over the option, the option over the default; `0`
/// disables, and anything longer than a day is clamped to a day.
fn idle_ttl(option: Option<u64>, env_value: Option<&str>) -> Option<Duration> {
    let secs = env_value
        .and_then(|value| value.trim().parse::<u64>().ok())
        .or(option)
        .unwrap_or(DEFAULT_IDLE_TTL_SECS)
        .min(MAX_IDLE_TTL_SECS);
    (secs > 0).then(|| Duration::from_secs(secs))
}

/// Start watching a just-published kernel for idleness. A no-op for an
/// ephemeral session (nothing to revive into) or a disabled TTL.
pub(super) fn watch_idle_kernel(inner: &Arc<ProvisionerInner>, manager: &ReplKernelManager) {
    if inner.options.snapshot_dir.is_none() {
        return;
    }
    let env_value = std::env::var(IDLE_TTL_ENV).ok();
    let Some(ttl) = idle_ttl(inner.options.idle_hibernate_secs, env_value.as_deref()) else {
        return;
    };
    tokio::spawn(hibernate_when_idle(
        Arc::downgrade(inner),
        Arc::downgrade(&manager.inner),
        ttl,
        inner.dispose_signal.clone(),
    ));
}

/// Sleep until the watched kernel has been unused for `ttl`, then flush and
/// shut it down. Returns early once the kernel is no longer the published
/// one or the provisioner is disposed.
async fn hibernate_when_idle(
    provisioner: Weak<ProvisionerInner>,
    kernel: Weak<KernelInner>,
    ttl: Duration,
    dispose: AbortSignal,
) {
    let inner = loop {
        let deadline = {
            let Some(inner) = provisioner.upgrade() else {
                return;
            };
            let watched = super::owner::lock(&inner.state)
                .manager()
                .filter(|live| std::ptr::eq(Arc::as_ptr(&live.inner), kernel.as_ptr()));
            let Some(manager) = watched else {
                return;
            };
            let now = Instant::now();
            let last_activity = *super::owner::lock(&inner.last_activity);
            let deadline = last_activity + ttl;
            if deadline > now {
                deadline
            } else if !manager.is_running()
                || manager.background_bash_handle_count() > 0
                || manager.has_pending_host_requests()
                || inner.in_flight.load(std::sync::atomic::Ordering::SeqCst) > 0
            {
                // Busy work counts as use: the TTL restarts when it ends.
                *super::owner::lock(&inner.last_activity) = now;
                now + ttl
            } else {
                break inner;
            }
        };
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => {}
            () = dispose.cancelled() => return,
        }
    };
    let (done, stopped) = tokio::sync::oneshot::channel();
    if inner
        .commands
        .send(super::owner::Command::Stop {
            snapshot: true,
            done,
        })
        .is_ok()
    {
        let _ = stopped.await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_ttl_prefers_the_environment_then_the_option_then_the_default() {
        let resolved: Vec<Option<Duration>> = [
            (None, None),
            (Some(90), None),
            (Some(0), None),
            (Some(90), Some(" 5 ")),
            (Some(90), Some("0")),
            (None, Some("soon")),
            (Some(u64::MAX), None),
        ]
        .into_iter()
        .map(|(option, env_value)| idle_ttl(option, env_value))
        .collect();
        assert_eq!(
            resolved,
            vec![
                Some(Duration::from_secs(DEFAULT_IDLE_TTL_SECS)),
                Some(Duration::from_secs(90)),
                None,
                Some(Duration::from_secs(5)),
                None,
                Some(Duration::from_secs(DEFAULT_IDLE_TTL_SECS)),
                Some(Duration::from_secs(MAX_IDLE_TTL_SECS)),
            ]
        );
    }
}
