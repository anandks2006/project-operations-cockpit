use crate::api;
use crate::auth;
use crate::state::AppState;
use axum::middleware;
use axum::routing::{get, post};
use axum::Router;
use std::sync::Arc;
use tower_http::trace::TraceLayer;

pub fn router(state: Arc<AppState>) -> Router {
    let protected = api::routes().route_layer(middleware::from_fn_with_state(
        state.clone(),
        auth::require_auth,
    ));
    Router::new()
        .route("/", get(crate::ui::index))
        .route("/app.js", get(crate::ui::app_js))
        .route("/styles.css", get(crate::ui::styles))
        .route("/vendor/xterm.js", get(crate::ui::xterm_js))
        .route("/vendor/xterm.css", get(crate::ui::xterm_css))
        .route("/vendor/xterm-addon-fit.js", get(crate::ui::xterm_fit_js))
        // Public: liveness/schema facts and the sign-in endpoints. Everything
        // else under /api requires a valid operator session.
        .route("/api/health", get(api::health))
        .route("/api/auth/status", get(auth::status))
        .route("/api/auth/setup", post(auth::setup))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/logout", post(auth::logout))
        // Peer-to-peer sync is machine-to-machine and uses a shared peer
        // token, not an operator session.
        .route("/api/sync/peer", post(crate::sync_api::peer_exchange))
        .nest("/api", protected)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
