use super::*;

fn token() -> &'static str {
    "123456:abcdefghijklmnopqrstuvwxyz"
}

#[tokio::test]
async fn telegram_config_persists_without_exposing_the_token() {
    let ctx = test_support::context().await;
    let (status, value) = call(&ctx, Method::GET, "/api/integrations/telegram", None).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["token_configured"], false);
    assert_eq!(value["config"]["enabled"], false);

    let (status, value) = call(
        &ctx,
        Method::PUT,
        "/api/integrations/telegram",
        Some(json!({
            "enabled": false,
            "token": token(),
            "allowlist": ["123456", "@rafa", "123456"],
            "agent": ""
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["token_configured"], true);
    assert_eq!(value["config"]["agent"], "build");
    assert_eq!(value["config"]["allowlist"].as_array().unwrap().len(), 2);
    assert!(value.get("token").is_none());

    let (status, value) = call(
        &ctx,
        Method::GET,
        &format!("/api/channels/bots?workspace_id={}", ctx.workspace_id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let bot_id = value
        .as_array()
        .expect("bots")
        .first()
        .and_then(|bot| bot["id"].as_str())
        .expect("bot id")
        .to_string();
    let stored = ctx
        .state
        .secrets
        .get("channel_bot", &bot_id)
        .expect("secret")
        .expect("stored");
    assert_eq!(stored, token());
    let legacy = ctx
        .state
        .secrets
        .get("telegram", "bot_token")
        .expect("secret");
    assert!(legacy.is_none());

    let (status, value) = call(
        &ctx,
        Method::PUT,
        "/api/integrations/telegram",
        Some(json!({
            "enabled": false,
            "clear_token": true,
            "allowlist": [],
            "agent": "build"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["token_configured"], false);
    assert!(
        ctx.state
            .secrets
            .get("channel_bot", &bot_id)
            .expect("secret")
            .is_none()
    );
}

#[tokio::test]
async fn telegram_facade_uses_workspace_bot_and_allows_empty_allowlist() {
    let ctx = test_support::context().await;
    let (status, value) = call(
        &ctx,
        Method::PUT,
        "/api/integrations/telegram",
        Some(json!({
            "enabled": false,
            "token": token(),
            "allowlist": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["token_configured"], true);
    assert_eq!(value["config"]["allowlist"].as_array().unwrap().len(), 0);
    assert_eq!(value["bridge_running"], false);

    let (status, value) = call(
        &ctx,
        Method::PUT,
        "/api/integrations/telegram",
        Some(json!({
            "enabled": true,
            "clear_token": true,
            "allowlist": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["bridge_running"], false);
    assert!(
        value["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("token"),
        "{value}"
    );
}

#[tokio::test]
async fn telegram_rejects_malformed_tokens() {
    let ctx = test_support::context().await;
    let (status, value) = call(
        &ctx,
        Method::PUT,
        "/api/integrations/telegram",
        Some(json!({
            "enabled": false,
            "token": "not-a-token",
            "allowlist": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
}
