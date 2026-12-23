use super::format::{interaction_markup, parse_selected_options};
use super::http::{resolve_interaction_callback, resolve_permission_callback};
use super::*;
use opendesk_storage::repos::interactions;

#[test]
fn parses_interaction_replies_and_options() {
    assert_eq!(
        parse_interaction_reply("#1a2b3c4d 2"),
        Some(("1a2b3c4d", "2"))
    );
    assert_eq!(parse_interaction_reply("texto normal"), None);
    assert_eq!(parse_interaction_reply("#abc 1"), None);
    let options = vec!["Aprovar".to_string(), "Rejeitar".to_string()];
    assert_eq!(
        parse_selected_options("2", &options, false),
        vec!["Rejeitar".to_string()]
    );
    assert_eq!(
        parse_selected_options("1,2", &options, true),
        vec!["Aprovar".to_string(), "Rejeitar".to_string()]
    );
    assert!(parse_selected_options("9", &options, false).is_empty());
    assert_eq!(short_id("1234567890"), "12345678");
}

#[test]
fn builds_inline_keyboards_for_single_choice_interactions() {
    let interaction = interactions::TaskInteraction {
        id: "abcdef12-0000-0000-0000-000000000000".into(),
        workspace_id: "ws".into(),
        task_id: "task".into(),
        run_id: None,
        question: "Aprovar?".into(),
        context_markdown: None,
        options_json: r#"["Aprovar","Rejeitar"]"#.into(),
        kind: "SINGLE_CHOICE".into(),
        multiple: false,
        allow_custom: true,
        status: "PENDING".into(),
        answer_json: None,
        expires_at: "2999-01-01T00:00:00Z".into(),
        created_at: String::new(),
        resolved_at: None,
    };
    let markup = interaction_markup(&interaction).expect("markup");
    let rows = markup["inline_keyboard"].as_array().expect("rows");
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0][0]["callback_data"],
        "ti:abcdef12-0000-0000-0000-000000000000:0"
    );
    assert_eq!(
        rows[2][0]["callback_data"],
        "ti:abcdef12-0000-0000-0000-000000000000:deny"
    );
    assert!(rows[0][0]["callback_data"].as_str().unwrap().len() <= 64);

    let approval = interactions::TaskInteraction {
        kind: "APPROVAL".into(),
        multiple: false,
        options_json: "[]".into(),
        ..interaction
    };
    let markup = interaction_markup(&approval).expect("approval markup");
    let rows = markup["inline_keyboard"].as_array().expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0][1]["callback_data"],
        "ti:abcdef12-0000-0000-0000-000000000000:deny"
    );
}

#[tokio::test]
async fn resolves_task_interaction_callbacks() {
    let ctx = crate::test_support::context().await;
    sqlx::query(
        "INSERT INTO tasks (id, workspace_id, title, description)
             VALUES ('task-cb', ?, 'Revisar', 'Descrição')",
    )
    .bind(&ctx.workspace_id)
    .execute(&ctx.state.db)
    .await
    .expect("task");
    let created = interactions::create(
        &ctx.state.db,
        interactions::CreateInteractionInput {
            workspace_id: ctx.workspace_id.clone(),
            task_id: "task-cb".into(),
            run_id: None,
            question: "Aprovar?".into(),
            context_markdown: None,
            options: vec!["Aprovar".into(), "Rejeitar".into()],
            kind: "SINGLE_CHOICE".into(),
            multiple: false,
            allow_custom: true,
            expires_at: "2999-01-01T00:00:00Z".into(),
        },
    )
    .await
    .expect("interaction");
    let callback = format!("{}:0", created.id);
    let message = resolve_interaction_callback(&ctx.state, &callback)
        .await
        .expect("resolve");
    assert!(message.contains("Resposta registrada"));
    let interaction = interactions::get(&ctx.state.db, &created.id)
        .await
        .expect("interaction");
    assert_eq!(interaction.status, "RESOLVED");
    assert!(
        interaction
            .answer_json
            .unwrap_or_default()
            .contains("Aprovar")
    );
}

#[tokio::test]
async fn resolves_permission_callbacks() {
    let ctx = crate::test_support::context().await;
    sqlx::query(
        "INSERT INTO permission_requests
                (id, workspace_id, session_id, request_id, permission_action)
             VALUES ('perm-row', ?, 'ses-1', 'req-1', 'bash')",
    )
    .bind(&ctx.workspace_id)
    .execute(&ctx.state.db)
    .await
    .expect("permission");

    let message = resolve_permission_callback(&ctx.state, "req-1:once")
        .await
        .expect("resolve");
    assert!(message.contains("aprovada"));
    let decision = opendesk_storage::repos::permissions::get_by_request(&ctx.state.db, "req-1")
        .await
        .expect("get")
        .decision;
    assert_eq!(decision.as_deref(), Some("once"));
}

#[test]
fn discovery_commands_and_setup_text_are_safe() {
    assert!(bots::is_discovery_command("/start"));
    assert!(bots::is_discovery_command(" /id "));
    assert!(!bots::is_discovery_command("oi"));
    let text = bots::setup_text("-100123", Some("@alice"));
    assert!(text.contains("-100123"));
    assert!(text.contains("@alice"));
    assert!(text.contains("nenhum agente"));
}

#[tokio::test]
async fn workspace_bots_resolve_recipients_and_thread_targets() {
    use opendesk_storage::repos::channel_bots;

    let ctx = crate::test_support::context().await;
    let token = "123456:abcdefghijklmnopqrstuvwxyz";
    let bot = channel_bots::create_bot(
        &ctx.state.db,
        &ctx.workspace_id,
        channel_bots::ChannelBotInput {
            channel: "telegram".into(),
            name: "Principal".into(),
            enabled: true,
            allowlist: vec!["@rafa".into(), "-1001".into()],
            default_agent: Some("review".into()),
            ..Default::default()
        },
        Some(String::new()),
    )
    .await
    .expect("bot");
    ctx.state
        .secrets
        .set("channel_bot", &bot.id, token)
        .expect("secret");
    channel_bots::set_secret_ref(&ctx.state.db, &bot.id, Some(&bot.id))
        .await
        .expect("secret ref");
    channel_bots::upsert_seen_chat(
        &ctx.state.db,
        &bot.id,
        "42",
        "private",
        "Rafa",
        Some("rafa"),
    )
    .await
    .expect("seen");
    channel_bots::upsert_seen_chat(&ctx.state.db, &bot.id, "-1001", "group", "Time", None)
        .await
        .expect("seen");

    let targets =
        bots::workspace_targets(&ctx.state.db, &ctx.state.secrets, &ctx.workspace_id, None)
            .await
            .expect("targets");
    assert_eq!(targets.len(), 2);
    assert!(targets.iter().all(|target| target.token == token));
    let chat_ids = targets
        .iter()
        .map(|target| target.chat_id.as_str())
        .collect::<Vec<_>>();
    assert!(chat_ids.contains(&"42"));
    assert!(chat_ids.contains(&"-1001"));

    let (resolved_token, chat_id) =
        bots::thread_target(&ctx.state.secrets, &format!("telegram:{}:-1001", bot.id))
            .expect("thread target");
    assert_eq!(resolved_token, token);
    assert_eq!(chat_id, "-1001");

    let summary = bots::workspace_summary(&ctx.state.db, &ctx.state.secrets, &ctx.workspace_id)
        .await
        .expect("summary");
    assert!(summary.configured);
    assert!(summary.token_configured);
    assert_eq!(summary.detail.as_deref(), Some("Principal"));
}

#[tokio::test]
async fn legacy_global_config_is_migrated_once_to_a_workspace_bot() {
    use opendesk_channels::telegram::TelegramConfig;
    use opendesk_storage::repos::{channel_bots, settings};

    let ctx = crate::test_support::context().await;
    let token = "123456:abcdefghijklmnopqrstuvwxyz";
    opendesk_channels::telegram::save(
        &ctx.state.db,
        &TelegramConfig {
            enabled: true,
            allowlist: vec!["@rafa".into()],
            workspace_id: Some(ctx.workspace_id.clone()),
            agent: "review".into(),
        },
    )
    .await
    .expect("legacy save");
    ctx.state
        .secrets
        .set("telegram", "bot_token", token)
        .expect("legacy secret");
    opendesk_channels::telegram::record_chat(&ctx.state.db, "42", Some("rafa"), Some("Rafa"))
        .await
        .expect("legacy chat");
    crate::integrations::bot_supervisor::BotSupervisor::seed_legacy(&ctx.state)
        .await
        .expect("seed");
    crate::integrations::bot_supervisor::BotSupervisor::seed_legacy(&ctx.state)
        .await
        .expect("seed idempotent");

    let bots = channel_bots::list_bots(&ctx.state.db, &ctx.workspace_id, Some("telegram"))
        .await
        .expect("bots");
    assert_eq!(bots.len(), 1);
    assert!(bots[0].enabled);
    assert_eq!(bots[0].default_agent, "review");
    assert_eq!(
        ctx.state
            .secrets
            .get("channel_bot", &bots[0].id)
            .expect("secret")
            .as_deref(),
        Some(token)
    );
    assert!(
        ctx.state
            .secrets
            .get("telegram", "bot_token")
            .expect("secret")
            .is_none()
    );
    assert!(
        settings::get(&ctx.state.db, "telegram_config")
            .await
            .expect("setting")
            .is_none()
    );
    let seen = channel_bots::list_seen_chats(&ctx.state.db, &bots[0].id)
        .await
        .expect("seen");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].external_chat_id, "42");
}
