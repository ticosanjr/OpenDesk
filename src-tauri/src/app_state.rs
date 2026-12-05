use crate::{
    error::AppResult,
    integrations::{
        discord::DiscordBridge, google_oauth::GoogleOAuth, signal::SignalBridge,
        slack::SlackBridge, telegram::TelegramBridge, whatsapp_qr::WhatsAppQrBridge,
    },
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use opendesk_engine::config_sync::{paths::StudioPaths, watcher::ConfigWatcher};
use opendesk_engine::opencode_client::{binary::OpenCodeLocator, daemon_manager::DaemonManager};
use opendesk_engine::queue_scheduler::{CronEngine, QueueConfig, QueueManager};
use opendesk_storage::events::EventBus;
use opendesk_storage::paths::AppPaths;
use opendesk_storage::repos::{settings, workspaces};
use opendesk_storage::secrets::SecretStore;
use sqlx::SqlitePool;
use std::{
    collections::HashMap,
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// App setting that stores the user-chosen OpenCode binary path. It is
/// persisted so the AppImage keeps working across restarts even when the
/// binary directory is not on the inherited PATH.
pub const OPENCODE_BIN_SETTING: &str = "opencode_bin_path";
/// Number of queue jobs that may run concurrently (1–4).
pub const QUEUE_CONCURRENCY_SETTING: &str = "queue_concurrency";

#[derive(Debug, Clone)]
pub struct ActiveChatTurn {
    pub turn_id: String,
    pub session_id: Option<String>,
    pub cancel: CancellationToken,
}

pub struct AppState {
    pub paths: AppPaths,
    pub scrubber: Arc<opendesk_storage::secrets::SecretScrubber>,
    pub db: SqlitePool,
    pub events: EventBus,
    pub write_buffer: Arc<opendesk_storage::write_buffer::WriteBuffer>,
    pub daemon: Arc<DaemonManager>,
    pub locator: Arc<OpenCodeLocator>,
    pub queue: Arc<QueueManager>,
    pub task_dispatcher: Arc<crate::shell_queue_ports::ShellTaskDispatcher>,
    pub cron: Arc<CronEngine>,
    pub secrets: Arc<SecretStore>,
    pub google: Arc<GoogleOAuth>,
    pub signal: Arc<SignalBridge>,
    pub telegram: Arc<TelegramBridge>,
    pub bot_supervisor: Arc<crate::integrations::bot_supervisor::BotSupervisor>,
    pub discord: Arc<DiscordBridge>,
    pub slack: Arc<SlackBridge>,
    pub whatsapp_qr: Arc<WhatsAppQrBridge>,
    pub io_bus: Arc<crate::io_bus::runtime::IoBus>,
    pub push_keys: opendesk_channels::webpush::VapidKeys,
    pub adapters: Arc<opendesk_engine::adapters::AdapterService>,
    pub rate_limiter: crate::audit::RateLimiter,
    pub api_host: String,
    pub api_port: u16,
    pub api_token: String,
    pub mcp_sessions: Arc<crate::mcp_session::McpSessionRegistry>,
    pub mcp_rate: Arc<opendesk_mcp::rate::McpRateLimiter>,
    pub mcp_pool: Arc<opendesk_mcp::pool::McpPool>,
    pub listener: Mutex<Option<TcpListener>>,
    pub studio_watcher: Mutex<ConfigWatcher>,
    pub started_at: DateTime<Utc>,
    chat_turns: Mutex<HashMap<String, ActiveChatTurn>>,
}

pub use opendesk_engine::api_endpoint::ApiEndpoint;

impl AppState {
    pub async fn initialize(paths: AppPaths) -> Result<Self> {
        let db = opendesk_storage::init(&paths.db_path).await?;
        crate::io_bus::secrets_guard::migrate_legacy_secrets(&db, &paths).await?;
        opendesk_storage::maintenance::boot_check(&db).await?;
        if let Err(error) = opendesk_engine::worktree::store::sweep(&db, &paths.data_dir).await {
            tracing::warn!(error = %error, "worktree sweep failed");
        }

        if settings::get(&db, "workspaces_root").await?.is_none() {
            let root = opendesk_storage::paths::default_workspaces_root();
            std::fs::create_dir_all(&root)
                .with_context(|| format!("could not create {}", root.display()))?;
            settings::set(
                &db,
                "workspaces_root",
                &serde_json::Value::String(root.to_string_lossy().to_string()),
            )
            .await?;
        }

        let requested_port = std::env::var("OPENDESK_API_PORT")
            .ok()
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(0);
        let api_host = std::env::var("OPENDESK_API_HOST")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "127.0.0.1".into());
        let listener = TcpListener::bind((api_host.as_str(), requested_port))
            .context("could not reserve a local port for the OpenDesk API")?;
        listener
            .set_nonblocking(true)
            .context("could not configure the OpenDesk API listener")?;
        let api_port = listener
            .local_addr()
            .context("could not read the OpenDesk API port")?
            .port();

        let api_token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());

        let events = EventBus::new(2048);
        let write_buffer = opendesk_storage::write_buffer::WriteBuffer::start(
            db.clone(),
            std::time::Duration::from_millis(250),
            1024,
        );
        let push_keys = opendesk_channels::webpush::load_or_create_keys(&paths)?;
        let configured_binary = settings::get(&db, OPENCODE_BIN_SETTING)
            .await?
            .and_then(|value| value.as_str().map(PathBuf::from));
        let locator = Arc::new(OpenCodeLocator::new(configured_binary));
        let daemon = DaemonManager::new(paths.clone(), events.clone(), locator.clone());
        let secrets = Arc::new(SecretStore::new(&paths));
        let adapters = Arc::new(opendesk_engine::adapters::AdapterService::load(&db).await?);

        let google = GoogleOAuth::new(db.clone(), secrets.clone(), events.clone());
        let signal = Arc::new(SignalBridge::default());
        let telegram = Arc::new(TelegramBridge::default());
        let bot_supervisor =
            Arc::new(crate::integrations::bot_supervisor::BotSupervisor::default());
        let io_bus = Arc::new(crate::io_bus::runtime::IoBus::new());
        let mut queue_policy = opendesk_storage::repos::queue::load_policy(&db).await?;
        if settings::get(&db, opendesk_storage::repos::queue::QUEUE_POLICY_SETTING)
            .await?
            .is_none()
            && let Some(legacy) = settings::get(&db, QUEUE_CONCURRENCY_SETTING)
                .await?
                .and_then(|value| value.as_u64())
        {
            queue_policy.max_concurrency = legacy as usize;
            queue_policy = opendesk_storage::repos::queue::save_policy(&db, &queue_policy).await?;
        }
        let task_dispatcher = Arc::new(crate::shell_queue_ports::ShellTaskDispatcher::new());
        let scrubber = Arc::new(opendesk_storage::secrets::SecretScrubber::new());
        let queue = QueueManager::new(QueueConfig {
            pool: db.clone(),
            scrubber: scrubber.clone(),
            paths: paths.clone(),
            events: events.clone(),
            write_buffer: write_buffer.clone(),
            daemon: daemon.clone(),
            adapters: adapters.clone(),
            ports: Arc::new(crate::shell_queue_ports::ShellQueuePorts {
                google: google.clone(),
            }),
            notifier: crate::shell_queue_ports::shell_run_notifier(),
            policy: queue_policy,
        });
        let cron = CronEngine::new(
            db.clone(),
            paths.clone(),
            events.clone(),
            queue.clone(),
            daemon.clone(),
            task_dispatcher.clone(),
        );

        let state = Self {
            paths,
            scrubber,
            db,
            events,
            write_buffer,
            daemon,
            locator,
            queue,
            task_dispatcher,
            cron,
            secrets,
            google,
            signal,
            telegram,
            bot_supervisor,
            discord: Arc::new(DiscordBridge::default()),
            slack: Arc::new(SlackBridge::default()),
            whatsapp_qr: Arc::new(WhatsAppQrBridge::default()),
            io_bus,
            push_keys,
            adapters,
            rate_limiter: crate::audit::RateLimiter::new(crate::audit::RateLimits::from_env()),
            api_host,
            api_port,
            api_token,
            mcp_sessions: Arc::new(crate::mcp_session::McpSessionRegistry::new()),
            mcp_rate: Arc::new(opendesk_mcp::rate::McpRateLimiter::new()),
            mcp_pool: Arc::new(opendesk_mcp::pool::McpPool::new()),
            listener: Mutex::new(Some(listener)),
            studio_watcher: Mutex::new(ConfigWatcher::new()),
            started_at: Utc::now(),
            chat_turns: Mutex::new(HashMap::new()),
        };

        state.write_api_lock()?;
        Ok(state)
    }

    /// Wires late-bound shell ports after the AppState is inside an Arc.
    pub fn attach_runtime_ports(self: &Arc<Self>) {
        self.task_dispatcher.attach(self);
        self.cron.attach_recipe_runner(Arc::new(
            opendesk_recipes::runner::ContextRecipeRunner::new(crate::app_state::recipe_context(
                self,
            )),
        ));
    }

    /// Registers the active turn for a chat thread. The returned token lets the
    /// wait loop stop immediately when the user presses Parar.
    pub fn begin_chat_turn(
        &self,
        thread_id: &str,
        turn_id: &str,
        session_id: Option<&str>,
    ) -> CancellationToken {
        let cancel = CancellationToken::new();
        self.chat_turns
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(
                thread_id.to_string(),
                ActiveChatTurn {
                    turn_id: turn_id.to_string(),
                    session_id: session_id.map(str::to_string),
                    cancel: cancel.clone(),
                },
            );
        cancel
    }

    pub fn finish_chat_turn(&self, thread_id: &str, turn_id: &str) {
        let mut turns = self
            .chat_turns
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if turns
            .get(thread_id)
            .is_some_and(|turn| turn.turn_id == turn_id)
        {
            turns.remove(thread_id);
        }
    }

    pub fn active_chat_turn(&self, thread_id: &str) -> Option<String> {
        self.chat_turns
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(thread_id)
            .map(|turn| turn.turn_id.clone())
    }

    /// Cancels the active turn and returns its session so the caller can also
    /// interrupt the OpenCode execution.
    pub fn cancel_chat_turn(&self, thread_id: &str) -> Option<(String, Option<String>)> {
        let turns = self
            .chat_turns
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let turn = turns.get(thread_id)?;
        turn.cancel.cancel();
        Some((turn.turn_id.clone(), turn.session_id.clone()))
    }

    pub fn take_listener(&self) -> Option<TcpListener> {
        self.listener
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    pub fn api_endpoint(&self) -> ApiEndpoint {
        ApiEndpoint {
            host: self.api_host.clone(),
            port: self.api_port,
            token: self.api_token.clone(),
        }
    }

    /// Rebuild the watcher for the active workspace (or just the global scope
    /// when no workspace is selected). Called on boot and on workspace switch.
    pub async fn refresh_watcher(&self) -> AppResult<()> {
        let active = settings::active_workspace_id(&self.db).await?;
        let (paths, workspace_id) = match active {
            Some(id) => {
                let workspace = workspaces::get(&self.db, &id).await?;
                (
                    StudioPaths::new(Some(PathBuf::from(workspace.root_path))),
                    id,
                )
            }
            None => (StudioPaths::new(None), "global".to_string()),
        };

        let mut watcher = self
            .studio_watcher
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        watcher.watch(&paths, &workspace_id, self.events.clone())?;
        Ok(())
    }

    fn write_api_lock(&self) -> Result<()> {
        let path = &self.paths.api_lock_path;
        let bytes = serde_json::to_vec_pretty(&self.api_endpoint())?;
        std::fs::write(path, bytes)
            .with_context(|| format!("could not write {}", path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("could not protect {}", path.display()))?;
        }

        Ok(())
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.paths.api_lock_path);
    }
}

/// Builds the core recipe context for the current shell state.
///
/// The context is cheap to clone: the pool and paths are handles, and the
/// dispatcher reuses the same AppState.
pub fn recipe_context(state: &Arc<AppState>) -> opendesk_recipes::context::RecipeContext {
    opendesk_recipes::context::RecipeContext::new(
        state.db.clone(),
        state.paths.clone(),
        state.events.clone(),
        state.secrets.clone(),
    )
    .with_dispatcher(Arc::new(crate::recipe_dispatcher::ShellRecipeDispatcher {
        state: state.clone(),
    }))
    .with_channels(Arc::new(crate::recipes::hitl::ShellHitlChannels {
        state: state.clone(),
    }))
    .with_sinks(Arc::new(crate::recipes::sinks::ShellRecipeSinks))
}
