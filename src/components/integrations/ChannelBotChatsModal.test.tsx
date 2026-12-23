import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ChannelBotChatsModal } from "./ChannelBotChatsModal";
import { apiGet, apiPut } from "@/lib/api";
import type { ChannelBot, ChannelSeenChat } from "@/lib/types";

const BOT: ChannelBot = {
  id: "bot-1",
  workspace_id: "ws-1",
  channel: "telegram",
  name: "Bot Trabalho",
  enabled: true,
  token_configured: true,
  bot_username: "opendesk_bot",
  bot_name: "OpenDesk",
  allowlist: [],
  default_agent: "build",
  status: "running",
  last_error: null,
  last_checked_at: null,
  running: true,
  config_json: "{}",
  created_at: "2026-01-01",
  updated_at: "2026-01-01",
};

const CHAT: ChannelSeenChat = {
  id: "chat-1",
  bot_id: "bot-1",
  external_chat_id: "-100123",
  chat_type: "group",
  title: "Trabalho",
  username: "time",
  first_seen_at: "2026-01-01",
  last_seen_at: "2026-01-02",
};

vi.mock("@/lib/api", () => ({
  apiGet: vi.fn(),
  apiPut: vi.fn(),
}));

vi.mock("@/store/toast-store", () => ({ toast: vi.fn() }));

describe("ChannelBotChatsModal", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(apiGet).mockResolvedValue([CHAT] as never);
    vi.mocked(apiPut).mockResolvedValue({
      ...BOT,
      allowlist: ["-100123"],
    } as never);
  });

  it("lists discovered chats and authorizes one in a click", async () => {
    const onChanged = vi.fn();
    render(
      <ChannelBotChatsModal
        bot={BOT}
        open
        onClose={() => undefined}
        onChanged={onChanged}
      />,
    );

    expect(await screen.findByText("Trabalho")).toBeInTheDocument();
    expect(screen.getByText("-100123 · @time")).toBeInTheDocument();
    expect(screen.getByText("novo")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Autorizar" }));

    await waitFor(() => {
      expect(apiPut).toHaveBeenCalledWith(
        "/api/channels/bots/bot-1/allowlist",
        { allowlist: ["-100123"] },
      );
    });
    expect(onChanged).toHaveBeenCalledWith(
      expect.objectContaining({ allowlist: ["-100123"] }),
    );
  });

  it("removes a chat that was already authorized", async () => {
    vi.mocked(apiPut).mockResolvedValue({ ...BOT, allowlist: [] } as never);
    render(
      <ChannelBotChatsModal
        bot={{ ...BOT, allowlist: ["-100123"] }}
        open
        onClose={() => undefined}
        onChanged={() => undefined}
      />,
    );

    expect(await screen.findByText("autorizado")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Remover" }));

    await waitFor(() => {
      expect(apiPut).toHaveBeenCalledWith(
        "/api/channels/bots/bot-1/allowlist",
        { allowlist: [] },
      );
    });
  });
});
