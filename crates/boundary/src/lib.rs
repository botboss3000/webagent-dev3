//! Build-time boundaries between crates.
//!
//! Rust compiles an `async fn` body (and every closure) again in each crate that awaits
//! it, and copies it into every codegen unit there that calls it. Without boundaries the
//! top-level package therefore compiled the bodies of everything it awaited, however the
//! code was split into crates (profile: work/broker-monitoring/root-compile-profile.md).
//!
//! The rule:
//! - A boundary function wraps its body with [`future`] and returns
//!   `impl Future<Output = T> + Send + 'a`; callers `.await` it the same way in both modes:
//!
//!   ```ignore
//!   pub fn connect<'a>(path: &'a Path) -> impl Future<Output = Result<Pool>> + Send + 'a {
//!       webagent_boundary::future(connect_body(path))
//!   }
//!   async fn connect_body(path: &Path) -> Result<Pool> { /* unchanged */ }
//!   ```
//! - Only on database, file, network or process paths, called at most once per request,
//!   tool call or run step. Never in tight loops, per-row or per-token paths.
//! - With the `dev-boundaries` feature (development releases, tests and checks) the future
//!   is boxed, so its body compiles once, inside its own crate. Without it (stable
//!   releases) [`future`] is the identity and [`spawn`] is `tokio::spawn`: the app compiles
//!   and inlines exactly as if the boundary were not there.
//! - Both modes compile on every release: the broker's core check and live check build
//!   without default features (off); the test compile uses default features (on).

use std::future::Future;
use std::pin::Pin;

/// A boxed, type-erased future.
pub type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A boundary future: boxed with `dev-boundaries`, the future itself without.
#[cfg(feature = "dev-boundaries")]
pub fn future<'a, F>(future: F) -> Boxed<'a, F::Output>
where
    F: Future + Send + 'a,
{
    Box::pin(future)
}

/// A boundary future: boxed with `dev-boundaries`, the future itself without.
#[cfg(not(feature = "dev-boundaries"))]
#[inline(always)]
pub fn future<F>(future: F) -> F
where
    F: Future + Send,
{
    future
}

/// Always boxed, in both modes: for call sites that box anyway (for example to keep a
/// large dispatch future's stack frame small). Around a boundary function in development
/// mode this adds one small box per call; stable releases box exactly once.
pub fn boxed<'a, F>(future: F) -> Boxed<'a, F::Output>
where
    F: Future + Send + 'a,
{
    Box::pin(future)
}

/// `tokio::spawn`, with the task type erased under `dev-boundaries` so every spawn site
/// shares one task implementation per output type.
#[cfg(feature = "dev-boundaries")]
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(Box::pin(future) as Boxed<'static, F::Output>)
}

/// `tokio::spawn`, with the task type erased under `dev-boundaries` so every spawn site
/// shares one task implementation per output type.
#[cfg(not(feature = "dev-boundaries"))]
#[inline(always)]
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(future)
}

#[cfg(test)]
mod tests {
    async fn double(value: u32) -> u32 {
        value * 2
    }

    #[tokio::test]
    async fn boundary_futures_resolve_in_this_mode() {
        assert_eq!(super::future(double(2)).await, 4);
        assert_eq!(super::boxed(double(3)).await, 6);
        assert_eq!(super::spawn(double(4)).await.ok(), Some(8));
    }
}
