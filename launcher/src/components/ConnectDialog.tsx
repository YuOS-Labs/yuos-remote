import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import type { Computer, Resources } from "../api";
import { everything, ResourceSwitches } from "./Resources";

/** The first connection to a computer asks what it may use of this one. */
export function ConnectDialog(props: {
  computer: Computer | null;
  onClose: () => void;
  onConnect: (computer: Computer) => void;
}) {
  const [allowed, setAllowed] = useState<Resources>(everything);
  const { computer } = props;

  useEffect(() => {
    if (computer) setAllowed(everything);
  }, [computer]);

  return (
    <Dialog.Root open={Boolean(computer)} onOpenChange={(open) => !open && props.onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-ink/20 backdrop-blur-[2px]" />
        <Dialog.Content
          aria-describedby={undefined}
          className="fixed top-1/2 left-1/2 w-[340px] -translate-x-1/2 -translate-y-1/2 rounded-[18px] bg-white p-6 shadow-[0_24px_64px_rgba(15,21,32,0.18)] outline-none"
        >
          <Dialog.Title className="truncate text-[17px] font-semibold tracking-tight">{computer?.name}</Dialog.Title>
          <p className="mt-0.5 truncate text-[13px] text-muted">
            {computer?.user}@{computer?.host}
          </p>
          <ResourceSwitches className="mt-4 divide-y divide-line/70" value={allowed} onChange={setAllowed} />
          <div className="flex justify-end gap-2 pt-5">
            <button
              type="button"
              onClick={props.onClose}
              className="h-9 rounded-[10px] px-4 text-[14px] font-medium text-ink transition hover:bg-canvas"
            >
              Cancel
            </button>
            <button
              type="button"
              autoFocus
              onClick={() => computer && props.onConnect({ ...computer, resources: allowed })}
              className="h-9 rounded-[10px] bg-accent px-4 text-[14px] font-medium text-white outline-none transition hover:bg-accent-strong focus-visible:ring-3 focus-visible:ring-accent/25"
            >
              Connect
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
