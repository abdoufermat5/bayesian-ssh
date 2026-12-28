use super::*;

// ---------------------------------------------------------------- http

/// Shared by the auth middleware and the background watcher.
pub struct GatewayState {
    pub verifier: TokenVerifier,
    /// Set when the agent was removed or its team access is gone: every call is refused.
    pub revoked: AtomicBool,
}

impl GatewayState {
    pub fn new(verifier: TokenVerifier) -> Arc<Self> {
        Arc::new(Self {
            verifier,
            revoked: AtomicBool::new(false),
        })
    }
}

pub(super) fn json_error(status: StatusCode, msg: &str) -> Response {
    let mut r = (status, Json(serde_json::json!({ "error": msg }))).into_response();
    if status == StatusCode::UNAUTHORIZED {
        r.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            "Bearer"
                .parse()
                .unwrap_or_else(|_| header::HeaderValue::from_static("Bearer")),
        );
    }
    r
}

async fn auth(State(state): State<Arc<GatewayState>>, mut req: Request, next: Next) -> Response {
    let Some(token) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
    else {
        return json_error(StatusCode::UNAUTHORIZED, "missing bearer token");
    };
    let now = chrono::Utc::now().timestamp();
    match state.verifier.verify(token, now) {
        Ok(claims) => {
            if state.revoked.load(Ordering::Relaxed) {
                return json_error(StatusCode::FORBIDDEN, "this agent has been revoked");
            }
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(e) => {
            tracing::warn!("gateway: rejected a token: {e}");
            json_error(StatusCode::UNAUTHORIZED, &e.to_string())
        }
    }
}

/// `/healthz` is open; everything under `/mcp` needs a valid token.
pub fn router(state: Arc<GatewayState>, mcp: Router) -> Router {
    let protected = mcp.layer(middleware::from_fn_with_state(state, auth));
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .nest("/mcp", protected)
}
