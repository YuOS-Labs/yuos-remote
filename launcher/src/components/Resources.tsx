import { Clipboard, Keyboard, MapPin, Mic, Video, Volume2, type LucideIcon } from "lucide-react";
import type { Resources } from "../api";
import { Toggle } from "./Toggle";

export const everything: Resources = {
  clipboard: true,
  sound: true,
  microphone: true,
  camera: true,
  location: true,
  windowsKey: true,
};

type Resource = { key: keyof Resources; label: string; icon: LucideIcon };

const shared: Resource[] = [
  { key: "clipboard", label: "Clipboard", icon: Clipboard },
  { key: "sound", label: "Sound", icon: Volume2 },
  { key: "microphone", label: "Microphone", icon: Mic },
];

// The Mac app shares only the clipboard, sound and microphone.
const resources: Resource[] = navigator.userAgent.includes("Mac")
  ? shared
  : [
      ...shared,
      { key: "camera", label: "Camera", icon: Video },
      { key: "location", label: "Location", icon: MapPin },
      { key: "windowsKey", label: "Windows key", icon: Keyboard },
    ];

export function ResourceSwitches(props: {
  value: Resources;
  onChange: (value: Resources) => void;
  className: string;
}) {
  return (
    <div className={props.className}>
      {resources.map(({ key, label, icon: Icon }) => (
        <label key={key} className="flex h-10 items-center gap-3 text-[14px]">
          <Icon className="h-[18px] w-[18px] shrink-0 text-ink/75" strokeWidth={1.75} />
          <span className="flex-1 whitespace-nowrap">{label}</span>
          <Toggle checked={props.value[key]} onCheckedChange={(on) => props.onChange({ ...props.value, [key]: on })} />
        </label>
      ))}
    </div>
  );
}
