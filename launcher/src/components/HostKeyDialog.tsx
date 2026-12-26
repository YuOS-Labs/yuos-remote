import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import type { TrustRequest } from "../api";

export function HostKeyDialog(props: {
  request: TrustRequest;
  onAnswer: (accept: boolean) => void;
}) {
  const { name, user, host, fingerprint } = props.request;
  const certificate = props.request.kind === "rdp-certificate";
  const [canTrust, setCanTrust] = useState(false);

  // App mounts a new dialog for each request. A double-click on the
  // previous prompt must never confirm the next fingerprint in the queue.
  useEffect(() => {
    const timer = window.setTimeout(() => setCanTrust(true), 1000);
    return () => window.clearTimeout(timer);
  }, []);

  return (
    <Dialog.Root open onOpenChange={(open) => !open && props.onAnswer(false)}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-ink/20 backdrop-blur-[2px]" />
        <Dialog.Content className="fixed top-1/2 left-1/2 max-h-[90vh] w-[460px] max-w-[90vw] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-[18px] bg-white p-6 shadow-[0_24px_64px_rgba(15,21,32,0.18)] outline-none">
          <Dialog.Title className="break-all text-[17px] font-semibold tracking-tight">{name}</Dialog.Title>
          <p className="mt-0.5 break-all text-[13px] text-muted">
            {user}@{host}
          </p>
          <Dialog.Description className="mt-4 text-[14px]">
            {certificate
              ? "This is your first direct connection to this computer’s remote desktop. Verify the certificate fingerprint before you trust it."
              : "This is your first connection to this computer. Verify its SSH host key fingerprint before you trust it."}
          </Dialog.Description>
          <code className="mt-3 block rounded-[10px] bg-canvas p-3 font-mono text-[13px] break-all select-text">
            {fingerprint}
          </code>
          <p className="mt-4 text-[13px] text-muted">
            {certificate
              ? "Run this command on that computer. The Certificate SHA-256 line should show the exact same fingerprint."
              : "Run this command on that computer. One line should show the exact same fingerprint."}
          </p>
          <code className="mt-2 block font-mono text-[12.5px] break-all select-text">
            {certificate
              ? "yuos-remote-desktop status"
              : 'for key in /etc/ssh/ssh_host_*_key.pub; do ssh-keygen -lf "$key"; done'}
          </code>
          <div className="flex justify-end gap-2 pt-5">
            <button
              type="button"
              autoFocus
              onClick={() => props.onAnswer(false)}
              className="h-9 rounded-[10px] px-4 text-[14px] font-medium text-ink transition hover:bg-canvas focus-visible:ring-3 focus-visible:ring-accent/25"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={!canTrust}
              onClick={() => props.onAnswer(true)}
              className="h-9 rounded-[10px] bg-accent px-4 text-[14px] font-medium text-white outline-none transition enabled:hover:bg-accent-strong focus-visible:ring-3 focus-visible:ring-accent/25 disabled:opacity-40"
            >
              Trust and connect
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
