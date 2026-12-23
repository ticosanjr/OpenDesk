# 0227 — Telegram com fonte única, modo descoberta e polling resiliente

- **Status:** aceito
- **Data:** 2026-12-23
- **Contexto:** o Telegram tinha configuração global legada
  (`/api/integrations/telegram` + segredo `telegram/bot_token`) convivendo com
  bots por workspace (`channel_bots` + segredo `channel_bot/<id>`). Havia dois
  pollers possíveis para o mesmo token (`TelegramBridge` e `BotSupervisor`), a
  UI duplicava os formulários e o onboarding era impossível: o bot não subia
  sem allowlist, mas o `/start` era descartado antes de chegar ao handler.
  Notificações, HITL, watchers, delivery e envio de arquivos ainda liam apenas
  o caminho legado.

## Decisão

1. `channel_bots` é a única fonte de configuração do Telegram por workspace;
   tokens continuam exclusivamente no `SecretStore` (`channel_bot/<id>`).
2. O supervisor multi-bot é o único dono do long polling. O loop legado foi
   removido; `/api/integrations/telegram/*` permanece como fachada compatível
   sobre o bot principal do workspace ativo, sem armazenamento nem poller
   próprios.
3. A migração de boot copia configuração, token, chats conhecidos e offset do
   legado para um bot do workspace e remove as chaves antigas quando não há
   conflito com um bot existente.
4. Antes da execução, todo chat observado é registrado em
   `channel_seen_chats` (migration 0006). Sem allowlist (ou fora dela), o bot
   responde apenas `/start`, `/help` e `/id` com o chat ID; nunca cria thread
   nem chama agente. A autorização é explícita na UI/API de allowlist.
5. Notificações de tarefas e permissões, HITL de receitas, delivery, watchers,
   arquivos de chat, overview, onboarding e doctor resolvem tokens e destinos
   pelos bots habilitados do workspace e pelos chats vistos de cada bot
   (`@username` é resolvido por bot).
6. Erros da Bot API são classificados no crate `opendesk-channels`
   (token inválido, webhook ativo, conflito de polling, rate limit com
   `retry_after`, rede e API). O loop trata cada classe: 409 de webhook tenta
   `deleteWebhook`; 409 de instância duplicada tem mensagem explícita; 429
   respeita `retry_after`; falhas transitórias mantêm `running` com
   `last_error` (“reconectando”) e backoff com jitter; token inválido encerra o
   loop com erro acionável.
7. Trocar/limpar token ou excluir bot limpa o offset daquele bot; `stop` grava
   `enabled=false` para o bot não voltar no próximo boot. Validar o token
   persiste `bot_username`/`bot_name` e `last_checked_at`.
8. A UI do Telegram passa a mostrar um único painel por workspace com guia de
   quatro passos, lista de chats descobertos e autorização com um clique; o
   painel duplicado da aba Canais foi removido.

## Consequências

- Um token não pode mais ser usado por dois pollers do OpenDesk; conflito
  externo aparece com diagnóstico claro.
- O usuário consegue configurar sem descobrir chat ID por fora, mantendo o
  fail-closed: nenhuma mensagem executa agente antes da allowlist.
- Bots de um workspace recebem notificações e HITL pelo próprio token.
- Threads antigas do Telegram legado mantêm o histórico; o envio de arquivo
  nelas pede uma nova mensagem para vincular o bot de origem.
- `io_bus` inbound/outbound continua como recurso avançado separado, com o
  mesmo cliente HTTP do crate.
