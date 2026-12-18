import { useEffect, useState, type FormEvent } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import * as Switch from "@radix-ui/react-switch";
import type { Computer } from "../api";

const blank: Computer = { id: "", name: "", host: "", user: "", ssh: true, sshPort: 22, rdpPort: 3389 };

const control =
  "h-10 rounded-[10px] border border-line bg-white px-3 text-[14px] text-ink outline-none transition " +
  "placeholder:text-muted/70 hover:border-line-strong focus:border-accent focus:ring-3 focus:ring-accent/15";
const field = `${control} w-full`;
const port = `${control} w-[84px] text-right`;

export function ComputerDialog(props: {
  computer: Computer | null;
  open: boolean;
  onClose: () => void;
  onSave: (computer: Computer, password: string) => Promise<void>;
}) {
  const [draft, setDraft] = useState<Computer>(blank);
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const editing = Boolean(props.computer);

  useEffect(() => {
    if (props.open) {
      setDraft(props.computer ?? blank);
      setPassword("");
      setError(null);
    }
  }, [props.open, props.computer]);

  const update = (change: Partial<Computer>) => setDraft((current) => ({ ...current, ...change }));
  const complete = draft.host.trim() && draft.user.trim() && (editing || password);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!complete) return;
    setSaving(true);
    try {
      await props.onSave({ ...draft, host: draft.host.trim(), user: draft.user.trim(), name: draft.name.trim() }, password);
      props.onClose();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog.Root open={props.open} onOpenChange={(open) => !open && props.onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-ink/20 backdrop-blur-[2px]" />
        <Dialog.Content
          aria-describedby={undefined}
          className="fixed top-1/2 left-1/2 w-[392px] -translate-x-1/2 -translate-y-1/2 rounded-[18px] bg-white p-6 shadow-[0_24px_64px_rgba(15,21,32,0.18)] outline-none"
        >
          <Dialog.Title className="text-[17px] font-semibold tracking-tight">
            {editing ? draft.name || draft.host : "Add computer"}
          </Dialog.Title>
          <form className="mt-5 space-y-3" onSubmit={submit}>
            <input
              className={field}
              placeholder="Address"
              autoFocus
              spellCheck={false}
              autoCapitalize="off"
              value={draft.host}
              onChange={(event) => update({ host: event.target.value })}
            />
            <div className="grid grid-cols-2 gap-3">
              <input
                className={field}
                placeholder="Account"
                spellCheck={false}
                autoCapitalize="off"
                value={draft.user}
                onChange={(event) => update({ user: event.target.value })}
              />
              <input
                className={field}
                type="password"
                placeholder={editing ? "••••••••" : "Password"}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
              />
            </div>
            <input
              className={field}
              placeholder={draft.host.trim() || "Name"}
              value={draft.name}
              onChange={(event) => update({ name: event.target.value })}
            />
            <div className="flex items-center gap-3 pt-2">
              <label className="flex flex-1 items-center gap-3 text-[14px]">
                <Switch.Root
                  checked={draft.ssh}
                  onCheckedChange={(ssh) => update({ ssh })}
                  className="relative h-[22px] w-[38px] shrink-0 rounded-full bg-line transition data-[state=checked]:bg-accent"
                >
                  <Switch.Thumb className="block h-[18px] w-[18px] translate-x-[2px] rounded-full bg-white shadow transition data-[state=checked]:translate-x-[18px]" />
                </Switch.Root>
                SSH
              </label>
              {draft.ssh && (
                <input
                  className={port}
                  inputMode="numeric"
                  value={draft.sshPort}
                  onChange={(event) => update({ sshPort: Number(event.target.value.replace(/\D/g, "")) || 0 })}
                />
              )}
            </div>
            <div className="flex items-center gap-3">
              <span className="flex-1 text-[14px] whitespace-nowrap">Remote desktop</span>
              <input
                className={port}
                inputMode="numeric"
                value={draft.rdpPort}
                onChange={(event) => update({ rdpPort: Number(event.target.value.replace(/\D/g, "")) || 0 })}
              />
            </div>
            {error && <p className="text-[13px] text-danger">{error}</p>}
            <div className="flex justify-end gap-2 pt-3">
              <button
                type="button"
                onClick={props.onClose}
                className="h-9 rounded-[10px] px-4 text-[14px] font-medium text-ink transition hover:bg-canvas"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={!complete || saving}
                className="h-9 rounded-[10px] bg-accent px-4 text-[14px] font-medium text-white transition hover:bg-accent-strong disabled:opacity-40"
              >
                Save
              </button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
