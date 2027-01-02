import {
  Checkbox,
  Input,
  Label,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@hyperloopupv/frontend-kit";
import {
  getEnumOptions,
  getFieldType,
  getParameterKind,
} from "../../../../../../lib/commandUtils";
import { describeCondition } from "../../../../../../lib/utils";
import type { CommandParameter } from "../../../../../../types/data/commandCatalogItem";

interface CommandParametersProps {
  fields: CommandParameter[];
  values: Record<string, any>;
  onChange: (fieldId: string, value: any) => void;
}

export const CommandParameters = ({
  fields,
  values,
  onChange,
}: CommandParametersProps) => {
  const renderParameterInput = (field: CommandParameter) => {
    const kind = getParameterKind(field);

    if (kind === "numeric") {
      return (
        <div key={field.alias} className="w-full space-y-1.5">
          <Label
            htmlFor={field.alias}
            className="text-muted-foreground text-xs font-medium"
          >
            {field.name} (default: 0)
          </Label>
          <Input
            id={field.alias}
            type="number"
            placeholder={getFieldType(field)}
            value={values[field.alias] ?? ""}
            onChange={(e) => onChange(field.alias, e.target.value)}
            onWheel={(e) => e.currentTarget.blur()}
            className="h-8 text-xs"
          />
          {field.protections.map((protection) => (
            <p
              key={protection.id}
              className="text-muted-foreground text-[10px]"
            >
              {protection.severity === "fault" ? "Fault" : "Warning"} if{" "}
              {describeCondition(protection.type)}
              {protection.time && ` for ${protection.time}`}
            </p>
          ))}
        </div>
      );
    }

    if (kind === "enum") {
      return (
        <div key={field.alias} className="w-full space-y-1.5">
          <Label
            htmlFor={field.alias}
            className="text-muted-foreground text-xs font-medium"
          >
            {field.name}
          </Label>
          <Select
            value={values[field.alias] ?? ""}
            onValueChange={(value) => onChange(field.alias, value)}
          >
            <SelectTrigger className="text-xs">
              <SelectValue placeholder="Select option" />
            </SelectTrigger>
            {/* Without the focus back in the list, the next key runs its
                binding instead of picking another option */}
            <SelectContent onCloseAutoFocus={(e) => e.preventDefault()}>
              {getEnumOptions(field).map((option) => (
                <SelectItem
                  key={option}
                  value={option}
                  className="py-1 text-xs"
                >
                  {option}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
      );
    }

    if (kind === "boolean") {
      return (
        <div
          key={field.alias}
          className="flex w-full items-center justify-between rounded-md border p-2"
        >
          <Label
            htmlFor={field.alias}
            className="text-foreground cursor-pointer text-xs font-medium"
          >
            {field.name}
          </Label>
          <Checkbox
            id={field.alias}
            checked={values[field.alias] || false}
            onCheckedChange={(checked) => onChange(field.alias, checked)}
          />
        </div>
      );
    }

    return null;
  };

  return <>{fields.map((field) => renderParameterInput(field))}</>;
};
