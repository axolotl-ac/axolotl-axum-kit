use application::identity::entities::account;
use axum::http::{Method, StatusCode, header};
use axum_test::TestServer;
use kit::{bootstrap::bootstrap, http::build_router};
use sea_orm::{EntityTrait, QuerySelect, TransactionTrait};
use serde_json::{Value, json};
use test_support::TestDatabase;

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-api"]
async fn allowed_origins_can_read_authentication_limits_and_preflight() -> anyhow::Result<()> {
    let database = TestDatabase::create().await?;
    let mut settings = crate::support::settings(&database)?;
    settings.identity.authentication_client_limit_per_minute = 1;
    let origin = settings.http.allowed_origins[0].clone();
    let app = bootstrap(&settings).await?;
    let server = TestServer::new(build_router(app.clone(), settings.http));
    let path = "/api/v1/auth/login";
    let preflight = server
        .method(Method::OPTIONS, path)
        .add_header(header::ORIGIN, &origin)
        .add_header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .await;
    preflight.assert_status_ok();
    assert_eq!(
        preflight.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        origin
    );
    assert!(preflight.headers().contains_key("x-request-id"));
    let untrusted = server
        .post(path)
        .add_header(header::ORIGIN, "https://untrusted.example")
        .json(&json!({}))
        .await;
    untrusted.assert_status_forbidden();
    assert!(
        !untrusted
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );

    let login = || {
        server
            .post(path)
            .add_header(header::ORIGIN, &origin)
            .json(&json!({}))
    };
    login().await.assert_status_bad_request();
    let limited = login().await;
    limited.assert_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.json::<Value>()["error"]["code"], "rate_limited");
    assert_eq!(limited.headers()[header::RETRY_AFTER], "60");
    assert_eq!(
        limited.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        origin
    );
    assert_eq!(
        limited.headers()[header::ACCESS_CONTROL_ALLOW_CREDENTIALS],
        "true"
    );
    let exposed = limited.headers()[header::ACCESS_CONTROL_EXPOSE_HEADERS].to_str()?;
    for field in ["retry-after", "x-request-id"] {
        assert!(
            exposed
                .split(',')
                .any(|name| name.trim().eq_ignore_ascii_case(field))
        );
    }
    app.close().await?;
    database.finish().await
}

#[tokio::test]
#[ignore = "requires PostgreSQL; run just test-api"]
async fn allowed_origins_can_read_busy_and_timeout_errors() -> anyhow::Result<()> {
    let database = TestDatabase::create().await?;
    let mut settings = crate::support::settings(&database)?;
    settings.http.max_concurrent_requests = 1;
    settings.http.timeout_seconds = 2;
    let origin = settings.http.allowed_origins[0].clone();
    let app = bootstrap(&settings).await?;
    let (actor, credentials) = database.verified_account(&app.identity).await?;
    let server = TestServer::new(build_router(app.clone(), settings.http));

    let blocker = database.connection.begin().await?;
    account::Entity::find_by_id(actor.account_id())
        .lock_exclusive()
        .one(&blocker)
        .await?;
    let slow = async {
        server
            .get("/api/v1/sessions")
            .add_header(header::ORIGIN, &origin)
            .add_header(
                header::AUTHORIZATION,
                format!("Bearer {}", credentials.token),
            )
            .await
    };
    let immediate = async {
        database.wait_for_blocked_queries("%accounts%", 1).await?;
        Ok::<_, anyhow::Error>(
            server
                .get("/health/live")
                .add_header(header::ORIGIN, &origin)
                .await,
        )
    };
    let (timeout, busy) = tokio::join!(slow, immediate);
    blocker.commit().await?;
    let busy = busy?;
    timeout.assert_status(StatusCode::REQUEST_TIMEOUT);
    busy.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    for (response, code) in [(&timeout, "request_timeout"), (&busy, "busy")] {
        let body = response.json::<Value>();
        assert_eq!(body["error"]["code"], code);
        assert_eq!(
            body["request_id"],
            response.headers()["x-request-id"].to_str()?
        );
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            origin
        );
    }
    server
        .get("/health/live")
        .await
        .assert_status(StatusCode::NO_CONTENT);
    app.close().await?;
    database.finish().await
}
