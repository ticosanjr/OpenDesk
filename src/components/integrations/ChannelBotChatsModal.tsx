import { useCallback, useEffect, useMemo, useState } from "react";
import { AlertTriangle, Check, Loader2, Plus, ShieldCheck, UserMinus } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Modal } from "@/components/ui/modal";
import { apiGet, apiPut } from "@/lib/api";
import { toast } from "@/store/toast-store";
import type { ChannelBot, ChannelSeenChat } from "@/lib/types";
import { cn } from "@/lib/utils";
import { smallInputClass as inputClass, smallLabelClass as labelClass } from "@/lib/ui-classes";

function normalizeEntry(value: string): string {
  return value.trim().replace(/^@/, "").toLowerCase();
}

function chatAllowed(chat: ChannelSeenChat, allowlist: string[]): boolean {
  const id = normalizeEntry(chat.external_chat_id);
  const username = chat.username ? normalizeEntry(chat.username) : null;
  return allowlist.some((entry) => {
    const normalized = normalizeEntry(entry);
    return normalized === id || (username !== null && normalized === username);
  });
}

export function ChannelBotChatsModal({
  bot,
  open,
  onClose,
  onChanged,
}: {
  bot: ChannelBot | null;
  open: boolean;
  onClose: () => void;
  onChanged: (bot?: ChannelBot) => void;
}) {
  const [chats, setChats] = useState<ChannelSeenChat[]>([]);
  const [allowlist, setAllowlist] = useState<string[]>([]);
  const [manual, setManual] = useState("");
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setAllowlist(bot?.allowlist ?? []);
    setManual("");
    setError(null);
  }, [bot, open]);

  const load = useCallback(async () => {
    if (!bot) return;
    setLoading(true);
    setError(null);
    try {
      setChats(
        await apiGet<ChannelSeenChat[]>(`/api/channels/bots/${bot.id}/chats`),
      );
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoading(false);
    }
  }, [bot]);

  useEffect(() => {
    if (open) void load();
  }, [open, load]);

  const allowedCount = useMemo(
    () => chats.filter((chat) => chatAllowed(chat, allowlist)).length,
    [chats, allowlist],
  );

  async function saveAllowlist(next: string[], key: string) {
    if (!bot) return;
    setBusy(key);
    setError(null);
    try {
      const updated = await apiPut<ChannelBot>(
        `/api/channels/bots/${bot.id}/allowlist`,
        { allowlist: next },
      );
      setAllowlist(updated.allowlist ?? next);
      toast({ tone: "success", title: "Allowlist atualizada" });
      onChanged(updated);
    } catch (cause) {
      const description = cause instanceof Error ? cause.message : String(cause);
      setError(description);
      toast({ tone: "error", title: "Falha ao atualizar a allowlist", description });
    } finally {
      setBusy(null);
    }
  }

  async function toggleChat(chat: ChannelSeenChat) {
    const allowed = chatAllowed(chat, allowlist);
    if (allowed) {
      const id = normalizeEntry(chat.external_chat_id);
      const username = chat.username ? normalizeEntry(chat.username) : null;
      const next = allowlist.filter((entry) => {
        const normalized = normalizeEntry(entry);
        return normalized !== id && (username === null || normalized !== username);
      });
      await saveAllowlist(next, `chat:${chat.external_chat_id}`);
    } else {
      await saveAllowlist([...allowlist, chat.external_chat_id], `chat:${chat.external_chat_id}`);
    }
  }

  async function addManual() {
    const value = manual.trim();
    if (!value) return;
    const normalized = normalizeEntry(value);
    if (allowlist.some((entry) => normalizeEntry(entry) === normalized)) {
      setManual("");
      return;
    }
    await saveAllowlist([...allowlist, value], "manual");
    setManual("");
  }

  return (
    <Modal
      open={open}
      onClose={onClose}
      size="lg"
      title={`Chats de ${bot?.name ?? "bot"}`}
      description="Chats que já enviaram mensagem para este bot. Autorize para liberar o agente e receber notificações."
    >
      <div className="mt-4 space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <Badge variant="blue">{allowlist.length} na allowlist</Badge>
          <Badge variant={allowedCount > 0 ? "green" : "default"}>
            {allowedCount} chat(s) autorizado(s)
          </Badge>
          <Button variant="ghost" size="sm" onClick={() => void load()} disabled={loading || busy !== null}>
            {loading ? <Loader2 size={12} className="animate-spin" /> : null}
            Atualizar
          </Button>
        </div>

        <div className="rounded-lg border border-zinc-800/70 bg-zinc-950/40 p-3">
          <p className="text-[12px] font-medium text-zinc-300">Adicionar manualmente</p>
          <p className="mt-0.5 text-[11.5px] text-zinc-500">
            Informe um chat ID numérico ou @username. Com a allowlist vazia, envie /start no
            Telegram para descobrir o ID.
          </p>
          <div className="mt-2 flex flex-wrap gap-2">
            <input
              value={manual}
              onChange={(event) => setManual(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") void addManual();
              }}
              className={cn(inputClass, "min-w-[220px] flex-1 font-mono text-[12px]")}
              placeholder="-1001234567890 ou @meu_usuario"
              aria-label="Adicionar chat à allowlist"
            />
            <Button size="sm" variant="outline" onClick={() => void addManual()} disabled={busy !== null || !manual.trim()}>
              <Plus size={12} />
              Adicionar
            </Button>
          </div>
        </div>

        {loading && chats.length === 0 ? (
          <p className="flex items-center gap-2 text-[12.5px] text-zinc-400">
            <Loader2 size={14} className="animate-spin" />
            Carregando chats…
          </p>
        ) : null}

        {!loading && chats.length === 0 ? (
          <p className="rounded-lg border border-dashed border-zinc-800 px-3 py-5 text-center text-[12px] text-zinc-500">
            Nenhum chat encontrado ainda. Envie /start para o bot no Telegram; ele responde com o
            chat ID mesmo antes de autorizar.
          </p>
        ) : null}

        <div className="space-y-2">
          {chats.map((chat) => {
            const allowed = chatAllowed(chat, allowlist);
            const title = chat.title || chat.username || chat.external_chat_id;
            const key = `chat:${chat.external_chat_id}`;
            return (
              <div
                key={chat.id}
                className="flex flex-wrap items-center gap-2 rounded-lg border border-zinc-800/70 bg-zinc-950/40 px-3 py-2.5"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="truncate text-[13px] font-medium text-zinc-200">{title}</span>
                    <Badge variant={allowed ? "green" : "yellow"}>
                      {allowed ? "autorizado" : "novo"}
                    </Badge>
                    <Badge variant="default">{chat.chat_type === "private" ? "privado" : "grupo"}</Badge>
                  </div>
                  <p className="mt-0.5 font-mono text-[11.5px] text-zinc-500">
                    {chat.external_chat_id}
                    {chat.username ? ` · @${chat.username.replace(/^@/, "")}` : ""}
                  </p>
                </div>
                {allowed ? (
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => void toggleChat(chat)}
                    disabled={busy !== null}
                  >
                    {busy === key ? (
                      <Loader2 size={12} className="animate-spin" />
                    ) : (
                      <UserMinus size={12} />
                    )}
                    Remover
                  </Button>
                ) : (
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => void toggleChat(chat)}
                    disabled={busy !== null}
                  >
                    {busy === key ? (
                      <Loader2 size={12} className="animate-spin" />
                    ) : (
                      <ShieldCheck size={12} />
                    )}
                    Autorizar
                  </Button>
                )}
              </div>
            );
          })}
        </div>

        {allowlist.length > 0 ? (
          <div className="rounded-lg border border-zinc-800/70 bg-zinc-950/40 px-3 py-2.5">
            <p className={labelClass}>Allowlist atual</p>
            <div className="mt-1.5 flex flex-wrap gap-1.5">
              {allowlist.map((entry) => (
                <Badge key={entry} variant="blue" className="font-mono">
                  {entry}
                </Badge>
              ))}
            </div>
          </div>
        ) : null}

        {error ? (
          <p className="flex items-start gap-2 rounded-lg border border-red-500/20 bg-red-500/10 px-3 py-2 text-[12px] text-red-300">
            <AlertTriangle size={12} className="mt-0.5 shrink-0" />
            {error}
          </p>
        ) : null}
        <p className="flex items-center gap-1.5 text-[11.5px] text-zinc-500">
          <Check size={11} />
          Chats fora da allowlist não executam agentes; só recebem a resposta de configuração em
          /start, /help e /id.
        </p>
      </div>
    </Modal>
  );
}
