//! Live updates: every change of the store wakes the open pages, which read their view again.

use crate::App;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

pub(super) async fn events(
    State(app): State<Arc<App>>,
) -> Sse<impl stream::Stream<Item = Result<Event, Infallible>>> {
    let receiver = app.store.subscribe();
    let stream = stream::unfold(receiver, |mut receiver| async move {
        let event = match receiver.recv().await {
            Ok(()) | Err(RecvError::Lagged(_)) => Event::default().event("change").data("1"),
            Err(RecvError::Closed) => return None,
        };
        Some((Ok::<_, Infallible>(event), receiver))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("ping"))
}
