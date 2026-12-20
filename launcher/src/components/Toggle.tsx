import * as Switch from "@radix-ui/react-switch";

export function Toggle(props: { checked: boolean; onCheckedChange: (checked: boolean) => void }) {
  return (
    <Switch.Root
      checked={props.checked}
      onCheckedChange={props.onCheckedChange}
      className="relative h-[22px] w-[38px] shrink-0 rounded-full bg-line transition data-[state=checked]:bg-accent"
    >
      <Switch.Thumb className="block h-[18px] w-[18px] translate-x-[2px] rounded-full bg-white shadow transition data-[state=checked]:translate-x-[18px]" />
    </Switch.Root>
  );
}
