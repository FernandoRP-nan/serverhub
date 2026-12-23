import { invoke } from "@tauri-apps/api/core";
import type { PlayerAction, PlayersView, ScheduledTask, ScheduleView } from "./playersTypes";

export const playersApi = {
  getPlayers: (id: string) => invoke<PlayersView>("get_players", { id }),
  refreshPlayers: (id: string) => invoke<void>("refresh_players", { id }),
  playerAction: (id: string, action: PlayerAction, name: string, reason?: string) =>
    invoke<string>("player_action", { id, action, name, reason: reason ?? null }),
  getSchedule: (id: string) => invoke<ScheduleView>("get_schedule", { id }),
  setSchedule: (id: string, tasks: ScheduledTask[]) => invoke<ScheduledTask[]>("set_schedule", { id, tasks }),
  runQuick: (id: string, quick: string) => invoke<void>("run_quick", { id, quick }),
  sendAnnouncement: (id: string, text: string) => invoke<void>("send_announcement", { id, text }),
  runTaskNow: (id: string, taskId: string) => invoke<void>("run_task_now", { id, taskId }),
};
