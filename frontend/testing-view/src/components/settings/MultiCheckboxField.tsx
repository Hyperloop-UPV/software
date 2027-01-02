import { Button } from "@hyperloopupv/frontend-kit";
import { Checkbox } from "@hyperloopupv/frontend-kit/components/shadcn/checkbox";
import { Label } from "@hyperloopupv/frontend-kit/components/shadcn/label";
import type { FieldProps } from "../../types/common/settings";

interface MultiCheckboxFieldProps extends FieldProps<string[]> {
  /** Checked options the backend will refuse (boards the ADJ does not declare). */
  unknown?: string[];
}

/** One checkbox per option, with shortcuts to check all or none. */
export const MultiCheckboxField = ({
  field,
  value,
  onChange,
  unknown = [],
}: MultiCheckboxFieldProps) => {
  const currentArr = value || [];
  const options = field.options ?? [];

  /** Check all does not check what the backend would refuse. */
  const canCheckAll = (opt: string) =>
    !unknown.includes(opt) || currentArr.includes(opt);

  const handleToggle = (opt: string, checked: boolean) => {
    const nextArr = checked
      ? [...currentArr, opt]
      : currentArr.filter((i) => i !== opt);
    onChange(nextArr);
  };

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between gap-2">
        <Label>{field.label}</Label>
        {options.length > 0 && (
          <div className="flex gap-1">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => onChange(options.filter(canCheckAll))}
            >
              Check all
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => onChange([])}
            >
              Uncheck all
            </Button>
          </div>
        )}
      </div>
      <div className="grid grid-cols-2 gap-2 rounded-md border p-3 sm:grid-cols-3">
        {options.length === 0 ? (
          <p className="text-muted-foreground col-span-full py-2 text-center text-xs italic">
            No boards found in the ADJ or in config.json.
          </p>
        ) : (
          options.map((opt) => (
            <div key={opt} className="flex items-center space-x-2">
              <Checkbox
                id={`${field.path}-${opt}`}
                checked={currentArr.includes(opt)}
                onCheckedChange={(checked) => handleToggle(opt, !!checked)}
              />
              <Label
                htmlFor={`${field.path}-${opt}`}
                className="cursor-pointer text-sm font-normal"
              >
                {opt}
                {unknown.includes(opt) && (
                  <span className="text-destructive ml-1 text-xs">
                    (not in the ADJ)
                  </span>
                )}
              </Label>
            </div>
          ))
        )}
      </div>
      {unknown.some((board) => currentArr.includes(board)) && (
        <p className="text-destructive text-xs">
          The backend does not start with a board the ADJ does not declare.
          Uncheck it, or pick another ADJ branch in the selector.
        </p>
      )}
    </div>
  );
};
