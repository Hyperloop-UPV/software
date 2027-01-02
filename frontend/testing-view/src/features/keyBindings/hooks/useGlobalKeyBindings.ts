import { logger, socketService } from "@hyperloopupv/frontend-kit/core";
import { useEffect } from "react";
import { useLogger } from "../../../hooks/useLogger";
import {
  getDefaultParameterValues,
  getFieldType,
  getParameterKind,
} from "../../../lib/commandUtils";
import { canRunKeyBinding } from "../../../lib/keyBindingUtils";
import { useStore } from "../../../store/store";
import type { CommandCatalogItem } from "../../../types/data/commandCatalogItem";
import {
  START_LOGGER_COMMAND_ID,
  STOP_LOGGER_COMMAND_ID,
  TOGGLE_LOGGER_COMMAND_ID,
} from "../constants/specialCommands";
import { SPECIAL_KEY_BINDINGS } from "../constants/specialKeyBindings";

export const useGlobalKeyBindings = () => {
  const getKeyBindings = useStore((s) => s.getKeyBindings);
  const commandsCatalog = useStore((s) => s.commandsCatalog);
  const { startLogging, stopLogging, toggleLogging } = useLogger();

  useEffect(() => {
    const handleKeyPress = (e: KeyboardEvent) => {
      if (!canRunKeyBinding(e)) return;

      // Build key string (matching the format from AddKeyBindingDialog)
      let key: string;
      if (SPECIAL_KEY_BINDINGS[e.key]) {
        key = SPECIAL_KEY_BINDINGS[e.key];
      } else if (e.key.length === 1) {
        key = e.key.toUpperCase();
      } else {
        key = e.key;
      }

      // Get all bindings for this key
      const bindings = getKeyBindings().filter((b) => b.key === key);

      if (bindings.length === 0) return;

      // The key is taken by its bindings, so the page must not react to it too:
      // Space would also open the menu of a focused button
      e.preventDefault();
      e.stopPropagation();

      // Holding a key repeats the event: run its bindings once per press
      if (e.repeat) return;

      // Execute each binding
      bindings.forEach((binding) => {
        // Handle special built-in commands
        if (binding.commandId === START_LOGGER_COMMAND_ID) {
          startLogging();
          return;
        }

        if (binding.commandId === STOP_LOGGER_COMMAND_ID) {
          stopLogging();
          return;
        }

        if (binding.commandId === TOGGLE_LOGGER_COMMAND_ID) {
          toggleLogging();
          return;
        }

        // Find the command in the catalog
        let commandToExecute: CommandCatalogItem | null = null;
        for (const commands of Object.values(commandsCatalog)) {
          const found = commands.find((c) => c.id === binding.commandId) as
            | CommandCatalogItem
            | undefined;
          if (found) {
            commandToExecute = found;
            break;
          }
        }

        if (!commandToExecute) {
          logger.testingView.warn(
            `Command ${binding.commandId} not found for key binding [${key}]`,
          );
          return;
        }

        // Get parameters from binding (or use defaults)
        const parameterValues = binding.parameters || {};

        // Build payload with binding's configured parameters
        const payload = {
          id: commandToExecute.id,
          fields: commandToExecute.measurements.reduce(
            (acc, field) => {
              const fieldKey = field.alias;

              // Use binding's parameter value or fall back to default
              let value = parameterValues[fieldKey];

              // If no value in binding, use field defaults
              if (value === undefined) {
                value = getDefaultParameterValues(
                  commandToExecute.measurements,
                )[fieldKey];
              }

              const numericValue =
                getParameterKind(field) === "numeric"
                  ? parseFloat(value)
                  : value;

              if (
                getParameterKind(field) === "numeric" &&
                isNaN(numericValue as number)
              ) {
                logger.testingView.warn(
                  `Skipping command: numeric field "${fieldKey}" has no valid value`,
                );
                return acc;
              }

              acc[fieldKey] = {
                value: numericValue,
                isEnabled: true,
                type: getFieldType(field),
              };
              return acc;
            },
            {} as Record<string, any>,
          ),
        };

        logger.testingView.log(
          `Executing command via key binding [${key}]:`,
          commandToExecute.label,
          "with payload:",
          payload,
        );

        socketService.post("order/send", payload);
      });
    };

    // Before the page gets the key
    const options = { capture: true };
    window.addEventListener("keydown", handleKeyPress, options);
    return () => window.removeEventListener("keydown", handleKeyPress, options);
  }, [
    getKeyBindings,
    commandsCatalog,
    startLogging,
    stopLogging,
    toggleLogging,
  ]);
};
