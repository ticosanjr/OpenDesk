import { ChannelBotsPanel } from "@/components/integrations/ChannelBotsPanel";
import { useAppStore } from "@/store/app-store";

export function TelegramCard({ workspaceId: workspaceIdProp }: { workspaceId?: string }) {
  const activeWorkspaceId = useAppStore((state) => state.activeWorkspaceId);
  const workspaceId = workspaceIdProp ?? activeWorkspaceId ?? "";
  return <ChannelBotsPanel channel="telegram" workspaceId={workspaceId} />;
}
