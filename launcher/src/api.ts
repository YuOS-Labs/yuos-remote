import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Resources = {
  clipboard: boolean;
  sound: boolean;
  microphone: boolean;
  camera: boolean;
  location: boolean;
  windowsKey: boolean;
};

export type Computer = {
  id: string;
  name: string;
  host: string;
  user: string;
  ssh: boolean;
  sshPort: number;
  rdpPort: number;
  sshHostKey?: string | null;
  rdpCertificate?: string | null;
  /** Asked on the first connection. */
  resources?: Resources | null;
};

export type SessionState = "connecting" | "connected" | "closed" | "failed";

export type SessionEvent = { id: string; state: SessionState; message?: string | null };

export type HostKeyEvent = Pick<Computer, "id" | "name" | "user" | "host"> & { fingerprint: string };
export type CertificateEvent = HostKeyEvent;
export type TrustRequest =
  | (HostKeyEvent & { kind: "host-key" })
  | (CertificateEvent & { kind: "rdp-certificate" });

export const api = {
  list: () => invoke<Computer[]>("list"),
  notice: () => invoke<string | null>("notice"),
  save: (computer: Computer, password: string) => invoke<Computer>("save", { computer, password }),
  remove: (id: string) => invoke<void>("remove", { id }),
  connect: (id: string) => invoke<void>("connect", { id }),
  disconnect: (id: string) => invoke<void>("disconnect", { id }),
  trust: (id: string, fingerprint: string, accept: boolean) => invoke<void>("trust", { id, fingerprint, accept }),
  onHostKey: (handler: (event: HostKeyEvent) => void) =>
    listen<HostKeyEvent>("host-key", (event) => handler(event.payload)),
  onCertificate: (handler: (event: CertificateEvent) => void) =>
    listen<CertificateEvent>("rdp-certificate", (event) => handler(event.payload)),
  onSession: (handler: (event: SessionEvent) => void) =>
    listen<SessionEvent>("session", (event) => handler(event.payload)),
};
