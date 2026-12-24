//! The experience score: 100 minus reasons. LANE D.

use crate::api::AppState;

/// `GET /api/score`.
pub fn routes() -> axum::Router<AppState> {
    axum::Router::new()
}
