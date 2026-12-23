/** Panel de jugadores y tareas programadas. */
export interface PlayerCaps {
  kick: boolean;
  ban: boolean;
  unban: boolean;
  op: boolean;
  whitelist: boolean;
  whitelistToggle: boolean;
}

/** `null` = ServerHub no puede consultar esa lista en este juego. */
export interface PlayerLists {
  whitelist: string[] | null;
  ops: string[] | null;
  banned: string[] | null;
}

export interface PlayersView {
  game: string;
  running: boolean;
  caps: PlayerCaps;
  online: string[];
  lists: PlayerLists;
  note: string;
}

export type PlayerAction = "kick" | "ban" | "unban" | "op" | "deop" | "wl_add" | "wl_remove" | "wl_on" | "wl_off";

export interface QuickAction { id: string; label: string; command: string }

export type TaskKind = "announce" | "quick" | "command";
export type TaskMode = "every" | "daily";

export interface ScheduledTask {
  id: string;
  name: string;
  enabled: boolean;
  kind: TaskKind;
  text: string;
  mode: TaskMode;
  everyMin: number;
  at: string;
}

export interface ScheduleView {
  game: string;
  running: boolean;
  quick: QuickAction[];
  canAnnounce: boolean;
  tasks: ScheduledTask[];
}
