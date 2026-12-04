import { logger, socketService } from "@hyperloopupv/frontend-kit/core";
import {
  Badge,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@hyperloopupv/frontend-kit";
import { ChevronDown, Play, Send } from "@hyperloopupv/frontend-kit/icons";
import { cn } from "@hyperloopupv/frontend-kit/lib";
import { useState } from "react";
import {
  getDefaultParameterValues,
  getFieldType,
  getParameterKind,
} from "../../../../../../lib/commandUtils";
import { useStore } from "../../../../../../store/store";
import type { CommandCatalogItem } from "../../../../../../types/data/commandCatalogItem";
import { CommandParameters } from "./CommandParameters";

interface CommandItemProps {
  item: CommandCatalogItem;
}

export const CommandItem = ({ item: commandCatalogItem }: CommandItemProps) => {
  const isExpanded = useStore((s) =>
    s.isItemExpanded("commands", "packet", commandCatalogItem.id),
  );
  const toggleExpandedItem = useStore((s) => s.toggleExpandedItem);
  const keyBinding = useStore((s) =>
    s.getKeyBindingForCommand(commandCatalogItem.id),
  );

  const [parameterValues, setParameterValues] = useState<Record<string, any>>(
    () => getDefaultParameterValues(commandCatalogItem.measurements),
  );

  const paramCount = commandCatalogItem.measurements.length;
  const hasParameters = paramCount > 0;

  const hasInvalidNumeric = commandCatalogItem.measurements.some(
    (field) =>
      getParameterKind(field) === "numeric" &&
      !Number.isFinite(parseFloat(parameterValues[field.alias])),
  );

  const handleRun = (e: React.MouseEvent) => {
    e.stopPropagation();
    if (hasInvalidNumeric) return;

    const payload = {
      id: commandCatalogItem.id,
      fields: commandCatalogItem.measurements.reduce(
        (acc, field) => {
          const key = field.alias;
          acc[key] = {
            value:
              getParameterKind(field) === "numeric"
                ? parseFloat(parameterValues[key])
                : parameterValues[key],
            isEnabled: true, // Set to true by default, could be implemented in the future, but does not really make any sense for me
            type: getFieldType(field),
          };
          return acc;
        },
        {} as Record<string, any>,
      ),
    };

    logger.testingView.log(
      "Running command:",
      commandCatalogItem.name,
      "with payload:",
      payload,
    );

    socketService.post("order/send", payload);
  };

  const handleParameterChange = (fieldId: string, value: any) => {
    setParameterValues((prev) => ({ ...prev, [fieldId]: value }));
  };

  return (
    <div className="border-b last:border-b-0">
      {hasParameters ? (
        <Collapsible
          open={isExpanded}
          onOpenChange={() =>
            toggleExpandedItem("commands", "packet", commandCatalogItem.id)
          }
        >
          <CollapsibleTrigger className="hover:bg-accent/50 group flex w-full items-center gap-2 px-3 py-2 transition-colors">
            <div
              role="button"
              aria-label={`Run ${commandCatalogItem.label}`}
              onClick={handleRun}
              className={cn(
                "bg-primary/10 text-primary flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition-colors",
                hasInvalidNumeric
                  ? "cursor-not-allowed opacity-40"
                  : "hover:bg-primary/90 hover:text-primary-foreground",
              )}
            >
              <Play className="h-3.5 w-3.5 fill-current" />
            </div>

            <div className="flex flex-1 items-center gap-2">
              <div className="flex flex-1 items-center gap-2">
                <span className="text-foreground max-w-4/5 truncate text-left text-sm font-medium">
                  {commandCatalogItem.label}
                </span>
                <Badge variant="outline" className="h-4 px-1.5 text-xs">
                  {commandCatalogItem.id}
                </Badge>

                {keyBinding && (
                  <Badge
                    variant="default"
                    className="h-4 bg-purple-500 px-1.5 font-mono text-xs font-bold text-white"
                  >
                    {keyBinding}
                  </Badge>
                )}
              </div>
              <Badge variant="secondary" className="h-4 px-1.5 text-xs">
                {paramCount}
              </Badge>
            </div>

            <ChevronDown
              className={cn(
                "text-muted-foreground h-4 w-4 shrink-0 transition-transform duration-200",
                isExpanded && "rotate-180",
              )}
            />
          </CollapsibleTrigger>

          <CollapsibleContent>
            <div className="bg-muted/30 flex flex-col items-end space-y-3.5 border-t px-5 py-3">
              <CommandParameters
                fields={commandCatalogItem.measurements}
                values={parameterValues}
                onChange={handleParameterChange}
              />

              {/* Send button at bottom */}
              <button
                onClick={handleRun}
                disabled={hasInvalidNumeric}
                className="hover:bg-primary bg-primary/90 text-primary-foreground flex w-fit justify-center gap-2 rounded-md px-3.5 py-2 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40"
              >
                <Send className="h-3.5 w-3.5" />
                Send Command
              </button>
            </div>
          </CollapsibleContent>
        </Collapsible>
      ) : (
        <div className="hover:bg-accent/50 group flex items-center gap-2 px-3 py-2 transition-colors">
          <button
            aria-label={`Run ${commandCatalogItem.label}`}
            onClick={handleRun}
            disabled={hasInvalidNumeric}
            className="hover:bg-primary/90 hover:text-primary-foreground bg-primary/10 text-primary flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition-colors disabled:cursor-not-allowed disabled:opacity-40"
          >
            <Play className="h-3.5 w-3.5 fill-current" />
          </button>

          <div className="flex flex-1 items-center gap-2">
            <span className="text-foreground max-w-1/2 truncate text-left text-sm font-medium">
              {commandCatalogItem.label}
            </span>
            <Badge variant="outline" className="h-4 px-1.5 text-xs">
              {commandCatalogItem.id}
            </Badge>

            {keyBinding && (
              <Badge
                variant="default"
                className="h-4 bg-purple-500 px-1.5 font-mono text-xs font-bold text-white"
              >
                {keyBinding}
              </Badge>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
