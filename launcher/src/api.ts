import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Computer = {
  id: string;
  name: string;
  host: string;
  user: string;
  ssh: boolean;
  sshPort: number;
  rdpPort: number;
  sshHostKey?: string | null;
};

export type SessionState = "connecting" | "connected" | "closed" | "failed";

export type SessionEvent = { id: string; state: SessionState; message?: string | null };

export const api = {
  list: () => invoke<Computer[]>("list"),
  save: (computer: Computer, password: string) => invoke<Computer>("save", { computer, password }),
  remove: (id: string) => invoke<void>("remove", { id }),
  connect: (id: string) => invoke<void>("connect", { id }),
  onSession: (handler: (event: SessionEvent) => void) =>
    listen<SessionEvent>("session", (event) => handler(event.payload)),
};
