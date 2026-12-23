//! Request-scoped cancellation on client disconnect (Issue #965).
//!
//! Hyper drops a handler future when the client goes away, which can cut a
//! handler off at *any* `.await` — including halfway through an on-chain
//! submission. [`run_detached`] moves the handler body onto its own task so
//! that dropping the request never interrupts it, and hands the body a
//! [`Disconnect`] signal. The body opts in to cancellation only around the
//! awaits that are safe to abandon (MPC prepare / prove); everything after the
//! irreversible commit point runs to completion regardless.

use axum::http::StatusCode;
use prometheus::{IntCounterVec, Opts, Registry};
use std::future::Future;
use std::sync::LazyLock;
use tokio::sync::oneshot;

/// Non-standard "client closed request" status (nginx convention). The client
/// is gone, so nobody sees it; it marks the outcome as cancelled.
pub const CLIENT_CLOSED_REQUEST: u16 = 499;

pub fn client_closed() -> StatusCode {
    StatusCode::from_u16(CLIENT_CLOSED_REQUEST).expect("499 is a valid status code")
}

pub static REQUEST_OUTCOMES: LazyLock<IntCounterVec> = LazyLock::new(|| {
    IntCounterVec::new(
        Opts::new(
            "coordinator_request_outcomes_total",
            "MPC request handlers by outcome: completed, or cancelled because the client disconnected before the commit point.",
        ),
        &["phase", "outcome"],
    )
    .expect("valid metric definition")
});

pub fn register(registry: &Registry) -> prometheus::Result<()> {
    registry.register(Box::new(REQUEST_OUTCOMES.clone()))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Cancelled;

/// Fires once the request that started the body has been dropped.
pub struct Disconnect {
    rx: oneshot::Receiver<()>,
    fired: bool,
}

impl Disconnect {
    /// Run `fut` unless the client disconnects first. Use only for work that
    /// is safe to abandon; never wrap an on-chain submission or ledger write.
    pub async fn until<T>(&mut self, fut: impl Future<Output = T>) -> Result<T, Cancelled> {
        if self.fired {
            return Err(Cancelled);
        }
        let rx = &mut self.rx;
        let out = tokio::select! {
            biased;
            _ = rx => None,
            v = fut => Some(v),
        };
        match out {
            Some(v) => Ok(v),
            None => {
                self.fired = true;
                Err(Cancelled)
            }
        }
    }
}

/// Run a handler body on a detached task, cancelling its guarded awaits when
/// the request future is dropped, and count the outcome under `phase`.
pub async fn run_detached<T, Fut>(
    phase: &'static str,
    body: impl FnOnce(Disconnect) -> Fut,
) -> Result<T, StatusCode>
where
    Fut: Future<Output = Result<T, StatusCode>> + Send + 'static,
    T: Send + 'static,
{
    // The sender is never used to send: dropping it (with this future) is the signal.
    let (tx, rx) = oneshot::channel::<()>();
    let task = body(Disconnect { rx, fired: false });
    let handle = tokio::spawn(async move {
        let result = task.await;
        let outcome = match &result {
            Err(s) if s.as_u16() == CLIENT_CLOSED_REQUEST => "cancelled",
            _ => "completed",
        };
        REQUEST_OUTCOMES.with_label_values(&[phase, outcome]).inc();
        result
    });
    let result = handle
        .await
        .unwrap_or(Err(StatusCode::INTERNAL_SERVER_ERROR));
    drop(tx);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    fn count(phase: &str, outcome: &str) -> u64 {
        REQUEST_OUTCOMES.with_label_values(&[phase, outcome]).get()
    }

    async fn wait_for(cond: impl Fn() -> bool) {
        for _ in 0..200 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("condition not reached within 2s");
    }

    #[tokio::test]
    async fn connected_request_completes_and_counts_completed() {
        let result = run_detached("t_complete", |mut d| async move {
            d.until(async { 7 }).await.map_err(|_| client_closed())
        })
        .await;
        assert_eq!(result, Ok(7));
        assert_eq!(count("t_complete", "completed"), 1);
        assert_eq!(count("t_complete", "cancelled"), 0);
    }

    #[tokio::test]
    async fn handler_error_counts_as_completed_not_cancelled() {
        let result: Result<(), StatusCode> =
            run_detached("t_error", |_| async { Err(StatusCode::BAD_GATEWAY) }).await;
        assert_eq!(result, Err(StatusCode::BAD_GATEWAY));
        assert_eq!(count("t_error", "completed"), 1);
        assert_eq!(count("t_error", "cancelled"), 0);
    }

    #[tokio::test]
    async fn disconnect_stops_guarded_downstream_work() {
        let reached_after = Arc::new(AtomicBool::new(false));
        let flag = reached_after.clone();
        let req = tokio::spawn(run_detached("t_cancel", move |mut d| async move {
            d.until(tokio::time::sleep(Duration::from_secs(30)))
                .await
                .map_err(|_| client_closed())?;
            flag.store(true, Ordering::SeqCst);
            Ok(())
        }));
        tokio::time::sleep(Duration::from_millis(20)).await;
        req.abort(); // the client went away

        wait_for(|| count("t_cancel", "cancelled") == 1).await;
        assert!(!reached_after.load(Ordering::SeqCst));
        assert_eq!(count("t_cancel", "completed"), 0);
    }

    #[tokio::test]
    async fn disconnect_during_commit_does_not_interrupt_it() {
        let committed = Arc::new(AtomicBool::new(false));
        let flag = committed.clone();
        let req = tokio::spawn(run_detached("t_commit", move |mut d| async move {
            d.until(async {}).await.map_err(|_| client_closed())?;
            // Irreversible commit: deliberately not guarded.
            tokio::time::sleep(Duration::from_millis(100)).await;
            flag.store(true, Ordering::SeqCst);
            Ok(())
        }));
        tokio::time::sleep(Duration::from_millis(20)).await;
        req.abort();

        wait_for(|| committed.load(Ordering::SeqCst)).await;
        wait_for(|| count("t_commit", "completed") == 1).await;
        assert_eq!(count("t_commit", "cancelled"), 0);
    }

    #[tokio::test]
    async fn signal_stays_fired_for_later_guards() {
        let req = tokio::spawn(run_detached("t_sticky", move |mut d| async move {
            let first = d.until(tokio::time::sleep(Duration::from_secs(30))).await;
            assert_eq!(first, Err(Cancelled));
            assert_eq!(d.until(async {}).await, Err(Cancelled));
            Err::<(), _>(client_closed())
        }));
        tokio::time::sleep(Duration::from_millis(20)).await;
        req.abort();
        wait_for(|| count("t_sticky", "cancelled") == 1).await;
    }

    /// End to end: a real HTTP client disconnect through axum/hyper.
    #[tokio::test]
    async fn real_client_disconnect_cancels_handler() {
        use axum::{routing::get, Router};

        async fn slow() -> Result<&'static str, StatusCode> {
            run_detached("t_http", |mut d| async move {
                d.until(tokio::time::sleep(Duration::from_secs(30)))
                    .await
                    .map_err(|_| client_closed())?;
                Ok("done")
            })
            .await
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/slow", get(slow)))
                .await
                .unwrap()
        });

        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        assert!(client
            .get(format!("http://{addr}/slow"))
            .send()
            .await
            .is_err());

        wait_for(|| count("t_http", "cancelled") == 1).await;
        assert_eq!(count("t_http", "completed"), 0);
    }
}
