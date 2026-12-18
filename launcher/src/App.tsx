import { useEffect, useState } from "react";
import { Plus } from "lucide-react";
import { api, type Computer, type SessionState } from "./api";
import { ComputerCard } from "./components/ComputerCard";
import { ComputerDialog } from "./components/ComputerDialog";

type Session = { state: SessionState; error?: string | null };

export function App() {
  const [computers, setComputers] = useState<Computer[] | null>(null);
  const [sessions, setSessions] = useState<Record<string, Session>>({});
  const [editing, setEditing] = useState<Computer | null>(null);
  const [dialog, setDialog] = useState(false);

  useEffect(() => {
    api.list().then(setComputers);
    const unlisten = api.onSession(({ id, state, message }) =>
      setSessions((current) => ({ ...current, [id]: { state, error: message } })),
    );
    return () => {
      unlisten.then((stop) => stop());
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
    setSessions((current) => ({ ...current, [computer.id]: { state: "connecting" } }));
    try {
      await api.connect(computer.id);
    } catch (reason) {
      setSessions((current) => ({ ...current, [computer.id]: { state: "failed", error: String(reason) } }));
    }
  }

  async function remove(computer: Computer) {
    await api.remove(computer.id);
    setComputers((current) => (current ?? []).filter((item) => item.id !== computer.id));
  }

  if (!computers) return null;

  return (
    <div className="flex h-full flex-col">
      <header className="flex items-center justify-between px-8 pt-7 pb-5">
        <div className="flex items-center gap-2.5">
          <img src="/yu.svg" alt="" className="h-[22px] w-[22px]" />
          <span className="text-[15px] font-semibold tracking-tight">Yu Remote</span>
        </div>
        {computers.length > 0 && (
          <button
            onClick={() => open(null)}
            aria-label="Add computer"
            className="grid h-9 w-9 place-items-center rounded-[10px] border border-line bg-white text-ink transition hover:border-line-strong"
          >
            <Plus className="h-[18px] w-[18px]" />
          </button>
        )}
      </header>
      <main className="flex-1 overflow-y-auto px-8 pb-8">
        {computers.length === 0 ? (
          <div className="grid h-full place-items-center pb-16">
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
                onEdit={() => open(computer)}
                onRemove={() => remove(computer)}
              />
            ))}
          </div>
        )}
      </main>
      <ComputerDialog computer={editing} open={dialog} onClose={() => setDialog(false)} onSave={save} />
    </div>
  );
}
