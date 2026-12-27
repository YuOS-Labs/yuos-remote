import { useEffect, useRef, useState } from "react";
import { Plus, X } from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { api, type Computer, type SessionState, type TrustRequest } from "./api";
import { ComputerCard } from "./components/ComputerCard";
import { ComputerDialog } from "./components/ComputerDialog";
import { ConnectDialog } from "./components/ConnectDialog";
import { HostKeyDialog } from "./components/HostKeyDialog";

type Session = { state: SessionState; error?: string | null };
const reconnectGuardMs = 600;

export function App() {
  const [computers, setComputers] = useState<Computer[] | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const noticeRequested = useRef(false);
  const [sessions, setSessions] = useState<Record<string, Session>>({});
  const reconnectAfter = useRef(new Map<string, number>());
  const [editing, setEditing] = useState<Computer | null>(null);
  const [dialog, setDialog] = useState(false);
  const [asking, setAsking] = useState<Computer | null>(null);
  const [requests, setRequests] = useState<TrustRequest[]>([]);
  const [trustError, setTrustError] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [update, setUpdate] = useState<Update | null>(null);
  const [updating, setUpdating] = useState<string | null>(null);

  useEffect(() => {
    if (!noticeRequested.current) {
      noticeRequested.current = true;
      api.notice().then(setNotice).catch(() => {});
    }
    getVersion().then(setVersion);
    check().then(setUpdate).catch(() => {});
    const unlisten = api.onSession(({ id, state, message }) => {
      setSessions((current) => ({ ...current, [id]: { state, error: message } }));
      if (state === "closed" || state === "failed") {
        // A slow disconnect can expose the card long after the original click.
        if (reconnectAfter.current.has(id)) {
          reconnectAfter.current.set(id, performance.now() + reconnectGuardMs);
        }
        setRequests((current) => current.filter((request) => request.id !== id));
      }
    });
    const enqueue = (request: TrustRequest) => {
      setSessions((current) => ({ ...current, [request.id]: { state: "connecting" } }));
      setRequests((current) => [...current, request]);
    };
    const unlistenKeys = api.onHostKey((key) => enqueue({ ...key, kind: "host-key" }));
    const unlistenCertificates = api.onCertificate((cert) => enqueue({ ...cert, kind: "rdp-certificate" }));
    // All listeners must be ready before a computer can be opened.
    Promise.all([unlisten, unlistenKeys, unlistenCertificates]).then(() => api.list()).then(setComputers);
    return () => {
      unlisten.then((stop) => stop());
      unlistenKeys.then((stop) => stop());
      unlistenCertificates.then((stop) => stop());
    };
  }, []);

  const open = (computer: Computer | null) => {
    setEditing(computer);
    setDialog(true);
  };

  async function save(computer: Computer, password: string) {
    const saved = await api.save(computer, password);
    setComputers((current) => {
      const list = current ?? [];
      return list.some((item) => item.id === saved.id)
        ? list.map((item) => (item.id === saved.id ? saved : item))
        : [...list, saved];
    });
  }

  async function connect(computer: Computer) {
    const state = sessions[computer.id]?.state;
    if (state === "connecting" || state === "connected") return;
    if (performance.now() < (reconnectAfter.current.get(computer.id) ?? 0)) return;
    reconnectAfter.current.delete(computer.id);
    setTrustError(null);
    if (!computer.resources) {
      setAsking(computer);
      return;
    }
    setSessions((current) => ({ ...current, [computer.id]: { state: "connecting" } }));
    try {
      await api.connect(computer.id);
    } catch (reason) {
      setSessions((current) => ({ ...current, [computer.id]: { state: "failed", error: String(reason) } }));
    }
  }

  async function disconnect(id: string) {
    // Also guard the card if the command fails before a session event arrives.
    reconnectAfter.current.set(id, performance.now() + reconnectGuardMs);
    try {
      await api.disconnect(id);
    } catch (reason) {
      setSessions((current) => ({ ...current, [id]: { state: "failed", error: String(reason) } }));
    }
  }

  async function allow(computer: Computer) {
    setAsking(null);
    try {
      await save(computer, "");
    } catch (reason) {
      // Nothing was saved, so nothing connects. The card says why, as it does when a connection fails.
      setSessions((current) => ({ ...current, [computer.id]: { state: "failed", error: String(reason) } }));
      return;
    }
    await connect(computer);
  }

  async function trust(request: TrustRequest, accept: boolean) {
    setRequests((current) => current.filter((item) => item !== request));
    try {
      await api.trust(request.id, request.fingerprint, accept);
    } catch (reason) {
      // The computer may have been removed while connecting.
      if (!computers?.some((computer) => computer.id === request.id)) {
        setTrustError(`${request.name}: ${String(reason)}`);
      }
      setSessions((current) => ({ ...current, [request.id]: { state: "failed", error: String(reason) } }));
    }
  }

  async function remove(computer: Computer) {
    await api.remove(computer.id);
    reconnectAfter.current.delete(computer.id);
    setComputers((current) => (current ?? []).filter((item) => item.id !== computer.id));
  }

  const open_sessions = Object.values(sessions).some(
    (session) => session.state === "connecting" || session.state === "connected",
  );

  async function upgrade() {
    if (!update) {
      setUpdating("Checking…");
      try {
        const found = await check();
        setUpdate(found);
        setUpdating(found ? null : "Up to date");
      } catch {
        setUpdating("Can't reach the update server");
      }
      setTimeout(() => setUpdating((current) => (current === "Checking…" ? current : null)), 2500);
      return;
    }
    let total = 0;
    let received = 0;
    setUpdating("Updating…");
    try {
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") total = event.data.contentLength ?? 0;
        if (event.event === "Progress") {
          received += event.data.chunkLength;
          if (total) setUpdating(`Updating… ${Math.round((received * 100) / total)}%`);
        }
      });
      await relaunch();
    } catch (reason) {
      setUpdating(String(reason));
    }
  }

  if (!computers) return null;
  const request = requests[0];

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center justify-between px-8 pt-7 pb-5">
        <div className="flex items-center gap-2.5">
          <img src="/yu.svg" alt="" className="h-[22px] w-[22px]" />
          <span className="text-[15px] font-semibold tracking-tight">Yu Remote</span>
        </div>
        <div className="flex items-center gap-2">
          {update ? (
            <button
              onClick={upgrade}
              disabled={open_sessions || Boolean(updating)}
              title={open_sessions ? "Close open desktops to update" : undefined}
              className="h-9 rounded-full bg-accent/10 px-4 text-[13px] font-medium text-accent transition hover:bg-accent/15 disabled:opacity-50"
            >
              {updating ?? `Update to ${update.version}`}
            </button>
          ) : (
            version && (
              <button
                onClick={upgrade}
                disabled={updating === "Checking…"}
                className="h-9 rounded-full px-3 text-[12.5px] text-muted transition hover:bg-white/80 hover:text-ink"
              >
                {updating ?? `v${version}`}
              </button>
            )
          )}
          {computers.length > 0 && (
            <button
              onClick={() => open(null)}
              aria-label="Add computer"
              className="grid h-9 w-9 place-items-center rounded-[10px] border border-line bg-white text-ink transition hover:border-line-strong"
            >
              <Plus className="h-[18px] w-[18px]" />
            </button>
          )}
        </div>
      </header>
      <main className="flex flex-1 flex-col overflow-y-auto px-8 pb-8">
        {notice !== null && (
          <div role="alert" className="mb-4 flex items-start gap-3 rounded-[10px] bg-danger/5 px-4 py-3 text-danger">
            <p className="min-w-0 flex-1 text-[13px] wrap-anywhere whitespace-pre-wrap select-text">{notice}</p>
            <button
              type="button"
              aria-label="Dismiss"
              onClick={() => setNotice(null)}
              className="grid h-6 w-6 shrink-0 place-items-center rounded-md transition hover:bg-danger/10"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        )}
        {trustError && <p role="alert" className="mb-4 text-[13px] text-danger">{trustError}</p>}
        {computers.length === 0 ? (
          <div className="grid flex-1 place-items-center pb-16">
            <button
              onClick={() => open(null)}
              className="flex flex-col items-center gap-5 rounded-[18px] px-10 py-8 transition hover:bg-white/70"
            >
              <img src="/yu.svg" alt="" className="h-14 w-14" />
              <span className="flex h-10 items-center gap-2 rounded-[10px] bg-accent px-5 text-[14px] font-medium text-white">
                <Plus className="h-4 w-4" />
                Add computer
              </span>
            </button>
          </div>
        ) : (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(232px,1fr))] gap-5">
            {computers.map((computer) => (
              <ComputerCard
                key={computer.id}
                computer={computer}
                state={sessions[computer.id]?.state}
                error={sessions[computer.id]?.state === "failed" ? sessions[computer.id]?.error : null}
                onConnect={() => connect(computer)}
                onDisconnect={() => disconnect(computer.id)}
                onEdit={() => open(computer)}
                onRemove={() => remove(computer)}
              />
            ))}
          </div>
        )}
      </main>
      <ComputerDialog computer={editing} open={dialog} onClose={() => setDialog(false)} onSave={save} />
      <ConnectDialog computer={asking} onClose={() => setAsking(null)} onConnect={allow} />
      {request && !dialog && !asking && (
        <HostKeyDialog
          key={`${request.kind}:${request.id}`}
          request={request}
          onAnswer={(accept) => trust(request, accept)}
        />
      )}
    </div>
  );
}
