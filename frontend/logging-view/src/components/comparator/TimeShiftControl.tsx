// Moves session B along the time axis, so an event that happened at different
// times in the two runs can be lined up. Positive values draw B later. While B
// is lined up on an order it shows the shift that order works out to, and
// typing a shift takes over from the order.
import { Button, Input } from "@hyperloopupv/frontend-kit/components";
import { RotateCcw } from "@hyperloopupv/frontend-kit/icons";
import { useState } from "react";
import { useStore } from "../../store/store";

export default function TimeShiftControl({ offsetMs }: { offsetMs: number }) {
  const isAligned = useStore((s) => s.alignedOrder !== null);
  const setOffset = useStore((s) => s.setComparatorOffset);
  // What is being typed, which may not be a number yet ("-", "1e"), and the
  // shift it was typed against: a shift changed from elsewhere (reset, a new
  // session B) wins over a stale draft even while the field keeps focus.
  const [draft, setDraft] = useState<{
    text: string;
    offsetMs: number;
  } | null>(null);
  const text =
    draft && draft.offsetMs === offsetMs ? draft.text : String(offsetMs);

  return (
    <label className="flex items-center gap-1.5">
      <span className="text-muted-foreground">Shift B</span>
      <Input
        type="number"
        step="any"
        aria-label="Session B time shift in ms"
        className="h-7 w-28 text-xs"
        value={text}
        onChange={(event) => {
          const text = event.target.value;
          const value = Number(text);
          const valid = text.trim() !== "" && Number.isFinite(value);
          setDraft({ text, offsetMs: valid ? value : offsetMs });
          if (valid) setOffset(value);
        }}
        onBlur={() => setDraft(null)}
      />
      <span className="text-muted-foreground">ms</span>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label="Reset session B time shift"
        title="Reset the shift"
        disabled={offsetMs === 0 && !isAligned}
        onClick={() => {
          setDraft(null);
          setOffset(0);
        }}
      >
        <RotateCcw className="size-3.5" />
      </Button>
    </label>
  );
}
