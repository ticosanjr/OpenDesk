-- Chats observed by a channel bot, used for safe discovery (setup mode) and
-- per-bot @username resolution. Contexts remain configuration, not discovery.
CREATE TABLE IF NOT EXISTS channel_seen_chats (
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES channel_bots(id) ON DELETE CASCADE,
  external_chat_id TEXT NOT NULL,
  chat_type TEXT NOT NULL DEFAULT 'private',
  title TEXT NOT NULL DEFAULT '',
  username TEXT,
  first_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  last_seen_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
  UNIQUE(bot_id, external_chat_id)
) STRICT;
CREATE INDEX IF NOT EXISTS idx_channel_seen_chats_bot
  ON channel_seen_chats(bot_id, last_seen_at);
