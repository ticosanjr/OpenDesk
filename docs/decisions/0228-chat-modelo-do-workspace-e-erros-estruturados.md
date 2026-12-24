# 0228 — Chat usa o modelo do workspace e trata erros estruturados do OpenCode

- **Status:** aceito
- **Data:** 2026-12-24
- **Contexto:** conversas de chat/Telegram criavam sessões sem `model`, então o
  OpenCode usava seu modelo global (por exemplo `deepseek/deepseek-flash`) em
  vez do modelo configurado no workspace (`router_models`). Quando o provider
  falhava, o OpenCode retornava `provider.transport`/`ECONNREFUSED` com
  `assistant.content` vazio e `idle.outcome = failed`; o OpenDesk ignorava o
  erro estruturado e ficava até o timeout global com “digitando…”, exibindo
  depois “turno sem texto”.

## Decisão

1. `chat::resolve_chat_model` escolhe `thread.model` quando definido; senão o
   `default_model` (ou `manual_model`) de `router_models` do workspace.
2. Sessões novas recebem esse modelo em `POST /api/session`; sessões
   existentes recebem `POST /api/session/{id}/model` antes do prompt, mantendo
   o histórico e corrigindo conversas já criadas.
3. `wait_for_turn` interpreta o contrato OpenCode V2:
   - terminais: `session.idle`, `session.execution.succeeded`,
     `session.execution.failed`, `session.execution.interrupted`,
     `session.step.failed`;
   - extrai `error`/`finish` de mensagens `assistant` e `idle` (incluindo
     `outcome = failed|interrupted`), devolvendo a causa real ao chat/Telegram;
   - trata `session.retry.scheduled` e o campo `retry` das mensagens com uma
     janela configurável (`chat_provider_retry_seconds`, padrão 60 s) antes de
     interromper a sessão e devolver erro acionável, em vez de esperar 26–30
     minutos.
4. O envio de respostas no Telegram registra falhas de `sendReply`/progresso em
   log e encerra o progresso/typing por guarda determinística.

## Consequências

- Conversas existentes presas em um provider quebrado passam a usar o modelo
  do workspace na próxima mensagem.
- Falhas do provider aparecem rapidamente no Telegram com causa e modelo.
- Retries legítimos do OpenCode continuam por até a janela configurada; depois
  disso a sessão é interrompida e o usuário recebe o erro.
