import { useDraggable } from "@dnd-kit/core";
import { Badge } from "@hyperloopupv/frontend-kit";
import { cn } from "@hyperloopupv/frontend-kit/lib";
import { Shield } from "lucide-react";
import { useShallow } from "zustand/shallow";
import {
  canAddSeriesToChart,
  getTypeBadgeClass,
} from "../../../../../../lib/utils";
import { useStore } from "../../../../../../store/store";
import type { TelemetryVariable } from "../../../../../../types/data/telemetryCatalogItem";
import ChartPicker from "./ChartPicker";
import { TelemetryValue } from "./TelemetryValue";

interface VariableItemProps {
  packetId: number;
  variable: TelemetryVariable;
  liveValue?:
    | {
        average: number;
        last: number;
      }
    | boolean
    | string
    | number;
}

export const VariableItem = ({ packetId, variable }: VariableItemProps) => {
  const { activeWorkspaceId, charts, addSeries, addChart } = useStore(
    useShallow((s) => ({
      activeWorkspaceId: s.getActiveWorkspaceId(),
      charts: s.getActiveWorkspaceCharts(),
      addSeries: s.addSeriesToChart,
      addChart: s.addChart,
    })),
  );

  // A protection triggered on this measurement and the messages weren't cleared since
  const isProtected = useStore(
    (s) => s.activeProtections[variable.id] !== undefined,
  );

  // Enums come as an object with their options, the rest as a type name
  const enumOptions =
    typeof variable.type === "object" ? variable.type.options : undefined;
  const typeName = typeof variable.type === "object" ? "enum" : variable.type;

  const { attributes, listeners, setNodeRef, transform, isDragging } =
    useDraggable({
      id: `draggable-${packetId}-${variable.alias}`,
      data: {
        type: "variable",
        packetId,
        variableId: variable.alias,
        variableName: variable.name,
        variableType: typeName,
        variableEnumOptions: enumOptions,
      },
    });

  const style = transform
    ? {
        transform: `translate3d(${transform.x}px, ${transform.y}px, 0)`,
      }
    : undefined;

  const handleAddToChart = (chartId: string) => {
    if (!activeWorkspaceId) return;
    const chart = charts.find((c) => c.id === chartId);
    if (!canAddSeriesToChart(chart?.series ?? [], enumOptions !== undefined))
      return;
    addSeries(activeWorkspaceId, chartId, {
      packetId,
      variable: variable.alias,
      enumOptions,
    });
  };

  const handleCreateChart = () => {
    if (!activeWorkspaceId) return;

    const newChartId = addChart(activeWorkspaceId);
    handleAddToChart(newChartId);
  };

  const cursorStyle = "cursor-grab active:cursor-grabbing";

  const opacityStyle = isDragging
    ? "scale-[0.98] border-dashed opacity-20 grayscale"
    : "opacity-100";

  return (
    // Draggable container
    <div
      ref={setNodeRef}
      style={style}
      {...attributes}
      {...listeners}
      className={cn(
        "hover:bg-accent/30 group flex items-center justify-between gap-3 border-t py-2 pl-6 pr-3",
        isProtected && "bg-red-500/15 hover:bg-red-500/25",
        opacityStyle,
        cursorStyle,
      )}
    >
      <div className="flex min-w-0 flex-1 items-center gap-2.5">
        {/* Type Badge */}
        <Badge
          variant="secondary"
          className={cn(
            "shrink-0 rounded px-1.5 py-1 text-[10px] font-bold uppercase leading-none",
            getTypeBadgeClass(typeName),
          )}
        >
          {typeName}
        </Badge>

        {/* Protection Icon */}
        {isProtected && (
          <span title="Protection triggered" className="shrink-0 text-red-500">
            <Shield className="h-3.5 w-3.5" />
          </span>
        )}

        {/* Variable Name */}
        <div className="flex min-w-0 flex-col">
          <span
            className={cn(
              "text-foreground truncate text-xs font-semibold leading-tight",
              isProtected && "text-red-600 dark:text-red-400",
            )}
          >
            {variable.name}
          </span>

          <span className="text-muted-foreground truncate text-xs leading-tight">
            {variable.alias}
          </span>
        </div>

        {/* Chart Picker */}
        <div className="opacity-0 transition-opacity group-hover:opacity-100">
          <ChartPicker
            charts={charts}
            onAdd={handleAddToChart}
            onCreate={handleCreateChart}
          />
        </div>
      </div>

      {/* Live Value */}
      <TelemetryValue
        units={variable.display_units}
        packetId={packetId}
        variableId={variable.alias}
      />
    </div>
  );
};
