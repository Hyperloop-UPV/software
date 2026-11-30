// The card a page shows while it has nothing to draw yet, e.g. before a
// session is open. Shared by the Normal and Comparator pages.
import { Activity, type LucideIcon } from "@hyperloopupv/frontend-kit/icons";
import type { ReactNode } from "react";

export default function EmptyView({
  title,
  description,
  icon: Icon = Activity,
  children,
}: {
  title: string;
  description: string;
  icon?: LucideIcon;
  children?: ReactNode;
}) {
  return (
    <div className="flex min-h-[22rem] flex-1 items-center justify-center p-6">
      <div className="border-border bg-card/60 w-full max-w-[28rem] rounded-xl border px-8 py-9 text-center shadow-sm">
        <div className="bg-primary/10 text-primary mx-auto mb-4 flex size-11 items-center justify-center rounded-xl">
          <Icon className="size-5" />
        </div>
        <h2 className="text-foreground text-base font-semibold">{title}</h2>
        <p className="text-muted-foreground mt-2 text-sm leading-relaxed">
          {description}
        </p>
        {children}
      </div>
    </div>
  );
}
