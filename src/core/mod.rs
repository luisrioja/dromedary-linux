//! Pieces with no UI: networking, settings, translations and formatting.

pub mod config;
pub mod format;
pub mod http;
pub mod i18n;
pub mod secrets;

use std::sync::LazyLock;
use tokio::runtime::Runtime;

/// Network, disk and image work runs here so the GTK thread only ever builds widgets.
pub static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .thread_name("dromedary-io")
        .enable_all()
        .build()
        .expect("tokio runtime")
});

/// Runs a future on the background runtime. Dropping the returned future cancels the work,
/// so leaving a screen also stops its requests.
pub async fn background<F>(future: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    struct Abort<T>(tokio::task::JoinHandle<T>);
    impl<T> Drop for Abort<T> {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let mut task = Abort(RUNTIME.spawn(future));
    match (&mut task.0).await {
        Ok(output) => output,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    }
}
