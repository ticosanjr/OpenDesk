import type { Dictionary, FlowEntry } from "@/lib/types";

export const HITL_TYPES = [
  {
    value: "APPROVAL",
    label: "Aprovação",
    description: "Aprovar ou rejeitar, opcionalmente com um comentário.",
  },
  {
    value: "SINGLE_CHOICE",
    label: "Escolha única",
    description: "O usuário escolhe exatamente uma das opções.",
  },
  {
    value: "MULTI_CHOICE",
    label: "Múltipla escolha",
    description: "O usuário escolhe uma ou mais opções.",
  },
  {
    value: "TEXT",
    label: "Resposta livre",
    description: "O usuário responde com texto.",
  },
];

export const SINK_TYPES = [
  { value: "DOC_COMPILER", label: "Compilar documento (DOC_COMPILER)" },
  { value: "EMAIL_SMTP", label: "Enviar e-mail (EMAIL_SMTP)" },
  { value: "SIGNAL_MSG", label: "Enviar Signal (SIGNAL_MSG)" },
  { value: "TELEGRAM_MSG", label: "Enviar Telegram (TELEGRAM_MSG)" },
  { value: "RSYNC_FS", label: "Copiar via Rsync (RSYNC_FS)" },
  { value: "GIT_COMMIT", label: "Commit no Git (GIT_COMMIT)" },
  { value: "SQL_INSERT", label: "Inserir no SQL (SQL_INSERT)" },
];

export const CHANNELS = ["DESKTOP_UI", "EMAIL", "SIGNAL", "TELEGRAM", "DISCORD", "SLACK", "PUSH"];

export const ON_TIMEOUT = [
  { value: "PAUSE_AND_ALERT", label: "Pausar e avisar" },
  { value: "AUTO_APPROVE", label: "Aprovar automaticamente" },
  { value: "ABORT", label: "Abortar a receita" },
];

function isFlowEntry(value: unknown): value is FlowEntry {
  if (!value || typeof value !== "object") return false;
  const type = (value as Dictionary).type;
  return (
    type === "step" ||
    type === "hitl" ||
    type === "sink" ||
    type === "branch" ||
    type === "parallel" ||
    type === "map" ||
    type === "recipe_call" ||
    type === "loop" ||
    type === "switch"
  );
}

export function normalizeFlow(recipe: Dictionary): FlowEntry[] {
  return Array.isArray(recipe.flow)
    ? recipe.flow.filter(isFlowEntry)
    : [];
}

export function normalizeTriggers(recipe: Dictionary): Dictionary[] {
  if (Array.isArray(recipe.triggers)) {
    return (recipe.triggers as Dictionary[]).filter(
      (trigger) => trigger && typeof trigger === "object",
    );
  }
  const legacy = recipe.trigger;
  if (legacy && typeof legacy === "object") {
    const trigger = legacy as Dictionary;
    if (typeof trigger.type === "string" && trigger.type) return [trigger];
  }
  return [];
}

export function commit(
  recipe: Dictionary,
  flow: FlowEntry[],
  triggers: Dictionary[],
  onChange: (next: Dictionary) => void,
) {
  const next = { ...recipe };
  delete next.steps;
  delete next.hitl_checkpoints;
  delete next.sinks;
  delete next.trigger;
  next.flow = flow;
  next.triggers = triggers;
  onChange(next);
}
