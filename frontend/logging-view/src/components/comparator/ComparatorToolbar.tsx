// The bar above the comparison: which session is A and which is B, drawn with
// the solid and dashed strokes their curves use, the way to close B, how B is
// lined up with A, and whether A − B is drawn.
import { Button, Checkbox } from "@hyperloopupv/frontend-kit/components";
import { AlertTriangle, X } from "@hyperloopupv/frontend-kit/icons";
import { cn } from "@hyperloopupv/frontend-kit/lib";
import { useStore } from "../../store/store";
import type { SessionStatus } from "../../types/session";
import AlignOrderControl from "./AlignOrderControl";
import TimeShiftControl from "./TimeShiftControl";

function SessionTag({
  label,
  name,
  dashed,
  status,
}: {
  label: "A" | "B";
  name: string;
  dashed: boolean;
  status: SessionStatus | null;
}) {
  const warning =
    status?.level === "degraded"
      ? status.message
      : status?.adj && !status.adj.ok
        ? status.adj.message
        : null;
  return (
    <span
      className="flex min-w-0 items-center gap-2"
      aria-label={`Session ${label}: ${name}`}
    >
      <span className="text-muted-foreground font-semibold">{label}</span>
      <span
        aria-hidden="true"
        className={cn(
          "border-foreground w-5 shrink-0 border-t-2",
          dashed && "border-dashed",
        )}
      />
      <span className="truncate font-medium" title={name}>
        {name}
      </span>
      {warning && (
        <span title={warning}>
          <AlertTriangle className="size-3.5 shrink-0 text-amber-600 dark:text-amber-400" />
        </span>
      )}
    </span>
  );
}

export default function ComparatorToolbar({ offsetMs }: { offsetMs: number }) {
  const folderName = useStore((s) => s.folderName)!;
  const sessionStatus = useStore((s) => s.sessionStatus);
  const compared = useStore((s) => s.comparedSession)!;
  const clearComparedSession = useStore((s) => s.clearComparedSession);
  const showDifference = useStore((s) => s.showDifference);
  const setShowDifference = useStore((s) => s.setShowDifference);

  return (
    <div className="flex shrink-0 flex-wrap items-center gap-x-4 gap-y-2 border-b px-4 py-2 text-xs">
      <SessionTag
        label="A"
        name={folderName}
        dashed={false}
        status={sessionStatus}
      />
      <span className="text-muted-foreground">vs</span>
      <span className="flex min-w-0 items-center gap-1">
        <SessionTag
          label="B"
          name={compared.folderName}
          dashed
          status={compared.status}
        />
        <Button
          variant="ghost"
          size="icon-xs"
          aria-label="Close session B"
          title="Close session B"
          className="text-muted-foreground hover:text-destructive"
          onClick={clearComparedSession}
        >
          <X className="size-3.5" />
        </Button>
      </span>
      <div className="ml-auto flex items-center gap-3">
        <AlignOrderControl />
        <TimeShiftControl offsetMs={offsetMs} />
        <label className="flex items-center gap-1.5">
          <Checkbox
            checked={showDifference}
            onCheckedChange={(checked) => setShowDifference(checked === true)}
          />
          Show A − B
        </label>
      </div>
    </div>
  );
}
