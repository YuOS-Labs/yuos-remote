import { useLayoutEffect, useRef } from "react";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { Ellipsis, LoaderCircle } from "lucide-react";
import type { Computer, SessionState } from "../api";

const item =
  "flex h-8 cursor-default items-center rounded-[7px] px-2.5 text-[13.5px] outline-none data-[highlighted]:bg-canvas";

export function ComputerCard(props: {
  computer: Computer;
  state?: SessionState;
  error?: string | null;
  onConnect: () => void;
  onDisconnect: () => void;
  onEdit: () => void;
  onRemove: () => void;
}) {
  const { computer, state } = props;
  const busy = state === "connecting";
  const cancelAfter = useRef(0);
  useLayoutEffect(() => {
    // The second click on the card can land on the newly mounted button.
    if (busy) cancelAfter.current = performance.now() + 600;
  }, [busy]);

  return (
    <div
      onClick={props.onConnect}
      className="group rounded-[14px] bg-white shadow-[0_1px_2px_rgba(15,21,32,0.05)] ring-1 ring-line/60 transition hover:shadow-[0_10px_28px_rgba(15,21,32,0.09)] hover:ring-line-strong"
    >
      <div className="relative grid aspect-[16/10] place-items-center overflow-hidden rounded-t-[14px] bg-gradient-to-br from-[#e9eff9] to-[#f7f9fc]">
        <img src="/yu.svg" alt="" className="h-11 w-11 opacity-[0.22] transition group-hover:opacity-35" />
        {busy && (
          <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-white/55 backdrop-blur-[1px]">
            <LoaderCircle className="h-6 w-6 animate-spin text-accent" />
            <button
              type="button"
              onClick={(event) => {
                event.stopPropagation();
                if (performance.now() < cancelAfter.current) return;
                props.onDisconnect();
              }}
              className="h-8 rounded-[8px] border border-line bg-white px-3 text-[13px] text-ink transition hover:border-line-strong"
            >
              Cancel
            </button>
          </div>
        )}
        {state === "connected" && (
          <span className="absolute top-3 left-3 h-2.5 w-2.5 rounded-full bg-[#1fb26b] ring-[3px] ring-white" />
        )}
      </div>
      <div className="flex items-center gap-2 px-4 py-3">
        <div className="min-w-0 flex-1">
          <div className="truncate text-[14px] font-semibold tracking-tight">{computer.name}</div>
          <div className="truncate text-[12.5px] text-muted">
            {computer.user}@{computer.host}
          </div>
        </div>
        <Menu.Root>
          <Menu.Trigger
            onClick={(event) => event.stopPropagation()}
            className="grid h-8 w-8 place-items-center rounded-[8px] text-muted opacity-0 transition group-hover:opacity-100 hover:bg-canvas data-[state=open]:opacity-100"
            aria-label="More"
          >
            <Ellipsis className="h-[18px] w-[18px]" />
          </Menu.Trigger>
          <Menu.Portal>
            <Menu.Content
              align="end"
              sideOffset={4}
              onClick={(event) => event.stopPropagation()}
              className="min-w-[140px] rounded-[10px] bg-white p-1 shadow-[0_12px_32px_rgba(15,21,32,0.14)] ring-1 ring-line/60"
            >
              {state === "connected" && (
                <Menu.Item className={item} onSelect={props.onDisconnect}>
                  Disconnect
                </Menu.Item>
              )}
              <Menu.Item className={item} onSelect={props.onEdit}>
                Edit
              </Menu.Item>
              <Menu.Item className={`${item} text-danger`} onSelect={props.onRemove}>
                Remove
              </Menu.Item>
            </Menu.Content>
          </Menu.Portal>
        </Menu.Root>
      </div>
      {props.error && <p className="line-clamp-2 px-4 pb-3 text-[12.5px] text-danger">{props.error}</p>}
    </div>
  );
}
